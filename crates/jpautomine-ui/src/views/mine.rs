use std::path::PathBuf;

use eframe::egui;
use egui_extras::{Column, TableBuilder};
use jpautomine_core::batch::discover_mining_jobs;
use jpautomine_core::card::CardData;
use jpautomine_core::config::SubtitleSyncMode;
use jpautomine_core::events::MiningEvent;
use jpautomine_core::pipeline::{AnalysisResult, ExportResult};

use crate::state::AppState;

#[derive(Debug, Clone)]
pub struct QueuedJob {
    pub video_path: Option<PathBuf>,
    pub subtitle_path: Option<PathBuf>,
    pub offset_ms: i64,
}

#[derive(Debug, Clone)]
pub struct PreviewCandidateRow {
    pub selected: bool,
    pub job_index: usize,
    pub episode_name: String,
    pub card: CardData,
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
    pub export_totals: Option<(usize, usize)>,
    pub pending_export_after_preview: bool,
}

impl MineView {
    pub fn add_paths(&mut self, paths: Vec<PathBuf>, state: &mut AppState) {
        let mut added = 0usize;
        for path in paths {
            match discover_mining_jobs(&path, None) {
                Ok(discovered) => {
                    for (video_path, subtitle_path) in discovered {
                        self.jobs.push(QueuedJob {
                            video_path,
                            subtitle_path,
                            offset_ms: 0,
                        });
                        added += 1;
                    }
                }
                Err(err) => {
                    state.status_banner = Some((true, format!("{err:#}")));
                }
            }
        }
        if added > 0 {
            self.preview_rows.clear();
            self.job_analyses.clear();
            self.export_totals = None;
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
                state.status_banner =
                    Some((true, format!("Episode {} failed: {err}", job_index + 1)));
            }
        }
    }

    pub fn handle_batch_preview_done(&mut self, ctx: &egui::Context, state: &mut AppState) {
        state.busy_label = None;
        if self.pending_export_after_preview {
            self.pending_export_after_preview = false;
            self.start_export(ctx, state);
        } else {
            state.status_banner = Some((
                false,
                format!(
                    "Preview complete: {} candidate(s) found.",
                    self.preview_rows.len()
                ),
            ));
        }
    }

    pub fn handle_export_finished(
        &mut self,
        job_index: usize,
        result: Result<ExportResult, String>,
        state: &mut AppState,
    ) {
        match result {
            Ok(res) => {
                let (created, skipped) = self.export_totals.unwrap_or((0, 0));
                self.export_totals = Some((created + res.notes_created, skipped + res.notes_skipped));
            }
            Err(err) => {
                state.status_banner =
                    Some((true, format!("Export failed for episode {}: {err}", job_index + 1)));
            }
        }
    }

    pub fn handle_batch_export_done(&mut self, state: &mut AppState) {
        state.busy_label = None;
        self.media_progress = None;
        self.audio_progress = None;
        if let Some((created, skipped)) = self.export_totals {
            state.status_banner = Some((
                false,
                format!("Mining complete: {created} note(s) created, {skipped} skipped."),
            ));
        }
    }

    fn start_preview(&mut self, ctx: &egui::Context, state: &mut AppState) {
        self.preview_rows.clear();
        self.job_analyses.clear();
        self.sync_notes.clear();
        self.warnings.clear();
        self.export_totals = None;
        let jobs: Vec<_> = self
            .jobs
            .iter()
            .map(|j| (j.video_path.clone(), j.subtitle_path.clone(), j.offset_ms))
            .collect();
        let deck_override = if self.deck_override.trim().is_empty() {
            None
        } else {
            Some(self.deck_override.trim().to_string())
        };
        state.spawn_preview_jobs(ctx, jobs, deck_override, self.sync_mode_override);
    }

    fn start_export(&mut self, ctx: &egui::Context, state: &mut AppState) {
        self.warnings.clear();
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
            export_jobs.push((job.video_path.clone(), source_name, source_stem, cards));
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
        ui.heading("Mine Vocabulary");
        ui.label("Drop video files, subtitle files, or a season folder below to mine i+1 sentences into Anki.");
        ui.add_space(6.0);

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
            self.add_paths(dropped, state);
        }
        let hovering_files = ui.ctx().input(|i| !i.raw.hovered_files.is_empty());

        let drop_stroke = if hovering_files {
            egui::Stroke::new(2.0, egui::Color32::from_rgb(80, 170, 240))
        } else {
            egui::Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_stroke.color)
        };

        egui::Frame::group(ui.style())
            .stroke(drop_stroke)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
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
                        self.add_paths(paths, state);
                    }
                    if ui
                        .add_enabled(!busy, egui::Button::new("Select Folder..."))
                        .on_disabled_hover_text(busy_hint)
                        .clicked()
                        && let Some(folder) = rfd::FileDialog::new().pick_folder()
                    {
                        self.add_paths(vec![folder], state);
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
                        self.export_totals = None;
                    }
                });

                ui.add_space(4.0);
                ui.horizontal(|ui| {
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
                    ui.label("Auto-Sync:");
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

        if !self.jobs.is_empty() {
            ui.add_space(6.0);
            ui.strong(format!("Queued Episodes ({})", self.jobs.len()));
            egui::ScrollArea::vertical()
                .id_salt("mine_jobs_scroll")
                .max_height(130.0)
                .show(ui, |ui| {
                    let mut remove_idx = None;
                    egui::Grid::new("mine_jobs_grid")
                        .num_columns(5)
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
                                ui.horizontal(|ui| {
                                    ui.label("Offset (ms):");
                                    ui.add_enabled(
                                        !busy,
                                        egui::DragValue::new(&mut job.offset_ms)
                                            .range(-120_000..=120_000)
                                            .speed(50),
                                    )
                                    .on_disabled_hover_text(busy_hint);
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
                    if let Some(idx) = remove_idx {
                        self.jobs.remove(idx);
                        self.preview_rows.clear();
                        self.job_analyses.clear();
                    }
                });
        }

        ui.add_space(6.0);
        ui.horizontal(|ui| {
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

            if ui
                .add_enabled(
                    !busy && !self.jobs.is_empty(),
                    egui::Button::new("Mine to Anki"),
                )
                .clicked()
            {
                if self.preview_rows.is_empty() {
                    self.pending_export_after_preview = true;
                    self.start_preview(ui.ctx(), state);
                } else {
                    self.start_export(ui.ctx(), state);
                }
            }
        });

        if !self.sync_notes.is_empty() {
            ui.add_space(4.0);
            for note in &self.sync_notes {
                ui.colored_label(egui::Color32::from_rgb(90, 190, 140), note);
            }
        }

        if !self.warnings.is_empty() {
            ui.add_space(4.0);
            for w in &self.warnings {
                ui.colored_label(egui::Color32::from_rgb(220, 160, 60), format!("Warning: {w}"));
            }
        }

        if !self.preview_rows.is_empty() {
            ui.separator();
            ui.horizontal(|ui| {
                let selected_count = self.preview_rows.iter().filter(|r| r.selected).count();
                ui.strong(format!(
                    "Candidate Preview ({selected_count}/{} selected)",
                    self.preview_rows.len()
                ));
                if ui.small_button("Select All").clicked() {
                    for r in &mut self.preview_rows {
                        r.selected = true;
                    }
                }
                if ui.small_button("Select None").clicked() {
                    for r in &mut self.preview_rows {
                        r.selected = false;
                    }
                }
            });

            TableBuilder::new(ui)
                .striped(true)
                .resizable(true)
                .column(Column::exact(28.0))
                .column(Column::initial(120.0).at_least(70.0))
                .column(Column::initial(110.0).at_least(60.0))
                .column(Column::initial(90.0).at_least(60.0))
                .column(Column::initial(60.0).at_least(40.0))
                .column(Column::remainder().at_least(180.0))
                .header(22.0, |mut header| {
                    header.col(|ui| {
                        ui.strong("");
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
                })
                .body(|body| {
                    body.rows(22.0, self.preview_rows.len(), |mut row| {
                        let r = &mut self.preview_rows[row.index()];
                        row.col(|ui| {
                            ui.checkbox(&mut r.selected, "");
                        });
                        row.col(|ui| {
                            ui.add(egui::Label::new(&r.episode_name).truncate())
                                .on_hover_text(&r.episode_name);
                        });
                        row.col(|ui| {
                            ui.add(egui::Label::new(&r.card.expression).truncate())
                                .on_hover_text(&r.card.expression);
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
                    });
                });
        }
    }
}
