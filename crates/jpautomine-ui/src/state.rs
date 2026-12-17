use std::collections::HashSet;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

use eframe::egui;
use jpautomine_core::anki::AnkiClient;
use jpautomine_core::audio::test_expression_audio;
use jpautomine_core::config::{Config, SubtitleSyncMode};
use jpautomine_core::dictionary::download::{RecommendedDict, download_and_import_recommended};
use jpautomine_core::dictionary::{DictionaryCategory, DictionaryManager, InstalledDictionary};
use jpautomine_core::events::MiningEvent;
use jpautomine_core::media::{
    AudioTrackInfo, extract_preview_audio_wav, extract_preview_card_audio,
    extract_preview_screenshot, probe_audio_tracks,
};
use jpautomine_core::pipeline::{
    AnalysisResult, ExportResult, MineRequest, analyze_mining_candidates, export_cards_to_anki,
};
use jpautomine_core::tokenizer::download::{DownloadProgress, SudachiDictVariant, download_sudachi_dict};
use jpautomine_core::tokenizer::resolve_sudachi_dict_path;

use crate::preview_media::{AudioPreviewHandle, spawn_ffplay_file, spawn_os_wav_player};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppTab {
    Mine,
    Dictionaries,
    Config,
}

pub use jpautomine_core::config::UiTheme as ThemePreference;

#[derive(Debug)]
pub enum UiMessage {
    AnkiRefreshed {
        connected: bool,
        decks: Vec<String>,
        models: Vec<String>,
        model_fields: Vec<String>,
        error: Option<String>,
    },
    ModelFieldsLoaded {
        model_name: String,
        fields: Vec<String>,
    },
    SudachiProgress(DownloadProgress),
    SudachiFinished(Result<PathBuf, String>),
    DictDownloadProgress {
        current_index: usize,
        total: usize,
        dict_name: String,
        progress: DownloadProgress,
    },
    DictDownloadFinished {
        imported: usize,
        errors: Vec<String>,
    },
    LocalDictImportFinished {
        imported: usize,
        errors: Vec<String>,
    },
    MiningEvent(MiningEvent),
    PreviewFinished {
        job_index: usize,
        result: Result<AnalysisResult, String>,
    },
    BatchPreviewDone {
        cancelled: bool,
    },
    ExportFinished {
        job_index: usize,
        source_name: String,
        result: Result<ExportResult, String>,
    },
    BatchExportDone {
        cancelled: bool,
    },
    BusyLabelUpdate(String),
    AudioTestFinished(Result<String, String>),
    DictLookupFinished(Result<String, String>),
    AudioTracksProbed {
        video_path: PathBuf,
        tracks: Vec<AudioTrackInfo>,
    },
    PreviewAudioFinished {
        row_index: usize,
        play_id: u64,
        error: Option<String>,
    },
    PreviewImageReady {
        word: String,
        sentence: String,
        timestamp_label: String,
        path: PathBuf,
        rgba: Option<(usize, usize, Vec<u8>)>,
        error: Option<String>,
    },
}

pub struct AppState {
    pub config: Config,
    pub saved_config: Config,
    pub active_tab: AppTab,
    pub show_onboarding: bool,

    pub runtime: Arc<tokio::runtime::Runtime>,
    pub tx: mpsc::Sender<UiMessage>,
    pub rx: mpsc::Receiver<UiMessage>,

    // Environment & Anki status
    pub anki_connected: Option<bool>,
    pub anki_error: Option<String>,
    pub decks: Vec<String>,
    pub models: Vec<String>,
    pub model_fields: Vec<String>,
    pub loaded_fields_for_model: String,
    pub sudachi_path: Option<PathBuf>,
    pub ffmpeg_ok: bool,
    pub ffprobe_ok: bool,

    // Dictionaries cache
    pub dicts: Vec<InstalledDictionary>,
    pub term_dicts: Vec<InstalledDictionary>,
    pub freq_dicts: Vec<InstalledDictionary>,
    pub pitch_dicts: Vec<InstalledDictionary>,

    // Download / background task state
    pub busy_label: Option<String>,
    pub cancel_flag: Arc<AtomicBool>,
    pub can_cancel: bool,
    pub download_progress: Option<(u64, Option<u64>)>,
    pub status_banner: Option<(bool, String)>,
    pub audio_test_result: Option<(bool, String)>,
    pub dict_lookup_result: Option<(bool, String)>,
    pub ignored_words_version: u64,
    pub audio_preview: AudioPreviewHandle, // (is_error, message)
}

