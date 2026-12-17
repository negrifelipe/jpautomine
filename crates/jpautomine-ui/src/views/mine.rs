use std::path::PathBuf;

use eframe::egui;
use egui_extras::{Column, TableBuilder};
use jpautomine_core::batch::discover_mining_jobs;
use jpautomine_core::card::CardData;
use jpautomine_core::config::SubtitleSyncMode;
use jpautomine_core::events::MiningEvent;
use jpautomine_core::media::{AudioTrackInfo, select_best_japanese_audio_track};
use jpautomine_core::pipeline::{AnalysisResult, ExportResult};

use crate::preview_media::open_file_externally;
use crate::state::AppState;

#[derive(Debug, Clone, Default)]
pub enum JobStatus {
    #[default]
    Pending,
    Analyzed(usize),
    Failed(String),
}

#[derive(Debug, Clone)]
pub struct QueuedJob {
    pub video_path: Option<PathBuf>,
    pub subtitle_path: Option<PathBuf>,
    pub offset_ms: i64,
    pub status: JobStatus,
    pub audio_tracks: Vec<AudioTrackInfo>,
    pub audio_tracks_probed: bool,
    pub audio_stream_override: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CandidateSortMode {
    #[default]
    Appearance,
    FreqAsc,
    FreqDesc,
    WordAsc,
}

impl CandidateSortMode {
    fn label(self) -> &'static str {
        match self {
            Self::Appearance => "Appearance",
            Self::FreqAsc => "Freq ↑",
            Self::FreqDesc => "Freq ↓",
            Self::WordAsc => "Word A–Z",
        }
    }
}

#[derive(Debug, Clone)]
pub struct PreviewCandidateRow {
    pub selected: bool,
    pub job_index: usize,
    pub episode_name: String,
    pub card: CardData,
}

pub struct ImagePreviewModal {
    pub word: String,
    pub sentence: String,
    pub timestamp_label: String,
    pub path: PathBuf,
    pub texture: egui::TextureHandle,
    pub size: [f32; 2],
}

#[derive(Default)]
pub struct MineView {
    pub jobs: Vec<QueuedJob>,
    pub deck_override: String,
    pub sync_mode_override: Option<SubtitleSyncMode>,
    pub preview_rows: Vec<PreviewCandidateRow>,
    pub job_analyses: Vec<Option<AnalysisResult>>,
    pub media_progress: Option<(usize, usize, String)>,
    pub audio_progress: Option<(usize, usize, String)>,
    pub sync_notes: Vec<String>,
    pub warnings: Vec<String>,
    pub errors: Vec<String>,
    pub export_totals: Option<(usize, usize)>,
    pub pending_export_after_preview: bool,
    pub playing_preview: Option<(usize, u64)>,
    pub loading_image_row: Option<usize>,
    pub image_modal: Option<ImagePreviewModal>,
    pub search_query: String,
    pub filter_episode: Option<usize>,
    pub sort_mode: CandidateSortMode,
}

