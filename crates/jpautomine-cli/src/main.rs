mod batch;
mod ui;

use std::io::{IsTerminal, Write};
use std::path::PathBuf;

use anyhow::Result;
use clap::{Parser, Subcommand, ValueEnum};
use jpautomine_core::anki::AnkiClient;
use jpautomine_core::audio::test_expression_audio;
use jpautomine_core::card::VALID_CARD_DATA_KEYS;
use jpautomine_core::config::{AudioSourceConfig, AudioSourceKind, Config, SubtitleSyncMode};
use jpautomine_core::dictionary::DictionaryManager;
use jpautomine_core::dictionary::download::RecommendedDict;
use jpautomine_core::pipeline::{MineRequest, run_mining_pipeline};
use jpautomine_core::subtitles::parse_subtitle_file_with_config;
use jpautomine_core::subtitles::sync::{apply_manual_offset, format_srt, sync_subtitles};
use jpautomine_core::tokenizer::download::SudachiDictVariant;
use jpautomine_core::tokenizer::resolve_sudachi_dict_path;

#[derive(Debug, Parser)]
#[command(
    name = "jpautomine",
    version,
    about = "Automated Japanese sentence mining from video & subtitles to Anki"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Manage Yomitan dictionaries
    Dict {
        #[command(subcommand)]
        action: DictAction,
    },
    /// Manage expression audio ({audio}) sources
    Audio {
        #[command(subcommand)]
        action: AudioAction,
    },
    /// Inspect an Anki Note Type and print a ready-to-paste [field_mapping] block
    AnkiFields {
        /// Exact Anki Note Type (model) name
        note_type: String,
    },
    /// Mine vocabulary from a video, subtitle file, or directory
    Mine {
        /// Path to video file, subtitle file, or directory
        path: PathBuf,
        /// Optional external subtitle file
        #[arg(long)]
        sub: Option<PathBuf>,
        /// Override target Anki deck
        #[arg(long)]
        deck: Option<String>,
        /// Preview candidates without running FFmpeg or uploading to Anki
        #[arg(long)]
        dry_run: bool,
        /// Manual subtitle offset in milliseconds (e.g. --sub-offset -1200)
        #[arg(long, default_value_t = 0, allow_hyphen_values = true)]
        sub_offset: i64,
        /// Override subtitle auto-sync mode
        #[arg(long, value_enum)]
        sync: Option<SyncModeArg>,
        /// Shorthand for --sync auto
        #[arg(long)]
        auto_sync: bool,
        /// Optional external reference subtitle file for alignment
        #[arg(long)]
        ref_sub: Option<PathBuf>,
        /// Override audio stream index (use `jpautomine tracks <video>` to list indices)
        #[arg(long)]
        audio_track: Option<usize>,
    },
    /// List audio tracks in a video file and show which track Auto (JP) selects
    Tracks {
        /// Path to video file
        path: PathBuf,
    },
    /// Synchronize or shift an external subtitle file and write a synced .srt
    Sync {
        /// Path to the subtitle file (.srt, .ass, .ssa, .vtt)
        subtitle: PathBuf,
        /// Reference video (.mkv, .mp4) or reference subtitle file
        #[arg(long)]
        reference: Option<PathBuf>,
        /// Auto-sync mode
        #[arg(long, value_enum, default_value_t = SyncModeArg::Auto)]
        mode: SyncModeArg,
        /// Manual offset in milliseconds (applied after auto-sync)
        #[arg(long, default_value_t = 0, allow_hyphen_values = true)]
        offset: i64,
        /// Force a single global shift without split alignment
        #[arg(long)]
        no_splits: bool,
        /// Split penalty for alass (higher = fewer splits)
        #[arg(long, default_value_t = 7.0)]
        split_penalty: f64,
        /// Output .srt path (defaults to <stem>.synced.srt)
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Override audio stream index when syncing against audio
        #[arg(long)]
        audio_track: Option<usize>,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum SyncModeArg {
    Off,
    Auto,
    ReferenceSub,
    Audio,
}

impl From<SyncModeArg> for SubtitleSyncMode {
    fn from(v: SyncModeArg) -> Self {
        match v {
            SyncModeArg::Off => SubtitleSyncMode::Off,
            SyncModeArg::Auto => SubtitleSyncMode::Auto,
            SyncModeArg::ReferenceSub => SubtitleSyncMode::ReferenceSub,
            SyncModeArg::Audio => SubtitleSyncMode::Audio,
        }
    }
}

#[derive(Debug, Subcommand)]
enum DictAction {
    /// Import one or more Yomitan .zip dictionaries
    Import {
        /// Paths to Yomitan .zip files
        #[arg(required = true)]
        paths: Vec<PathBuf>,
        /// Reduce RAM usage during import
        #[arg(long)]
        low_ram: bool,
    },
    /// List installed dictionaries
    List,
    /// Download and install the official Sudachi system dictionary
    DownloadSudachi {
        /// Dictionary size variant (core is recommended)
        #[arg(long, value_enum, default_value_t = SudachiVariantArg::Core)]
        variant: SudachiVariantArg,
    },
    /// Download and import recommended Yomitan dictionaries (JMdict, JMnedict, Jiten, BCCWJ, アクセント辞典)
    DownloadRecommended {
        /// Optional subset of recommended dictionaries to download
        #[arg(long, value_enum)]
        only: Vec<RecommendedDictArg>,
        /// Reduce RAM usage during import
        #[arg(long)]
        low_ram: bool,
    },
}

#[derive(Debug, Subcommand)]
enum AudioAction {
    /// List configured expression audio sources in priority order
    List,
    /// Add Yomitan's recommended default audio sources (JapanesePod101, Jisho, Lingua Libre, Wiktionary)
    AddRecommended {
        /// Optional subset of recommended sources to add
        #[arg(long, value_enum)]
        only: Vec<RecommendedAudioArg>,
    },
    /// Add an audio source (built-in or custom URL / Yomitan custom JSON)
    Add {
        /// Audio source type
        #[arg(value_enum)]
        kind: AudioSourceKindArg,
        /// Display name (defaults to the source type name)
        #[arg(long)]
        name: Option<String>,
        /// URL template for custom / custom-json (supports {term}, {expression}, {reading})
        #[arg(long)]
        url: Option<String>,
    },
    /// Remove an audio source by 1-based index or name
    Remove { target: String },
    /// Enable an audio source by 1-based index or name
    Enable { target: String },
    /// Disable an audio source by 1-based index or name
    Disable { target: String },
    /// Move an audio source up or down in priority
    Move {
        /// 1-based index from `jpautomine audio list`
        index: usize,
        /// Direction to move
        #[arg(value_enum)]
        direction: MoveDirArg,
    },
    /// Test fetching expression audio for a word
    Test {
        /// Japanese expression (e.g. 猫)
        expression: String,
        /// Optional kana reading (e.g. ねこ)
        reading: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum RecommendedAudioArg {
    Jpod101,
    Jisho,
    LinguaLibre,
    Wiktionary,
}

impl From<RecommendedAudioArg> for AudioSourceKind {
    fn from(v: RecommendedAudioArg) -> Self {
        match v {
            RecommendedAudioArg::Jpod101 => AudioSourceKind::Jpod101,
            RecommendedAudioArg::Jisho => AudioSourceKind::Jisho,
            RecommendedAudioArg::LinguaLibre => AudioSourceKind::LinguaLibre,
            RecommendedAudioArg::Wiktionary => AudioSourceKind::Wiktionary,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum AudioSourceKindArg {
    Jpod101,
    Jisho,
    LinguaLibre,
    Wiktionary,
    Custom,
    CustomJson,
}

impl From<AudioSourceKindArg> for AudioSourceKind {
    fn from(v: AudioSourceKindArg) -> Self {
        match v {
            AudioSourceKindArg::Jpod101 => AudioSourceKind::Jpod101,
            AudioSourceKindArg::Jisho => AudioSourceKind::Jisho,
            AudioSourceKindArg::LinguaLibre => AudioSourceKind::LinguaLibre,
            AudioSourceKindArg::Wiktionary => AudioSourceKind::Wiktionary,
            AudioSourceKindArg::Custom => AudioSourceKind::Custom,
            AudioSourceKindArg::CustomJson => AudioSourceKind::CustomJson,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum MoveDirArg {
    Up,
    Down,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum RecommendedDictArg {
    Jmdict,
    Jmnedict,
    Jiten,
    Bccwj,
    Accent,
}

impl From<RecommendedDictArg> for RecommendedDict {
    fn from(v: RecommendedDictArg) -> Self {
        match v {
            RecommendedDictArg::Jmdict => RecommendedDict::JmDict,
            RecommendedDictArg::Jmnedict => RecommendedDict::JmneDict,
            RecommendedDictArg::Jiten => RecommendedDict::Jiten,
            RecommendedDictArg::Bccwj => RecommendedDict::Bccwj,
            RecommendedDictArg::Accent => RecommendedDict::Accent,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum SudachiVariantArg {
    Small,
    Core,
    Full,
}

impl From<SudachiVariantArg> for SudachiDictVariant {
    fn from(v: SudachiVariantArg) -> Self {
        match v {
            SudachiVariantArg::Small => SudachiDictVariant::Small,
            SudachiVariantArg::Core => SudachiDictVariant::Core,
            SudachiVariantArg::Full => SudachiDictVariant::Full,
        }
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .init();

    let cli = Cli::parse();
    let mut config = Config::load_default()?;

    if !matches!(
        cli.command,
        Commands::Dict {
            action: DictAction::DownloadSudachi { .. }
        }
    ) {
        maybe_prompt_sudachi_download(&config).await?;
    }

    if !matches!(
        cli.command,
        Commands::Dict {
            action: DictAction::DownloadRecommended { .. }
                | DictAction::Import { .. }
                | DictAction::DownloadSudachi { .. }
        }
    ) {
        maybe_prompt_recommended_dicts_download().await?;
    }

    match cli.command {
        Commands::Audio { action } => handle_audio_command(action, &mut config).await?,
        Commands::Dict { action } => match action {
            DictAction::Import { paths, low_ram } => {
                let mut mgr = DictionaryManager::open_default()?;
                for path in paths {
                    let info = mgr.import_zip(&path, low_ram)?;
                    println!(
                        "Imported '{}' (terms={}, freq={}, pitch={}, kanji={})",
                        info.title, info.terms, info.freq, info.pitch, info.kanji
                    );
                }
            }
            DictAction::List => {
                let mgr = DictionaryManager::open_default()?;
                let dicts = mgr.list();
                if dicts.is_empty() {
                    println!(
                        "No dictionaries installed in {}. Use `jpautomine dict import <zip>`.",
                        mgr.dicts_dir().display()
                    );
                } else {
                    for d in dicts {
                        let status = if d.enabled { "enabled" } else { "disabled" };
                        let slug = jpautomine_core::card::dict_kebab_case(&d.title);
                        println!(
                            "- {} [{}] (terms={}, freq={}, pitch={}, kanji={})",
                            d.title, status, d.terms, d.freq, d.pitch, d.kanji
                        );
                        if d.terms > 0 {
                            println!("    glossary markers: single-glossary-{slug}, single-glossary-{slug}-brief");
                        }
                        if d.freq > 0 {
                            println!("    frequency marker: single-frequency-number-{slug}");
                        }
                    }
                }
            }
            DictAction::DownloadSudachi { variant } => {
                let path = ui::download_sudachi_with_progress(variant.into()).await?;
                println!("Installed Sudachi dictionary to {}", path.display());
            }
            DictAction::DownloadRecommended { only, low_ram } => {
                let mut mgr = DictionaryManager::open_default()?;
                let targets: Vec<RecommendedDict> = if only.is_empty() {
                    RecommendedDict::ALL.to_vec()
                } else {
                    only.into_iter().map(Into::into).collect()
                };
                ui::download_recommended_dicts_with_progress(&mut mgr, &targets, low_ram).await?;
            }
        },
        Commands::AnkiFields { note_type } => {
            let anki = AnkiClient::new(&config.anki.url);
            let fields = anki.model_field_names(&note_type).await?;
            println!("{}", format_anki_fields_snippet(&note_type, &fields));
        }
        Commands::Mine {
            path,
            sub,
            deck,
            dry_run,
            sub_offset,
            sync,
            auto_sync,
            ref_sub,
            audio_track,
        } => {
            let sync_mode_override = sync
                .map(Into::into)
                .or_else(|| auto_sync.then_some(SubtitleSyncMode::Auto));
            let jobs = batch::discover_mining_jobs(&path, sub.as_deref())?;
            let total_jobs = jobs.len();
            if total_jobs > 1 {
                println!("Batch pairing ({total_jobs} episodes):");
                for (i, (v, s)) in jobs.iter().enumerate() {
                    let v_name = v
                        .as_ref()
                        .and_then(|p| p.file_name())
                        .and_then(|n| n.to_str())
                        .unwrap_or("-");
                    let s_name = s
                        .as_ref()
                        .and_then(|p| p.file_name())
                        .and_then(|n| n.to_str())
                        .unwrap_or("[embedded]");
                    println!("  {}. {} <-> {}", i + 1, v_name, s_name);
                }
            }
            let mut failures = 0usize;
            let mut seen_words: std::collections::HashSet<String> = std::collections::HashSet::new();

            for (idx, (video_path, subtitle_path)) in jobs.into_iter().enumerate() {
                if total_jobs > 1 {
                    let label = video_path
                        .as_ref()
                        .or(subtitle_path.as_ref())
                        .and_then(|p| p.file_name())
                        .and_then(|n| n.to_str())
                        .unwrap_or("episode");
                    println!("\n[{}/{}] Mining {label}...", idx + 1, total_jobs);
                }

                let (tx, rx) = tokio::sync::mpsc::channel(64);
                let listener = ui::spawn_progress_listener(rx);

                let req = MineRequest {
                    video_path,
                    subtitle_path,
                    deck_override: deck.clone(),
                    dry_run,
                    sub_offset_ms: sub_offset,
                    sync_mode_override,
                    ref_sub_path: ref_sub.clone(),
                    previously_seen_words: seen_words.clone(),
                    audio_stream_override: audio_track,
                };
                let res = run_mining_pipeline(&config, &req, Some(tx)).await;
                let _ = listener.await;

                match res {
                    Ok(summary) => {
                        jpautomine_core::pipeline::record_seen_words(
                            &mut seen_words,
                            &summary.candidates,
                        );
                        if dry_run {
                            println!("\n{}", ui::render_dry_run_table(&summary.candidates));
                        }
                        println!(
                            "Processed '{}': {} subtitle lines, {} candidates, {} created, {} skipped",
                            summary.source_name,
                            summary.subtitle_lines,
                            summary.candidates.len(),
                            summary.notes_created,
                            summary.notes_skipped
                        );
                    }
                    Err(err) => {
                        eprintln!("Error mining episode {}: {err:#}", idx + 1);
                        failures += 1;
                    }
                }
            }

            if failures > 0 {
                anyhow::bail!("{failures} episode(s) failed during batch mining");
            }
        }
        Commands::Sync {
            subtitle,
            reference,
            mode,
            offset,
            no_splits,
            split_penalty,
            output,
            audio_track,
        } => {
            let mut lines = parse_subtitle_file_with_config(&subtitle, &config.subtitles)?;
            let (video_path, ref_sub_path) = match &reference {
                Some(p) => {
                    let ext = p
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(|s| s.to_ascii_lowercase())
                        .unwrap_or_default();
                    if matches!(ext.as_str(), "srt" | "vtt" | "ass" | "ssa") {
                        (None, Some(p.as_path()))
                    } else {
                        (Some(p.as_path()), None)
                    }
                }
                None => (None, None),
            };
            if let Some(report) = sync_subtitles(
                &mut lines,
                video_path,
                ref_sub_path,
                mode.into(),
                split_penalty,
                no_splits,
                audio_track,
            )
            .await?
            {
                println!(
                    "Synced via {} (median offset: {:+} ms, {} segment(s))",
                    report.reference, report.median_offset_ms, report.split_count
                );
            }
            if offset != 0 {
                apply_manual_offset(&mut lines, offset);
                println!("Applied manual offset: {offset:+} ms");
            }
            let out_path = output.unwrap_or_else(|| {
                let stem = subtitle
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("subtitles");
                subtitle.with_file_name(format!("{stem}.synced.srt"))
            });
            std::fs::write(&out_path, format_srt(&lines))?;
            println!("Wrote {}", out_path.display());
        }
        Commands::Tracks { path } => {
            let tracks = jpautomine_core::media::probe_audio_tracks(&path).await?;
            if tracks.is_empty() {
                println!("No audio tracks found in {}", path.display());
            } else {
                let auto_jp = jpautomine_core::media::select_best_japanese_audio_track(&tracks);
                println!("Audio tracks in {}:", path.display());
                for t in &tracks {
                    let marker = if auto_jp == Some(t.stream_index) {
                        "  <-- Auto (JP)"
                    } else {
                        ""
                    };
                    println!("  {}{}", t.display_label(), marker);
                }
            }
        }
    }

    Ok(())
}

pub fn parse_yes_no_default_yes(input: &str) -> bool {
    let trimmed = input.trim().to_ascii_lowercase();
    matches!(trimmed.as_str(), "" | "y" | "yes" | "s" | "si" | "sí")
}

async fn maybe_prompt_sudachi_download(config: &Config) -> Result<()> {
    if resolve_sudachi_dict_path(config).is_ok() {
        return Ok(());
    }
    if !std::io::stdin().is_terminal() {
        return Ok(());
    }

    print!(
        "Sudachi dictionary (system_core.dic) not found. Download it automatically now? [Y/n]: "
    );
    std::io::stdout().flush()?;

    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;

    if parse_yes_no_default_yes(&answer) {
        let path = ui::download_sudachi_with_progress(SudachiDictVariant::Core).await?;
        println!("Installed Sudachi dictionary to {}", path.display());
    } else {
        println!("Skipped. You can download it later with: jpautomine dict download-sudachi");
    }

    Ok(())
}

async fn maybe_prompt_recommended_dicts_download() -> Result<()> {
    let mut mgr = DictionaryManager::open_default()?;
    if !mgr.list().is_empty() || !std::io::stdin().is_terminal() {
        return Ok(());
    }

    println!("Recommended Yomitan dictionaries:");
    for d in RecommendedDict::ALL {
        println!("  - {}: {}", d.display_name(), d.description());
    }
    print!(
        "No Yomitan dictionaries found. Download the recommended dictionaries (JMdict, JMnedict, Jiten, BCCWJ, アクセント辞典)? [Y/n]: "
    );
    std::io::stdout().flush()?;

    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;

    if parse_yes_no_default_yes(&answer) {
        ui::download_recommended_dicts_with_progress(&mut mgr, RecommendedDict::ALL, false).await?;
    } else {
        println!(
            "Skipped. You can download them later with: jpautomine dict download-recommended"
        );
    }

    Ok(())
}

pub fn suggest_card_key(anki_field: &str) -> &'static str {
    let lower = anki_field.to_ascii_lowercase();
    if lower.contains("audio") {
        "sentence_audio"
    } else if lower.contains("picture") || lower.contains("image") || lower.contains("screenshot") {
        "picture"
    } else if lower.contains("reading") || lower.contains("furigana") {
        "reading"
    } else if lower.contains("sentence") || lower.contains("context") {
        "sentence_highlighted"
    } else if lower.contains("main") || lower.contains("primary") {
        "glossary_first"
    } else if lower.contains("glossary") || lower.contains("def") || lower.contains("meaning") {
        "glossary_all"
    } else if lower.contains("pitch") {
        "pitch_accent"
    } else if lower.contains("freq") {
        "frequency_rank"
    } else if lower.contains("misc") || lower.contains("source") {
        "source_filename"
    } else if lower.contains("expr")
        || lower.contains("word")
        || lower.contains("vocab")
        || lower == "front"
    {
        if lower.contains("audio") {
            "{audio}"
        } else {
            "expression"
        }
    } else if lower == "audio" {
        "{audio}"
    } else {
        ""
    }
}

async fn handle_audio_command(action: AudioAction, config: &mut Config) -> Result<()> {
    match action {
        AudioAction::List => {
            println!("Expression audio enabled: {}", config.audio.enabled);
            let mut table = comfy_table::Table::new();
            table.set_header(["#", "Enabled", "Name", "Type", "URL"]);
            for (idx, src) in config.audio.sources.iter().enumerate() {
                table.add_row([
                    (idx + 1).to_string(),
                    if src.enabled { "yes" } else { "no" }.to_string(),
                    src.name.clone(),
                    src.kind.as_str().to_string(),
                    src.url.clone().unwrap_or_else(|| "-".to_string()),
                ]);
            }
            println!("{table}");
        }
        AudioAction::AddRecommended { only } => {
            let wanted: Vec<AudioSourceKind> = if only.is_empty() {
                vec![
                    AudioSourceKind::Jpod101,
                    AudioSourceKind::Jisho,
                    AudioSourceKind::LinguaLibre,
                    AudioSourceKind::Wiktionary,
                ]
            } else {
                only.into_iter().map(Into::into).collect()
            };
            let mut added = 0usize;
            for rec in AudioSourceConfig::recommended() {
                if wanted.contains(&rec.kind)
                    && !config.audio.sources.iter().any(|s| s.kind == rec.kind)
                {
                    config.audio.sources.push(rec);
                    added += 1;
                }
            }
            config.save_default()?;
            println!("Added {added} recommended audio source(s).");
        }
        AudioAction::Add { kind, name, url } => {
            let kind: AudioSourceKind = kind.into();
            if kind.requires_url() && url.as_deref().map(str::trim).unwrap_or("").is_empty() {
                anyhow::bail!("--url is required for {} sources", kind.as_str());
            }
            let display = name.unwrap_or_else(|| kind.display_name().to_string());
            config.audio.sources.push(AudioSourceConfig {
                name: display.clone(),
                kind,
                url: url.map(|u| u.trim().to_string()),
                enabled: true,
            });
            config.save_default()?;
            println!("Added audio source '{display}'.");
        }
        AudioAction::Remove { target } => {
            let idx = resolve_audio_source_index(&config.audio.sources, &target)?;
            let removed = config.audio.sources.remove(idx);
            config.save_default()?;
            println!("Removed audio source '{}'.", removed.name);
        }
        AudioAction::Enable { target } => {
            let idx = resolve_audio_source_index(&config.audio.sources, &target)?;
            config.audio.sources[idx].enabled = true;
            config.save_default()?;
            println!("Enabled '{}'.", config.audio.sources[idx].name);
        }
        AudioAction::Disable { target } => {
            let idx = resolve_audio_source_index(&config.audio.sources, &target)?;
            config.audio.sources[idx].enabled = false;
            config.save_default()?;
            println!("Disabled '{}'.", config.audio.sources[idx].name);
        }
        AudioAction::Move { index, direction } => {
            if index == 0 || index > config.audio.sources.len() {
                anyhow::bail!("index {index} out of range (1..={})", config.audio.sources.len());
            }
            let i = index - 1;
            match direction {
                MoveDirArg::Up if i > 0 => config.audio.sources.swap(i, i - 1),
                MoveDirArg::Down if i + 1 < config.audio.sources.len() => {
                    config.audio.sources.swap(i, i + 1)
                }
                _ => {}
            }
            config.save_default()?;
            println!("Updated audio source order.");
        }
        AudioAction::Test {
            expression,
            reading,
        } => {
            let read = reading.as_deref().unwrap_or(&expression);
            match test_expression_audio(&config.audio, &expression, read).await? {
                Some(audio) => println!(
                    "Matched '{}' ({} bytes, .{})",
                    audio.source_name,
                    audio.bytes.len(),
                    audio.extension
                ),
                None => println!("No expression audio found for '{expression}' ({read})."),
            }
        }
    }
    Ok(())
}

fn resolve_audio_source_index(sources: &[AudioSourceConfig], target: &str) -> Result<usize> {
    if let Ok(one_based) = target.parse::<usize>()
        && one_based >= 1
        && one_based <= sources.len()
    {
        return Ok(one_based - 1);
    }
    sources
        .iter()
        .position(|s| s.name.eq_ignore_ascii_case(target))
        .ok_or_else(|| anyhow::anyhow!("audio source '{target}' not found"))
}

pub fn format_anki_fields_snippet(note_type: &str, fields: &[String]) -> String {
    let mut out = String::new();
    out.push_str(&format!("# Note Type: {note_type}\n"));
    out.push_str(&format!(
        "# Valid CardData keys: {}\n",
        VALID_CARD_DATA_KEYS.join(", ")
    ));
    out.push_str("[field_mapping]\n");
    for field in fields {
        let suggested = suggest_card_key(field);
        out.push_str(&format!("{field} = \"{suggested}\"\n"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_cli_subcommands() {
        assert!(Cli::try_parse_from(["jpautomine", "dict", "list"]).is_ok());
        assert!(
            Cli::try_parse_from(["jpautomine", "dict", "import", "a.zip", "b.zip", "--low-ram"])
                .is_ok()
        );
        assert!(Cli::try_parse_from(["jpautomine", "dict", "download-sudachi"]).is_ok());
        assert!(Cli::try_parse_from(["jpautomine", "audio", "list"]).is_ok());
        assert!(Cli::try_parse_from(["jpautomine", "audio", "add-recommended"]).is_ok());
        assert!(
            Cli::try_parse_from([
                "jpautomine",
                "audio",
                "add",
                "custom-json",
                "--name",
                "Local",
                "--url",
                "http://localhost:5050/?term={term}",
            ])
            .is_ok()
        );
        assert!(Cli::try_parse_from(["jpautomine", "audio", "remove", "1"]).is_ok());
        assert!(Cli::try_parse_from(["jpautomine", "audio", "enable", "1"]).is_ok());
        assert!(Cli::try_parse_from(["jpautomine", "audio", "disable", "1"]).is_ok());
        assert!(Cli::try_parse_from(["jpautomine", "audio", "move", "2", "up"]).is_ok());
        assert!(Cli::try_parse_from(["jpautomine", "audio", "test", "猫", "ねこ"]).is_ok());
        assert!(
            Cli::try_parse_from([
                "jpautomine",
                "mine",
                "--sub-offset",
                "-1200",
                "--auto-sync",
                "--ref-sub",
                "ref.ass",
                "ep1.mkv",
            ])
            .is_ok()
        );
        assert!(
            Cli::try_parse_from([
                "jpautomine",
                "sync",
                "sub.srt",
                "--reference",
                "ep1.mkv",
                "--offset",
                "-500",
                "-o",
                "out.srt",
            ])
            .is_ok()
        );
        assert!(
            Cli::try_parse_from([
                "jpautomine",
                "dict",
                "download-sudachi",
                "--variant",
                "small"
            ])
            .is_ok()
        );
        assert!(Cli::try_parse_from(["jpautomine", "dict", "download-recommended"]).is_ok());
        assert!(
            Cli::try_parse_from([
                "jpautomine",
                "dict",
                "download-recommended",
                "--only",
                "jmdict",
                "--only",
                "bccwj",
                "--low-ram"
            ])
            .is_ok()
        );
        assert!(Cli::try_parse_from(["jpautomine", "anki-fields", "Lapis"]).is_ok());
        assert!(
            Cli::try_parse_from([
                "jpautomine",
                "mine",
                "ep01.mkv",
                "--sub",
                "ep01.ass",
                "--deck",
                "Anime",
                "--dry-run"
            ])
            .is_ok()
        );
    }

    #[test]
    fn formats_anki_fields_toml_snippet() {
        let snippet = format_anki_fields_snippet(
            "Lapis",
            &[
                "Expression".into(),
                "Sentence".into(),
                "SentenceAudio".into(),
                "CustomField".into(),
            ],
        );
        assert!(snippet.contains("[field_mapping]"));
        assert!(snippet.contains("Expression = \"expression\""));
        assert!(snippet.contains("Sentence = \"sentence_highlighted\""));
        assert!(snippet.contains("SentenceAudio = \"sentence_audio\""));
        assert!(snippet.contains("CustomField = \"\""));
    }

    #[test]
    fn parses_yes_no_prompt_answers() {
        assert!(parse_yes_no_default_yes(""));
        assert!(parse_yes_no_default_yes("y"));
        assert!(parse_yes_no_default_yes("YES"));
        assert!(parse_yes_no_default_yes("s"));
        assert!(parse_yes_no_default_yes("sí"));
        assert!(!parse_yes_no_default_yes("n"));
        assert!(!parse_yes_no_default_yes("no"));
    }
}