impl AppState {
    pub fn new(config: Config) -> Self {
        let runtime = Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .expect("failed to build tokio runtime"),
        );
        let (tx, rx) = mpsc::channel();
        let show_onboarding = !config.onboarding_completed;

        let mut state = Self {
            saved_config: config.clone(),
            config,
            active_tab: AppTab::Mine,
            show_onboarding,
            runtime,
            tx,
            rx,
            anki_connected: None,
            anki_error: None,
            decks: Vec::new(),
            models: Vec::new(),
            model_fields: Vec::new(),
            loaded_fields_for_model: String::new(),
            sudachi_path: None,
            ffmpeg_ok: false,
            ffprobe_ok: false,
            dicts: Vec::new(),
            term_dicts: Vec::new(),
            freq_dicts: Vec::new(),
            pitch_dicts: Vec::new(),
            busy_label: None,
            cancel_flag: Arc::new(AtomicBool::new(false)),
            can_cancel: false,
            download_progress: None,
            status_banner: None,
            audio_test_result: None,
            dict_lookup_result: None,
            ignored_words_version: 0,
            audio_preview: AudioPreviewHandle::default(),
        };
        state.refresh_local_status();
        state
    }

    pub fn is_config_dirty(&self) -> bool {
        self.config != self.saved_config
    }

    pub fn save_config(&mut self) {
        match self.config.save_default() {
            Ok(()) => {
                self.saved_config = self.config.clone();
                self.status_banner = Some((false, "Settings saved to config.toml.".into()));
            }
            Err(err) => {
                self.status_banner = Some((true, format!("Failed to save config: {err:#}")));
            }
        }
    }

    pub fn refresh_local_status(&mut self) {
        self.sudachi_path = resolve_sudachi_dict_path(&self.config).ok();
        self.ffmpeg_ok = command_exists("ffmpeg");
        self.ffprobe_ok = command_exists("ffprobe");

        if let Ok(mgr) = DictionaryManager::open_default() {
            self.dicts = mgr.list().to_vec();
            self.term_dicts = mgr
                .list_by_category(DictionaryCategory::Term)
                .into_iter()
                .cloned()
                .collect();
            self.freq_dicts = mgr
                .list_by_category(DictionaryCategory::Frequency)
                .into_iter()
                .cloned()
                .collect();
            self.pitch_dicts = mgr
                .list_by_category(DictionaryCategory::Pitch)
                .into_iter()
                .cloned()
                .collect();
        }
    }

    pub fn spawn_anki_refresh(&self, ctx: &egui::Context) {
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let url = self.config.anki.url.clone();
        let note_type = self.config.anki.note_type.clone();

        self.runtime.spawn(async move {
            let client = AnkiClient::new(&url);
            let msg = match client.deck_names().await {
                Ok(decks) => {
                    let models = client.model_names().await.unwrap_or_default();
                    let model_fields = if !note_type.is_empty() {
                        client.model_field_names(&note_type).await.unwrap_or_default()
                    } else {
                        Vec::new()
                    };
                    UiMessage::AnkiRefreshed {
                        connected: true,
                        decks,
                        models,
                        model_fields,
                        error: None,
                    }
                }
                Err(err) => UiMessage::AnkiRefreshed {
                    connected: false,
                    decks: Vec::new(),
                    models: Vec::new(),
                    model_fields: Vec::new(),
                    error: Some(format!("{err:#}")),
                },
            };
            let _ = tx.send(msg);
            ctx.request_repaint();
        });
    }

    pub fn spawn_load_model_fields(&self, ctx: &egui::Context, model_name: String) {
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let url = self.config.anki.url.clone();

        self.runtime.spawn(async move {
            let client = AnkiClient::new(&url);
            if let Ok(fields) = client.model_field_names(&model_name).await {
                let _ = tx.send(UiMessage::ModelFieldsLoaded { model_name, fields });
                ctx.request_repaint();
            }
        });
    }

    pub fn spawn_download_sudachi(&mut self, ctx: &egui::Context, variant: SudachiDictVariant) {
        self.busy_label = Some(format!("Downloading Sudachi ({})...", variant.filename()));
        self.download_progress = Some((0, None));
        let tx = self.tx.clone();
        let ctx = ctx.clone();

        self.runtime.spawn(async move {
            let res = download_sudachi_dict(variant, |p| {
                let _ = tx.send(UiMessage::SudachiProgress(p));
                ctx.request_repaint();
            })
            .await
            .map_err(|e| format!("{e:#}"));
            let _ = tx.send(UiMessage::SudachiFinished(res));
            ctx.request_repaint();
        });
    }

    pub fn spawn_download_recommended_dicts(
        &mut self,
        ctx: &egui::Context,
        dicts: Vec<RecommendedDict>,
        low_ram: bool,
    ) {
        if dicts.is_empty() {
            return;
        }
        self.busy_label = Some("Downloading recommended dictionaries...".into());
        self.download_progress = Some((0, None));
        let tx = self.tx.clone();
        let ctx = ctx.clone();

        self.runtime.spawn(async move {
            let mut mgr = match DictionaryManager::open_default() {
                Ok(m) => m,
                Err(e) => {
                    let _ = tx.send(UiMessage::DictDownloadFinished {
                        imported: 0,
                        errors: vec![format!("{e:#}")],
                    });
                    ctx.request_repaint();
                    return;
                }
            };
            let total = dicts.len();
            let mut imported = 0usize;
            let mut errors = Vec::new();
            for (idx, dict) in dicts.into_iter().enumerate() {
                let name = dict.display_name().to_string();
                let res = download_and_import_recommended(&mut mgr, dict, low_ram, |p| {
                    let _ = tx.send(UiMessage::DictDownloadProgress {
                        current_index: idx + 1,
                        total,
                        dict_name: name.clone(),
                        progress: p,
                    });
                    ctx.request_repaint();
                })
                .await;
                match res {
                    Ok(_) => imported += 1,
                    Err(e) => errors.push(format!("{name}: {e:#}")),
                }
            }
            let _ = tx.send(UiMessage::DictDownloadFinished { imported, errors });
            ctx.request_repaint();
        });
    }

    pub fn spawn_import_local_zips(&mut self, ctx: &egui::Context, paths: Vec<PathBuf>, low_ram: bool) {
        if paths.is_empty() {
            return;
        }
        self.busy_label = Some(format!("Importing {} dictionary archive(s)...", paths.len()));
        let tx = self.tx.clone();
        let ctx = ctx.clone();

        self.runtime.spawn(async move {
            let tx_blocking = tx.clone();
            let ctx_blocking = ctx.clone();
            let (imported, errors) = tokio::task::spawn_blocking(move || {
                let mut mgr = match DictionaryManager::open_default() {
                    Ok(m) => m,
                    Err(e) => {
                        return (0usize, vec![format!("{e:#}")]);
                    }
                };
                let total = paths.len();
                let mut imported = 0usize;
                let mut errors = Vec::new();
                for (idx, path) in paths.into_iter().enumerate() {
                    let name = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("archive.zip");
                    let _ = tx_blocking.send(UiMessage::BusyLabelUpdate(format!(
                        "[{}/{total}] Importing {name}...",
                        idx + 1
                    )));
                    ctx_blocking.request_repaint();
                    match mgr.import_zip(&path, low_ram) {
                        Ok(_) => imported += 1,
                        Err(e) => errors.push(format!("{}: {e:#}", path.display())),
                    }
                }
                (imported, errors)
            })
            .await
            .unwrap_or_else(|e| (0, vec![format!("Import task panicked: {e}")]));

            let _ = tx.send(UiMessage::LocalDictImportFinished { imported, errors });
            ctx.request_repaint();
        });
    }

    pub fn request_cancel(&self) {
        self.cancel_flag.store(true, Ordering::SeqCst);
    }

    pub fn append_ignored_words(&mut self, words: &[&str]) -> anyhow::Result<usize> {
        let path = self.config.ignored_words_path()?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let existing = if path.exists() {
            std::fs::read_to_string(&path)?
        } else {
            String::new()
        };
        let mut set: HashSet<String> = existing
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(ToString::to_string)
            .collect();

        let mut to_append = Vec::new();
        for w in words {
            let trimmed = w.trim();
            if !trimmed.is_empty() && set.insert(trimmed.to_string()) {
                to_append.push(trimmed.to_string());
            }
        }
        if to_append.is_empty() {
            return Ok(0);
        }

        let mut new_content = existing;
        if !new_content.is_empty() && !new_content.ends_with('\n') {
            new_content.push('\n');
        }
        for w in &to_append {
            new_content.push_str(w);
            new_content.push('\n');
        }
        std::fs::write(&path, new_content)?;
        self.ignored_words_version = self.ignored_words_version.wrapping_add(1);
        Ok(to_append.len())
    }

    pub fn spawn_probe_audio_tracks(&self, ctx: &egui::Context, video_paths: Vec<PathBuf>) {
        if video_paths.is_empty() {
            return;
        }
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        self.runtime.spawn(async move {
            for vp in video_paths {
                if let Ok(tracks) = probe_audio_tracks(&vp).await {
                    let _ = tx.send(UiMessage::AudioTracksProbed {
                        video_path: vp,
                        tracks,
                    });
                    ctx.request_repaint();
                }
            }
        });
    }

    pub fn spawn_preview_jobs(
        &mut self,
        ctx: &egui::Context,
        jobs: Vec<(Option<PathBuf>, Option<PathBuf>, i64, Option<usize>)>,
        deck_override: Option<String>,
        sync_mode_override: Option<SubtitleSyncMode>,
    ) {
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let config = self.config.clone();
        self.cancel_flag.store(false, Ordering::SeqCst);
        self.can_cancel = true;
        let cancel = Arc::clone(&self.cancel_flag);
        self.busy_label = Some("Analyzing subtitles...".into());

        self.runtime.spawn(async move {
            let (ev_tx, mut ev_rx) = tokio::sync::mpsc::channel(64);
            let tx_ev = tx.clone();
            let ctx_ev = ctx.clone();
            let forwarder = tokio::spawn(async move {
                while let Some(ev) = ev_rx.recv().await {
                    let _ = tx_ev.send(UiMessage::MiningEvent(ev));
                    ctx_ev.request_repaint();
                }
            });

            let mut seen_words: HashSet<String> = HashSet::new();
            let mut cancelled = false;
            for (job_index, (video_path, subtitle_path, sub_offset_ms, audio_stream_override)) in
                jobs.into_iter().enumerate()
            {
                if cancel.load(Ordering::SeqCst) {
                    cancelled = true;
                    break;
                }
                let req = MineRequest {
                    video_path,
                    subtitle_path,
                    deck_override: deck_override.clone(),
                    dry_run: true,
                    sub_offset_ms,
                    sync_mode_override,
                    ref_sub_path: None,
                    previously_seen_words: seen_words.clone(),
                    audio_stream_override,
                };
                let res = analyze_mining_candidates(&config, &req, Some(ev_tx.clone()))
                    .await
                    .map_err(|e| format!("{e:#}"));
                if let Ok(ref analysis) = res {
                    jpautomine_core::pipeline::record_seen_words(
                        &mut seen_words,
                        &analysis.candidates,
                    );
                }
                let _ = tx.send(UiMessage::PreviewFinished {
                    job_index,
                    result: res,
                });
                ctx.request_repaint();
            }
            drop(ev_tx);
            let _ = forwarder.await;
            let _ = tx.send(UiMessage::BatchPreviewDone { cancelled });
            ctx.request_repaint();
        });
    }

    pub fn spawn_export_jobs(
        &mut self,
        ctx: &egui::Context,
        jobs: Vec<(
            Option<PathBuf>,
            String,
            String,
            Vec<jpautomine_core::card::CardData>,
            Option<usize>,
        )>,
        deck_override: Option<String>,
    ) {
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let config = self.config.clone();
        self.cancel_flag.store(false, Ordering::SeqCst);
        self.can_cancel = true;
        let cancel = Arc::clone(&self.cancel_flag);
        self.busy_label = Some("Exporting cards to Anki...".into());

        self.runtime.spawn(async move {
            let (ev_tx, mut ev_rx) = tokio::sync::mpsc::channel(64);
            let tx_ev = tx.clone();
            let ctx_ev = ctx.clone();
            let forwarder = tokio::spawn(async move {
                while let Some(ev) = ev_rx.recv().await {
                    let _ = tx_ev.send(UiMessage::MiningEvent(ev));
                    ctx_ev.request_repaint();
                }
            });

            let mut cancelled = false;
            for (job_index, (video_path, source_name, source_stem, mut cards, audio_stream_override)) in
                jobs.into_iter().enumerate()
            {
                if cancel.load(Ordering::SeqCst) {
                    cancelled = true;
                    break;
                }
                let res = export_cards_to_anki(
                    &config,
                    &mut cards,
                    video_path.as_deref(),
                    &source_name,
                    &source_stem,
                    deck_override.as_deref(),
                    audio_stream_override,
                    Some(ev_tx.clone()),
                )
                .await
                .map_err(|e| format!("{e:#}"));
                let _ = tx.send(UiMessage::ExportFinished {
                    job_index,
                    source_name,
                    result: res,
                });
                ctx.request_repaint();
            }
            drop(ev_tx);
            let _ = forwarder.await;
            let _ = tx.send(UiMessage::BatchExportDone { cancelled });
            ctx.request_repaint();
        });
    }

    pub fn spawn_dict_lookup(&mut self, ctx: &egui::Context, expression: String, reading: String) {
        self.busy_label = Some(format!("Looking up '{expression}'..."));
        self.dict_lookup_result = None;
        let tx = self.tx.clone();
        let ctx = ctx.clone();

        self.runtime.spawn(async move {
            let res = tokio::task::spawn_blocking(move || -> anyhow::Result<String> {
                use jpautomine_core::dictionary::DictionaryLookup;
                use jpautomine_core::dictionary::structured_content::glossary_json_to_plain_items;

                let mgr = DictionaryManager::open_default()?;
                let engine = mgr.load_engine()?;
                let r_opt = (!reading.trim().is_empty()).then_some(reading.trim());
                let Some(entry) = engine.lookup(expression.trim(), r_opt)? else {
                    return Ok(format!("No dictionary entry found for '{}'.", expression.trim()));
                };

                let mut lines = Vec::new();
                let header = if entry.reading.is_empty() {
                    entry.expression.clone()
                } else {
                    format!("{} [{}]", entry.expression, entry.reading)
                };
                lines.push(header);
                if !entry.pitches.is_empty() {
                    let pitches: Vec<String> = entry
                        .pitches
                        .iter()
                        .map(|p| format!("[{}] {}", p.position, p.pattern))
                        .collect();
                    lines.push(format!("Pitch: {}", pitches.join(", ")));
                }
                if !entry.frequencies.is_empty() {
                    let freqs: Vec<String> = entry
                        .frequencies
                        .iter()
                        .take(4)
                        .map(|f| format!("{}: {}", f.dict_name, f.display_value))
                        .collect();
                    lines.push(format!("Freq: {}", freqs.join(" | ")));
                }
                for g in entry.glossaries.iter().take(4) {
                    let items = glossary_json_to_plain_items(&g.raw_glossary);
                    if !items.is_empty() {
                        let preview: Vec<String> = items.into_iter().take(3).collect();
                        lines.push(format!("[{}] {}", g.dict_name, preview.join("; ")));
                    }
                }
                Ok(lines.join("\n"))
            })
            .await
            .unwrap_or_else(|e| Err(anyhow::anyhow!("Lookup task panicked: {e}")))
            .map_err(|e| format!("{e:#}"));

            let _ = tx.send(UiMessage::DictLookupFinished(res));
            ctx.request_repaint();
        });
    }

    pub fn spawn_audio_test(&mut self, ctx: &egui::Context, expression: String, reading: String) {
        self.busy_label = Some(format!("Testing expression audio for '{expression}'..."));
        self.audio_test_result = None;
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let audio_cfg = self.config.audio.clone();

        self.runtime.spawn(async move {
            let msg = match test_expression_audio(&audio_cfg, &expression, &reading).await {
                Ok(Some(audio)) => UiMessage::AudioTestFinished(Ok(format!(
                    "Matched '{}' ({} bytes, .{})",
                    audio.source_name,
                    audio.bytes.len(),
                    audio.extension
                ))),
                Ok(None) => UiMessage::AudioTestFinished(Err(format!(
                    "No expression audio found for '{expression}' ({reading})."
                ))),
                Err(e) => UiMessage::AudioTestFinished(Err(format!("{e:#}"))),
            };
            let _ = tx.send(msg);
            ctx.request_repaint();
        });
    }

    pub fn stop_preview_audio(&self) {
        self.audio_preview.stop();
    }

    pub fn spawn_preview_audio(
        &self,
        ctx: &egui::Context,
        row_index: usize,
        video_path: PathBuf,
        start_ms: u64,
        end_ms: u64,
        audio_stream_override: Option<usize>,
    ) -> u64 {
        self.audio_preview.stop();
        let play_id = self.audio_preview.allocate_id();
        let media_cfg = self.config.media.clone();
        let handle = self.audio_preview.clone();
        let tx = self.tx.clone();
        let ctx = ctx.clone();

        self.runtime.spawn(async move {
            let mut temp_files: Vec<PathBuf> = Vec::new();
            let card_audio_path = std::env::temp_dir().join(format!(
                "jpautomine_preview_card_{play_id}.{}",
                media_cfg.audio_format.extension()
            ));

            let child_res = match extract_preview_card_audio(
                &video_path,
                start_ms,
                end_ms,
                &media_cfg,
                &card_audio_path,
                audio_stream_override,
            )
            .await
            {
                Ok(()) => {
                    temp_files.push(card_audio_path.clone());
                    match spawn_ffplay_file(&card_audio_path) {
                        Ok(child) => Ok(child),
                        Err(_) => {
                            let wav_path = std::env::temp_dir()
                                .join(format!("jpautomine_preview_audio_{play_id}.wav"));
                            match extract_preview_audio_wav(
                                &video_path,
                                start_ms,
                                end_ms,
                                media_cfg.audio_padding_ms,
                                &wav_path,
                                audio_stream_override,
                            )
                            .await
                            {
                                Ok(()) => {
                                    temp_files.push(wav_path.clone());
                                    spawn_os_wav_player(&wav_path)
                                        .map_err(|e| format!("Failed to play preview audio: {e}"))
                                }
                                Err(e) => Err(format!("{e:#}")),
                            }
                        }
                    }
                }
                Err(e) => Err(format!("{e:#}")),
            };

            let error = match child_res {
                Ok(child) => {
                    handle.register(play_id, child);
                    let h = handle.clone();
                    let _ = tokio::task::spawn_blocking(move || h.poll_until_done(play_id)).await;
                    None
                }
                Err(e) => Some(e),
            };

            for p in temp_files {
                let _ = std::fs::remove_file(p);
            }

            let _ = tx.send(UiMessage::PreviewAudioFinished {
                row_index,
                play_id,
                error,
            });
            ctx.request_repaint();
        });

        play_id
    }

    pub fn spawn_preview_image(
        &self,
        ctx: &egui::Context,
        word: String,
        sentence: String,
        video_path: PathBuf,
        start_ms: u64,
        end_ms: u64,
    ) {
        let mid_ms = start_ms.saturating_add(end_ms) / 2;
        let total_secs = mid_ms / 1000;
        let timestamp_label = format!(
            "{:02}:{:02}:{:02}.{:03}",
            total_secs / 3600,
            (total_secs % 3600) / 60,
            total_secs % 60,
            mid_ms % 1000
        );
        let height = self.config.media.screenshot_height;
        let tx = self.tx.clone();
        let ctx = ctx.clone();

        self.runtime.spawn(async move {
            let out_path =
                std::env::temp_dir().join(format!("jpautomine_preview_img_{mid_ms}.png"));
            let res = match extract_preview_screenshot(
                &video_path,
                start_ms,
                end_ms,
                height,
                &out_path,
            )
            .await
            {
                Ok(()) => match std::fs::read(&out_path) {
                    Ok(bytes) => {
                        match image::load_from_memory_with_format(&bytes, image::ImageFormat::Png) {
                            Ok(img) => {
                                let rgba = img.to_rgba8();
                                let (w, h) = rgba.dimensions();
                                (Some((w as usize, h as usize, rgba.into_raw())), None)
                            }
                            Err(e) => (None, Some(format!("Failed to decode PNG: {e}"))),
                        }
                    }
                    Err(e) => (None, Some(format!("Failed to read screenshot: {e}"))),
                },
                Err(e) => (None, Some(format!("{e:#}"))),
            };

            let _ = tx.send(UiMessage::PreviewImageReady {
                word,
                sentence,
                timestamp_label,
                path: out_path,
                rgba: res.0,
                error: res.1,
            });
            ctx.request_repaint();
        });
    }
}

fn command_exists(cmd: &str) -> bool {
    let mut c = Command::new(cmd);
    c.arg("-version").stdin(std::process::Stdio::null());
    jpautomine_core::media::apply_no_window_std(&mut c);
    c.output().map(|o| o.status.success()).unwrap_or(false)
}