impl MineView {
    fn job_display_name(&self, job_index: usize) -> String {
        self.jobs
            .get(job_index)
            .and_then(|j| j.video_path.as_ref().or(j.subtitle_path.as_ref()))
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("Episode {}", job_index + 1))
    }

    pub fn add_paths(&mut self, ctx: &egui::Context, paths: Vec<PathBuf>, state: &mut AppState) {
        let mut added = 0usize;
        let mut new_videos: Vec<PathBuf> = Vec::new();
        let prev_errors = self.errors.len();
        for path in paths {
            match discover_mining_jobs(&path, None) {
                Ok(discovered) => {
                    for (video_path, subtitle_path) in discovered {
                        if let Some(vp) = &video_path {
                            new_videos.push(vp.clone());
                        }
                        self.jobs.push(QueuedJob {
                            video_path,
                            subtitle_path,
                            offset_ms: 0,
                            status: JobStatus::Pending,
                            audio_tracks: Vec::new(),
                            audio_tracks_probed: false,
                            audio_stream_override: None,
                        });
                        added += 1;
                    }
                }
                Err(err) => {
                    self.errors.push(format!("{}: {err:#}", path.display()));
                }
            }
        }
        if !new_videos.is_empty() {
            state.spawn_probe_audio_tracks(ctx, new_videos);
        }
        let new_errors = self.errors.len().saturating_sub(prev_errors);
        if new_errors == 1 {
            state.status_banner = self.errors.last().cloned().map(|e| (true, e));
        } else if new_errors > 1 {
            state.status_banner = Some((
                true,
                format!("{new_errors} path(s) failed to queue (see errors below)."),
            ));
        }
        if added > 0 {
            self.preview_rows.clear();
            self.job_analyses.clear();
            self.export_totals = None;
        }
    }

    pub fn handle_audio_tracks_probed(&mut self, video_path: PathBuf, tracks: Vec<AudioTrackInfo>) {
        for job in &mut self.jobs {
            if job.video_path.as_ref() == Some(&video_path) {
                job.audio_tracks = tracks.clone();
                job.audio_tracks_probed = true;
            }
        }
    }

    pub fn handle_mining_event(&mut self, ev: MiningEvent, state: &mut AppState) {
        match ev {
            MiningEvent::SubtitlesParsed { source, line_count } => {
                if state.busy_label.is_some() {
                    state.busy_label = Some(format!("Parsed {line_count} lines from {source}..."));
                }
            }
            MiningEvent::SubtitlesSynced {
                reference,
                median_offset_ms,
                split_count,
            } => {
                self.sync_notes.push(format!(
                    "Synced via {reference} (median offset: {median_offset_ms:+} ms, {split_count} segment(s))"
                ));
            }
            MiningEvent::KnownWordsLoaded { count } => {
                if state.busy_label.is_some() {
                    state.busy_label = Some(format!("Loaded {count} known words; filtering..."));
                }
            }
            MiningEvent::CandidatesFiltered {
                total_lines,
                candidate_count,
                after_frequency_count,
            } => {
                if state.busy_label.is_some() {
                    state.busy_label = Some(format!(
                        "Filtered {total_lines} lines -> {candidate_count} i+1 -> {after_frequency_count} after frequency"
                    ));
                }
            }
            MiningEvent::MediaProgress {
                current,
                total,
                word,
            } => {
                self.media_progress = Some((current, total, word));
            }
            MiningEvent::ExpressionAudioProgress {
                current,
                total,
                word,
                ..
            } => {
                self.audio_progress = Some((current, total, word));
            }
            MiningEvent::NotesUploaded { .. } => {}
            MiningEvent::Warning { message } => {
                self.warnings.push(message);
            }
        }
    }

    pub fn handle_preview_finished(
        &mut self,
        job_index: usize,
        result: Result<AnalysisResult, String>,
        state: &mut AppState,
    ) {
        if self.job_analyses.len() <= job_index {
            self.job_analyses.resize(job_index + 1, None);
        }
        match result {
            Ok(analysis) => {
                if let Some(job) = self.jobs.get_mut(job_index) {
                    job.status = JobStatus::Analyzed(analysis.candidates.len());
                }
                for card in &analysis.candidates {
                    self.preview_rows.push(PreviewCandidateRow {
                        selected: true,
                        job_index,
                        episode_name: analysis.source_name.clone(),
                        card: card.clone(),
                    });
                }
                self.job_analyses[job_index] = Some(analysis);
            }
            Err(err) => {
                if let Some(job) = self.jobs.get_mut(job_index) {
                    job.status = JobStatus::Failed(err.clone());
                }
                let name = self.job_display_name(job_index);
                let msg = format!("Episode {} ({name}): {err}", job_index + 1);
                self.errors.push(msg.clone());
                state.status_banner = Some((
                    true,
                    if self.errors.len() == 1 {
                        msg
                    } else {
                        format!(
                            "{} episode(s) failed so far (see errors below).",
                            self.errors.len()
                        )
                    },
                ));
            }
        }
    }

    pub fn handle_batch_preview_done(
        &mut self,
        ctx: &egui::Context,
        state: &mut AppState,
        cancelled: bool,
    ) {
        state.busy_label = None;
        if cancelled {
            self.pending_export_after_preview = false;
            state.status_banner = Some((
                true,
                format!(
                    "Preview cancelled ({} candidate(s) found before cancellation).",
                    self.preview_rows.len()
                ),
            ));
        } else if self.pending_export_after_preview {
            self.pending_export_after_preview = false;
            self.start_export(ctx, state, false);
        } else if self.errors.is_empty() {
            state.status_banner = Some((
                false,
                format!(
                    "Preview complete: {} candidate(s) found.",
                    self.preview_rows.len()
                ),
            ));
        } else {
            state.status_banner = Some((
                true,
                format!(
                    "Preview complete: {} candidate(s) found, {} episode(s) failed (see errors below).",
                    self.preview_rows.len(),
                    self.errors.len()
                ),
            ));
        }
    }

    pub fn handle_export_finished(
        &mut self,
        _job_index: usize,
        source_name: String,
        result: Result<ExportResult, String>,
        state: &mut AppState,
    ) {
        match result {
            Ok(res) => {
                let (created, skipped) = self.export_totals.unwrap_or((0, 0));
                self.export_totals = Some((created + res.notes_created, skipped + res.notes_skipped));
            }
            Err(err) => {
                let msg = format!("Export failed ({source_name}): {err}");
                self.errors.push(msg.clone());
                state.status_banner = Some((
                    true,
                    if self.errors.len() == 1 {
                        msg
                    } else {
                        format!(
                            "{} error(s) so far (see errors below).",
                            self.errors.len()
                        )
                    },
                ));
            }
        }
    }

    pub fn handle_batch_export_done(&mut self, state: &mut AppState, cancelled: bool) {
        state.busy_label = None;
        self.media_progress = None;
        self.audio_progress = None;
        if let Some((created, skipped)) = self.export_totals {
            if cancelled {
                state.status_banner = Some((
                    true,
                    format!("Mining cancelled: {created} note(s) created, {skipped} skipped."),
                ));
            } else if self.errors.is_empty() {
                state.status_banner = Some((
                    false,
                    format!("Mining complete: {created} note(s) created, {skipped} skipped."),
                ));
            } else {
                state.status_banner = Some((
                    true,
                    format!(
                        "Mining complete: {created} note(s) created, {skipped} skipped, {} error(s) (see errors below).",
                        self.errors.len()
                    ),
                ));
            }
        }
    }

    pub fn handle_preview_audio_finished(
        &mut self,
        row_index: usize,
        play_id: u64,
        error: Option<String>,
        state: &mut AppState,
    ) {
        if self.playing_preview == Some((row_index, play_id)) {
            self.playing_preview = None;
        }
        if let Some(err) = error {
            state.status_banner = Some((true, format!("Audio preview failed: {err}")));
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn handle_preview_image_ready(
        &mut self,
        ctx: &egui::Context,
        word: String,
        sentence: String,
        timestamp_label: String,
        path: PathBuf,
        rgba: Option<(usize, usize, Vec<u8>)>,
        error: Option<String>,
        state: &mut AppState,
    ) {
        self.loading_image_row = None;
        if let Some(err) = error {
            state.status_banner = Some((true, format!("Screenshot preview failed: {err}")));
            return;
        }
        if let Some((w, h, pixels)) = rgba {
            let color_image = egui::ColorImage::from_rgba_unmultiplied([w, h], &pixels);
            let texture = ctx.load_texture(
                format!("preview_img_{timestamp_label}"),
                color_image,
                egui::TextureOptions::LINEAR,
            );
            self.image_modal = Some(ImagePreviewModal {
                word,
                sentence,
                timestamp_label,
                path,
                texture,
                size: [w as f32, h as f32],
            });
        }
    }

    fn start_preview(&mut self, ctx: &egui::Context, state: &mut AppState) {
        self.preview_rows.clear();
        self.job_analyses.clear();
        self.sync_notes.clear();
        self.warnings.clear();
        self.errors.clear();
        self.export_totals = None;
        for job in &mut self.jobs {
            job.status = JobStatus::Pending;
        }
        let jobs: Vec<_> = self
            .jobs
            .iter()
            .map(|j| {
                (
                    j.video_path.clone(),
                    j.subtitle_path.clone(),
                    j.offset_ms,
                    j.audio_stream_override,
                )
            })
            .collect();
        let deck_override = if self.deck_override.trim().is_empty() {
            None
        } else {
            Some(self.deck_override.trim().to_string())
        };
        state.spawn_preview_jobs(ctx, jobs, deck_override, self.sync_mode_override);
    }

    fn start_export(&mut self, ctx: &egui::Context, state: &mut AppState, clear_errors: bool) {
        self.warnings.clear();
        if clear_errors {
            self.errors.clear();
        }
        self.export_totals = Some((0, 0));
        self.media_progress = None;
        self.audio_progress = None;

        let mut export_jobs = Vec::new();
        for (idx, job) in self.jobs.iter().enumerate() {
            let cards: Vec<CardData> = self
                .preview_rows
                .iter()
                .filter(|r| r.job_index == idx && r.selected)
                .map(|r| r.card.clone())
                .collect();
            if cards.is_empty() {
                continue;
            }
            let (source_name, source_stem) = match self.job_analyses.get(idx).and_then(|a| a.as_ref()) {
                Some(a) => (a.source_name.clone(), a.source_stem.clone()),
                None => {
                    let p = job
                        .video_path
                        .as_ref()
                        .or(job.subtitle_path.as_ref());
                    let name = p
                        .and_then(|p| p.file_name())
                        .and_then(|n| n.to_str())
                        .unwrap_or("episode")
                        .to_string();
                    let stem = p
                        .and_then(|p| p.file_stem())
                        .and_then(|n| n.to_str())
                        .unwrap_or("episode")
                        .to_string();
                    (name, stem)
                }
            };
            export_jobs.push((
                job.video_path.clone(),
                source_name,
                source_stem,
                cards,
                job.audio_stream_override,
            ));
        }

        if export_jobs.is_empty() {
            state.status_banner = Some((true, "No selected candidates to export.".into()));
            return;
        }

        let deck_override = if self.deck_override.trim().is_empty() {
            None
        } else {
            Some(self.deck_override.trim().to_string())
        };
        state.spawn_export_jobs(ctx, export_jobs, deck_override);
    }

    pub fn show(&mut self, ui: &mut egui::Ui, state: &mut AppState) {
        let viewport_w = ui.available_width();
        let viewport_h = ui.available_height();
        let busy = state.busy_label.is_some();
        let busy_hint = "Wait for the current operation to finish.";

        // Handle dropped files anywhere on the window while in Mine tab.
        let dropped: Vec<PathBuf> = ui.ctx().input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        if !busy && !dropped.is_empty() {
            self.add_paths(ui.ctx(), dropped, state);
        }
        let hovering_files = ui.ctx().input(|i| !i.raw.hovered_files.is_empty());

        egui::ScrollArea::vertical()
            .id_salt("mine_main_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let content_top = ui.cursor().top();
                ui.heading("Mine Vocabulary");
                ui.label("Drop video files, subtitle files, or a season folder below to mine i+1 sentences into Anki.");
                ui.add_space(6.0);

        let drop_stroke = if hovering_files {
            egui::Stroke::new(2.0, egui::Color32::from_rgb(80, 170, 240))
        } else {
            egui::Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_stroke.color)
        };

        egui::Frame::group(ui.style())
            .stroke(drop_stroke)
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(!busy, egui::Button::new("Select File(s)..."))
                        .on_disabled_hover_text(busy_hint)
                        .clicked()
                        && let Some(paths) = rfd::FileDialog::new()
                            .add_filter(
                                "Media & Subtitles",
                                &["mkv", "mp4", "webm", "ass", "ssa", "srt", "vtt"],
                            )
                            .pick_files()
                    {
                        self.add_paths(ui.ctx(), paths, state);
                    }
                    if ui
                        .add_enabled(!busy, egui::Button::new("Select Folder..."))
                        .on_disabled_hover_text(busy_hint)
                        .clicked()
                        && let Some(folder) = rfd::FileDialog::new().pick_folder()
                    {
                        self.add_paths(ui.ctx(), vec![folder], state);
                    }
                    if ui
                        .add_enabled(!busy && !self.jobs.is_empty(), egui::Button::new("Clear Queue"))
                        .on_disabled_hover_text(busy_hint)
                        .clicked()
                    {
                        self.jobs.clear();
                        self.preview_rows.clear();
                        self.job_analyses.clear();
                        self.sync_notes.clear();
                        self.warnings.clear();
                        self.errors.clear();
                        self.export_totals = None;
                    }
                });

                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label("Target Deck Override (optional):");
                    if state.decks.is_empty() {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.deck_override)
                                .hint_text(&state.config.anki.target_deck),
                        );
                    } else {
                        let selected = if self.deck_override.is_empty() {
                            format!("Default ({})", state.config.anki.target_deck)
                        } else {
                            self.deck_override.clone()
                        };
                        egui::ComboBox::from_id_salt("mine_deck_override")
                            .selected_text(selected)
                            .width(240.0)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut self.deck_override,
                                    String::new(),
                                    format!("Default ({})", state.config.anki.target_deck),
                                );
                                for deck in &state.decks {
                                    ui.selectable_value(
                                        &mut self.deck_override,
                                        deck.clone(),
                                        deck,
                                    );
                                }
                            });
                    }

                    ui.add_space(8.0);
                    ui.label("Auto-Sync:")
                        .on_hover_text("Automatically re-time external subtitles to match the video. 'Auto' uses embedded subtitles if present, otherwise speech audio.");
                    let sync_label = match self.sync_mode_override {
                        None => format!("Default ({})", state.config.subtitles.sync_mode.display_name()),
                        Some(m) => m.display_name().to_string(),
                    };
                    egui::ComboBox::from_id_salt("mine_sync_override")
                        .selected_text(sync_label)
                        .width(210.0)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut self.sync_mode_override,
                                None,
                                format!("Default ({})", state.config.subtitles.sync_mode.display_name()),
                            );
                            for mode in [
                                SubtitleSyncMode::Off,
                                SubtitleSyncMode::Auto,
                                SubtitleSyncMode::ReferenceSub,
                                SubtitleSyncMode::Audio,
                            ] {
                                ui.selectable_value(
                                    &mut self.sync_mode_override,
                                    Some(mode),
                                    mode.display_name(),
                                );
                            }
                        });
                });
            });

        if self.jobs.is_empty() {
            ui.add_space(6.0);
            egui::Frame::group(ui.style())
                .inner_margin(egui::Margin::symmetric(12, 18))
                .show(ui, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.strong("Drop video files, subtitles, or a season folder here");
                        ui.weak("Or use Select File(s)... / Select Folder... above to queue episodes.");
                    });
                });
        } else {
            ui.add_space(6.0);
            ui.strong(format!("Queued Episodes ({})", self.jobs.len()));
            egui::ScrollArea::both()
                .id_salt("mine_jobs_scroll")
                .max_height(150.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                    let mut remove_idx = None;
                    let mut apply_audio_to_all: Option<usize> = None;
                    let total_jobs = self.jobs.len();
                    egui::Grid::new("mine_jobs_grid")
                        .num_columns(7)
                        .spacing([8.0, 4.0])
                        .striped(true)
                        .show(ui, |ui| {
                            for (idx, job) in self.jobs.iter_mut().enumerate() {
                                let v_label = job
                                    .video_path
                                    .as_ref()
                                    .and_then(|p| p.file_name())
                                    .and_then(|n| n.to_str())
                                    .unwrap_or("[Subtitle only]");
                                let s_label = job
                                    .subtitle_path
                                    .as_ref()
                                    .and_then(|p| p.file_name())
                                    .and_then(|n| n.to_str())
                                    .unwrap_or("[Embedded JP Track]");
                                ui.label(format!("{}.", idx + 1));
                                ui.label(v_label);
                                ui.label(format!("↔ {s_label}"));
                                match &job.status {
                                    JobStatus::Pending => {
                                        ui.weak("Queued");
                                    }
                                    JobStatus::Analyzed(n) => {
                                        ui.colored_label(
                                            egui::Color32::from_rgb(80, 180, 110),
                                            format!("✓ {n}"),
                                        );
                                    }
                                    JobStatus::Failed(err) => {
                                        ui.colored_label(
                                            egui::Color32::from_rgb(220, 80, 80),
                                            "✗ Failed",
                                        )
                                        .on_hover_text(err);
                                    }
                                }
                                ui.horizontal(|ui| {
                                    let offset_tip = "Manual timing shift for this episode only. Positive (+) delays subtitles; negative (-) makes them earlier. Applied after auto-sync.";
                                    ui.label("Offset (ms):").on_hover_text(offset_tip);
                                    ui.add_enabled(
                                        !busy,
                                        egui::DragValue::new(&mut job.offset_ms)
                                            .range(-120_000..=120_000)
                                            .speed(50),
                                    )
                                    .on_hover_text(offset_tip)
                                    .on_disabled_hover_text(busy_hint);
                                });
                                ui.horizontal(|ui| {
                                    if job.video_path.is_none() {
                                        ui.weak("-");
                                    } else {
                                        let auto_jp = select_best_japanese_audio_track(&job.audio_tracks);
                                        let selected_rich = match job.audio_stream_override {
                                            Some(idx) => {
                                                let label = job
                                                    .audio_tracks
                                                    .iter()
                                                    .find(|t| t.stream_index == idx)
                                                    .map(AudioTrackInfo::display_label)
                                                    .unwrap_or_else(|| format!("Track #{idx}"));
                                                egui::RichText::new(label)
                                            }
                                            None if job.audio_tracks_probed => match auto_jp {
                                                Some(jp_idx) => {
                                                    egui::RichText::new(format!("Auto (JP → #{jp_idx})"))
                                                }
                                                None if job.audio_tracks.len() > 1 => {
                                                    egui::RichText::new("Auto (No JP found)")
                                                        .color(egui::Color32::from_rgb(220, 160, 60))
                                                }
                                                None => egui::RichText::new("Auto (Default)"),
                                            },
                                            None => egui::RichText::new("Auto (JP)"),
                                        };
                                        ui.add_enabled_ui(!busy, |ui| {
                                            egui::ComboBox::from_id_salt(format!("job_audio_track_{idx}"))
                                                .selected_text(selected_rich)
                                                .width(180.0)
                                                .show_ui(ui, |ui| {
                                                    ui.selectable_value(
                                                        &mut job.audio_stream_override,
                                                        None,
                                                        "Auto (Japanese)",
                                                    );
                                                    for track in &job.audio_tracks {
                                                        let suffix = if auto_jp == Some(track.stream_index) {
                                                            " ★ JP"
                                                        } else {
                                                            ""
                                                        };
                                                        let label = format!("{}{suffix}", track.display_label());
                                                        ui.selectable_value(
                                                            &mut job.audio_stream_override,
                                                            Some(track.stream_index),
                                                            label,
                                                        );
                                                    }
                                                });
                                            if total_jobs > 1
                                                && let Some(track_idx) = job.audio_stream_override
                                                && ui
                                                    .small_button("All")
                                                    .on_hover_text(format!(
                                                        "Apply track #{track_idx} to all queued episodes"
                                                    ))
                                                    .clicked()
                                            {
                                                apply_audio_to_all = Some(track_idx);
                                            }
                                        });
                                    }
                                });
                                ui.horizontal(|ui| {
                                    if ui
                                        .add_enabled(!busy, egui::Button::new("Set Sub...").small())
                                        .on_disabled_hover_text(busy_hint)
                                        .clicked()
                                        && let Some(sub) = rfd::FileDialog::new()
                                            .add_filter("Subtitles", &["ass", "ssa", "srt", "vtt"])
                                            .pick_file()
                                    {
                                        job.subtitle_path = Some(sub);
                                    }
                                    if ui
                                        .add_enabled(!busy, egui::Button::new("×").small())
                                        .on_disabled_hover_text(busy_hint)
                                        .clicked()
                                    {
                                        remove_idx = Some(idx);
                                    }
                                });
                                ui.end_row();
                            }
                        });
                    if let Some(track_idx) = apply_audio_to_all {
                        for j in &mut self.jobs {
                            if j.video_path.is_some() {
                                j.audio_stream_override = Some(track_idx);
                            }
                        }
                    }
                    if let Some(idx) = remove_idx {
                        self.jobs.remove(idx);
                        self.preview_rows.clear();
                        self.job_analyses.clear();
                    }
                });
        }

        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    !busy && !self.jobs.is_empty(),
                    egui::Button::new("Preview Candidates (Dry-Run)"),
                )
                .clicked()
            {
                self.pending_export_after_preview = false;
                self.start_preview(ui.ctx(), state);
            }

            let mine_btn = if !busy && !self.jobs.is_empty() {
                egui::Button::new(egui::RichText::new("Mine to Anki").color(egui::Color32::WHITE))
                    .fill(egui::Color32::from_rgb(40, 115, 195))
            } else {
                egui::Button::new("Mine to Anki")
            };
            if ui
                .add_enabled(!busy && !self.jobs.is_empty(), mine_btn)
                .clicked()
            {
                if self.preview_rows.is_empty() {
                    self.pending_export_after_preview = true;
                    self.start_preview(ui.ctx(), state);
                } else {
                    self.start_export(ui.ctx(), state, true);
                }
            }
        });

        if !self.errors.is_empty() {
            ui.add_space(6.0);
            let mut clear_errors = false;
            egui::Frame::group(ui.style())
                .stroke(egui::Stroke::new(1.2, egui::Color32::from_rgb(200, 70, 70)))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.colored_label(
                            egui::Color32::from_rgb(230, 95, 95),
                            egui::RichText::new(format!("Errors ({})", self.errors.len())).strong(),
                        );
                        if ui.small_button("Clear").clicked() {
                            clear_errors = true;
                        }
                    });
                    egui::ScrollArea::vertical()
                        .id_salt("mine_errors_scroll")
                        .max_height(110.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            for err in &self.errors {
                                ui.colored_label(
                                    egui::Color32::from_rgb(230, 95, 95),
                                    format!("• {err}"),
                                );
                            }
                        });
                });
            if clear_errors {
                self.errors.clear();
            }
        }

        if !self.sync_notes.is_empty() {
            ui.add_space(4.0);
            egui::ScrollArea::vertical()
                .id_salt("mine_sync_notes_scroll")
                .max_height(85.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for note in &self.sync_notes {
                        ui.colored_label(egui::Color32::from_rgb(90, 190, 140), note);
                    }
                });
        }

        if !self.warnings.is_empty() {
            ui.add_space(4.0);
            egui::ScrollArea::vertical()
                .id_salt("mine_warnings_scroll")
                .max_height(85.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for w in &self.warnings {
                        ui.colored_label(
                            egui::Color32::from_rgb(220, 160, 60),
                            format!("Warning: {w}"),
                        );
                    }
                });
        }

        if !self.preview_rows.is_empty() {
            ui.separator();
            let q_lower = self.search_query.trim().to_ascii_lowercase();
            let mut visible_indices: Vec<usize> = self
                .preview_rows
                .iter()
                .enumerate()
                .filter(|(_, r)| {
                    if let Some(ep) = self.filter_episode
                        && r.job_index != ep
                    {
                        return false;
                    }
                    if q_lower.is_empty() {
                        return true;
                    }
                    r.card.expression.to_ascii_lowercase().contains(&q_lower)
                        || r.card.reading.to_ascii_lowercase().contains(&q_lower)
                        || r.card.sentence.to_ascii_lowercase().contains(&q_lower)
                        || r.episode_name.to_ascii_lowercase().contains(&q_lower)
                })
                .map(|(i, _)| i)
                .collect();

            match self.sort_mode {
                CandidateSortMode::Appearance => {}
                CandidateSortMode::FreqAsc => {
                    visible_indices.sort_by_key(|&i| {
                        self.preview_rows[i].card.frequency_value.unwrap_or(u32::MAX)
                    });
                }
                CandidateSortMode::FreqDesc => {
                    visible_indices.sort_by(|&a, &b| {
                        let fa = self.preview_rows[a].card.frequency_value.unwrap_or(0);
                        let fb = self.preview_rows[b].card.frequency_value.unwrap_or(0);
                        fb.cmp(&fa)
                    });
                }
                CandidateSortMode::WordAsc => {
                    visible_indices.sort_by(|&a, &b| {
                        self.preview_rows[a]
                            .card
                            .expression
                            .cmp(&self.preview_rows[b].card.expression)
                    });
                }
            }

            ui.horizontal_wrapped(|ui| {
                let selected_count = self.preview_rows.iter().filter(|r| r.selected).count();
                ui.strong(format!(
                    "Candidate Preview ({selected_count}/{} selected)",
                    self.preview_rows.len()
                ));
                if visible_indices.len() != self.preview_rows.len() {
                    ui.weak(format!("(showing {})", visible_indices.len()));
                }
                if ui.small_button("Select Visible").clicked() {
                    for &i in &visible_indices {
                        self.preview_rows[i].selected = true;
                    }
                }
                if ui.small_button("Deselect Visible").clicked() {
                    for &i in &visible_indices {
                        self.preview_rows[i].selected = false;
                    }
                }
            });

            ui.horizontal_wrapped(|ui| {
                ui.label("Search:");
                ui.add(
                    egui::TextEdit::singleline(&mut self.search_query)
                        .desired_width(170.0)
                        .hint_text("word, reading, sentence..."),
                );
                if !self.search_query.is_empty() && ui.small_button("×").clicked() {
                    self.search_query.clear();
                }

                if self.jobs.len() > 1 {
                    ui.label("Episode:");
                    let ep_label = match self.filter_episode {
                        None => "All Episodes".to_string(),
                        Some(idx) => format!("{}. {}", idx + 1, self.job_display_name(idx)),
                    };
                    egui::ComboBox::from_id_salt("mine_filter_episode")
                        .selected_text(ep_label)
                        .width(180.0)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.filter_episode, None, "All Episodes");
                            for idx in 0..self.jobs.len() {
                                let label = format!("{}. {}", idx + 1, self.job_display_name(idx));
                                ui.selectable_value(&mut self.filter_episode, Some(idx), label);
                            }
                        });
                }

                ui.label("Sort:");
                egui::ComboBox::from_id_salt("mine_sort_mode")
                    .selected_text(self.sort_mode.label())
                    .width(120.0)
                    .show_ui(ui, |ui| {
                        for mode in [
                            CandidateSortMode::Appearance,
                            CandidateSortMode::FreqAsc,
                            CandidateSortMode::FreqDesc,
                            CandidateSortMode::WordAsc,
                        ] {
                            ui.selectable_value(&mut self.sort_mode, mode, mode.label());
                        }
                    });
            });

            let ctx = ui.ctx().clone();
            let table_h = (viewport_h - (ui.cursor().top() - content_top) - 16.0).max(240.0);
            let table_w = (viewport_w - 16.0).max(914.0);
            let mut ignore_action: Option<(String, String)> = None;
            egui::ScrollArea::horizontal()
                .id_salt("mine_preview_hscroll")
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.set_min_width(table_w);
                    ui.set_max_width(table_w);
                    TableBuilder::new(ui)
                        .id_salt("mine_preview_table")
                        .striped(true)
                        .resizable(true)
                        .vscroll(true)
                        .min_scrolled_height(table_h)
                        .max_scroll_height(table_h)
                        .auto_shrink([false, true])
                .column(Column::exact(28.0))
                .column(Column::exact(84.0))
                .column(Column::initial(120.0).at_least(70.0))
                .column(Column::initial(110.0).at_least(60.0))
                .column(Column::initial(90.0).at_least(60.0))
                .column(Column::initial(60.0).at_least(40.0))
                .column(Column::remainder().at_least(180.0))
                .column(Column::initial(94.0).at_least(84.0))
                .column(Column::initial(94.0).at_least(84.0))
                .column(Column::exact(54.0))
                .header(22.0, |mut header| {
                    header.col(|ui| {
                        ui.strong("");
                    });
                    header.col(|ui| {
                        ui.strong("Media");
                    });
                    header.col(|ui| {
                        ui.strong("Episode");
                    });
                    header.col(|ui| {
                        ui.strong("Word");
                    });
                    header.col(|ui| {
                        ui.strong("Reading");
                    });
                    header.col(|ui| {
                        ui.strong("Freq");
                    });
                    header.col(|ui| {
                        ui.strong("Sentence");
                    });
                    header.col(|ui| {
                        ui.strong("Start");
                    });
                    header.col(|ui| {
                        ui.strong("End");
                    });
                    header.col(|ui| {
                        ui.strong("Action");
                    });
                })
                .body(|body| {
                    let jobs = &self.jobs;
                    let playing_preview = &mut self.playing_preview;
                    let loading_image_row = &mut self.loading_image_row;
                    let mut audio_action: Option<(usize, Option<(PathBuf, u64, u64, Option<usize>)>)> = None;
                    let mut image_action: Option<(usize, String, String, PathBuf, u64, u64)> = None;

                    let padding_ms = state.config.media.audio_padding_ms;

                    body.rows(22.0, visible_indices.len(), |mut row| {
                        let row_idx = visible_indices[row.index()];
                        let r = &mut self.preview_rows[row_idx];
                        let video_path = jobs.get(r.job_index).and_then(|j| j.video_path.clone());
                        let audio_override = jobs
                            .get(r.job_index)
                            .and_then(|j| j.audio_stream_override);
                        let has_video = video_path.is_some();
                        let (card_start_ms, card_end_ms) =
                            card_audio_bounds_ms(r.card.start_ms, r.card.end_ms, padding_ms);

                        row.col(|ui| {
                            ui.checkbox(&mut r.selected, "");
                        });
                        row.col(|ui| {
                            let is_playing =
                                playing_preview.is_some_and(|(idx, _)| idx == row_idx);
                            let is_loading_img = *loading_image_row == Some(row_idx);
                            ui.horizontal(|ui| {
                                let play_label = if is_playing { "■" } else { "▶" };
                                let play_tip = if !has_video {
                                    "No video file paired with this episode.".to_string()
                                } else if is_playing {
                                    "Stop sentence audio".to_string()
                                } else {
                                    format!(
                                        "Play card audio ({} - {})",
                                        format_ms_full(card_start_ms),
                                        format_ms_full(card_end_ms)
                                    )
                                };
                                if ui
                                    .add_enabled(!busy && has_video, egui::Button::new(play_label).small())
                                    .on_hover_text(&play_tip)
                                    .on_disabled_hover_text(&play_tip)
                                    .clicked()
                                {
                                    if is_playing {
                                        audio_action = Some((row_idx, None));
                                    } else if let Some(vp) = video_path.clone() {
                                        audio_action = Some((
                                            row_idx,
                                            Some((vp, r.card.start_ms, r.card.end_ms, audio_override)),
                                        ));
                                    }
                                }

                                let img_label = if is_loading_img { "..." } else { "Img" };
                                let img_tip = if !has_video {
                                    "No video file paired with this episode.".to_string()
                                } else {
                                    format!(
                                        "View screenshot at {}",
                                        format_ms_full(
                                            r.card.start_ms.saturating_add(r.card.end_ms) / 2
                                        )
                                    )
                                };
                                if ui
                                    .add_enabled(
                                        !busy && has_video && loading_image_row.is_none(),
                                        egui::Button::new(img_label).small(),
                                    )
                                    .on_hover_text(&img_tip)
                                    .on_disabled_hover_text(&img_tip)
                                    .clicked()
                                    && let Some(vp) = video_path
                                {
                                    image_action = Some((
                                        row_idx,
                                        r.card.expression.clone(),
                                        r.card.sentence.clone(),
                                        vp,
                                        r.card.start_ms,
                                        r.card.end_ms,
                                    ));
                                }
                            });
                        });
                        row.col(|ui| {
                            ui.add(egui::Label::new(&r.episode_name).truncate())
                                .on_hover_text(&r.episode_name);
                        });
                        row.col(|ui| {
                            let tip = format_card_tooltip(&r.card);
                            ui.add(egui::Label::new(&r.card.expression).truncate())
                                .on_hover_text(tip);
                        });
                        row.col(|ui| {
                            ui.add(egui::Label::new(&r.card.reading).truncate())
                                .on_hover_text(&r.card.reading);
                        });
                        row.col(|ui| {
                            let f = if r.card.frequency_rank.is_empty() {
                                "-"
                            } else {
                                &r.card.frequency_rank
                            };
                            ui.label(f);
                        });
                        row.col(|ui| {
                            ui.add(egui::Label::new(&r.card.sentence).truncate())
                                .on_hover_text(&r.card.sentence);
                        });
                        let raw_tip = format!(
                            "Subtitle: {} - {} (±{} ms padding)",
                            format_ms_full(r.card.start_ms),
                            format_ms_full(r.card.end_ms),
                            padding_ms
                        );
                        row.col(|ui| {
                            ui.label(format_ms_full(card_start_ms))
                                .on_hover_text(&raw_tip);
                        });
                        row.col(|ui| {
                            ui.label(format_ms_full(card_end_ms))
                                .on_hover_text(&raw_tip);
                        });
                        row.col(|ui| {
                            if ui
                                .add_enabled(!busy, egui::Button::new("Ignore").small())
                                .on_hover_text("Add word to ignored.txt and remove from preview")
                                .clicked()
                            {
                                ignore_action =
                                    Some((r.card.expression.clone(), r.card.lemma.clone()));
                            }
                        });
                    });

                    if let Some((row_idx, maybe_play)) = audio_action {
                        if let Some((vp, start_ms, end_ms, audio_override)) = maybe_play {
                            let play_id = state.spawn_preview_audio(
                                &ctx,
                                row_idx,
                                vp,
                                start_ms,
                                end_ms,
                                audio_override,
                            );
                            *playing_preview = Some((row_idx, play_id));
                        } else {
                            state.stop_preview_audio();
                            *playing_preview = None;
                        }
                    }
                    if let Some((row_idx, word, sentence, vp, start_ms, end_ms)) = image_action {
                        *loading_image_row = Some(row_idx);
                        state.spawn_preview_image(&ctx, word, sentence, vp, start_ms, end_ms);
                    }
                });
                });
            if let Some((expr, lemma)) = ignore_action {
                let words: Vec<&str> = [expr.as_str(), lemma.as_str()]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect();
                match state.append_ignored_words(&words) {
                    Ok(_) => {
                        self.preview_rows.retain(|r| {
                            r.card.expression != expr && (lemma.is_empty() || r.card.lemma != lemma)
                        });
                        state.status_banner = Some((false, format!("Added '{expr}' to ignored.txt.")));
                    }
                    Err(e) => {
                        state.status_banner = Some((true, format!("Failed to ignore '{expr}': {e:#}")));
                    }
                }
            }
        }
            });

        let mut close_modal = false;
        if let Some(modal) = &self.image_modal {
            let screen = ui.ctx().content_rect();
            let max_w = (screen.width() - 96.0).clamp(240.0, 720.0);
            let max_h = (screen.height() - 180.0).clamp(160.0, 480.0);
            egui::Window::new(format!("Screenshot Preview — {}", modal.word))
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .collapsible(false)
                .resizable(true)
                .show(ui.ctx(), |ui| {
                    ui.label(format!("Timestamp: {}", modal.timestamp_label));
                    ui.label(&modal.sentence);
                    ui.add_space(6.0);
                    let scale = (max_w / modal.size[0].max(1.0))
                        .min(max_h / modal.size[1].max(1.0))
                        .min(1.0);
                    let display_size =
                        egui::vec2(modal.size[0] * scale, modal.size[1] * scale);
                    ui.image((modal.texture.id(), display_size));
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.button("Open in System Viewer").clicked()
                            && let Err(e) = open_file_externally(&modal.path)
                        {
                            state.status_banner =
                                Some((true, format!("Failed to open image: {e:#}")));
                        }
                        if ui.button("Close").clicked() {
                            close_modal = true;
                        }
                    });
                });
        }
        if close_modal {
            self.image_modal = None;
        }
    }
}

