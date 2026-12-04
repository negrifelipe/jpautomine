mod batch;
mod ui;

use std::io::{IsTerminal, Write};
use std::path::PathBuf;

use anyhow::Result;
use clap::{Parser, Subcommand, ValueEnum};
use jpautomine_core::anki::AnkiClient;
use jpautomine_core::card::VALID_CARD_DATA_KEYS;
use jpautomine_core::config::Config;
use jpautomine_core::dictionary::DictionaryManager;
use jpautomine_core::dictionary::download::RecommendedDict;
use jpautomine_core::pipeline::{MineRequest, run_mining_pipeline};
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
    },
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
    let config = Config::load_default()?;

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
        } => {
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
                };
                let res = run_mining_pipeline(&config, &req, Some(tx)).await;
                let _ = listener.await;

                match res {
                    Ok(summary) => {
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
        "expression"
    } else {
        ""
    }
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