fn format_card_tooltip(card: &CardData) -> String {
    use jpautomine_core::dictionary::structured_content::glossary_json_to_plain_items;

    let mut lines = Vec::new();
    let head = if card.reading.is_empty() {
        card.expression.clone()
    } else {
        format!("{} [{}]", card.expression, card.reading)
    };
    lines.push(head);
    if !card.pitch_accent.is_empty() {
        lines.push(format!("Pitch: {}", card.pitch_accent));
    }
    if !card.frequency_rank.is_empty() {
        lines.push(format!("Freq: #{}", card.frequency_rank));
    }
    for g in card.glossaries.iter().take(3) {
        let items = glossary_json_to_plain_items(&g.raw_glossary);
        if !items.is_empty() {
            let preview: Vec<String> = items.into_iter().take(3).collect();
            lines.push(format!("[{}] {}", g.dict_name, preview.join("; ")));
        }
    }
    lines.join("\n")
}

fn card_audio_bounds_ms(start_ms: u64, end_ms: u64, padding_ms: u64) -> (u64, u64) {
    let s = start_ms.saturating_sub(padding_ms);
    let e = end_ms.saturating_add(padding_ms).max(s.saturating_add(100));
    (s, e)
}

fn format_ms_full(ms: u64) -> String {
    let total_secs = ms / 1000;
    let m = (total_secs % 3600) / 60;
    let s = total_secs % 60;
    let h = total_secs / 3600;
    format!("{h:02}:{m:02}:{s:02}.{:03}", ms % 1000)
}
