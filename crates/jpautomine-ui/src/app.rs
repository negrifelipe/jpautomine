use eframe::egui;

use crate::state::{AppState, AppTab, ThemePreference, UiMessage};
use crate::views::config::ConfigView;
use crate::views::dictionaries::DictionariesView;
use crate::views::mine::MineView;
use crate::views::onboarding::OnboardingView;

pub struct JpAutoMineApp {
    pub state: AppState,
    pub onboarding: OnboardingView,
    pub dictionaries: DictionariesView,
    pub mine: MineView,
    pub config: ConfigView,
    initial_refresh_sent: bool,
}

impl JpAutoMineApp {
    pub fn new(state: AppState) -> Self {
        let mut onboarding = OnboardingView::default();
        onboarding.sync_from_config(&state);
        let mut config = ConfigView::default();
        config.sync_from_config(&state);
        Self {
            state,
            onboarding,
            dictionaries: DictionariesView::default(),
            mine: MineView::default(),
            config,
            initial_refresh_sent: false,
        }
    }

    fn process_messages(&mut self, ctx: &egui::Context) {
        while let Ok(msg) = self.state.rx.try_recv() {
            match msg {
                UiMessage::AnkiRefreshed {
                    connected,
                    decks,
                    models,
                    model_fields,
                    error,
                } => {
                    self.state.anki_connected = Some(connected);
                    self.state.anki_error = error;
                    if connected {
                        self.state.decks = decks;
                        self.state.models = models;
                        self.state.model_fields = model_fields;
                        self.state.loaded_fields_for_model = self.state.config.anki.note_type.clone();
                    }
                }
                UiMessage::ModelFieldsLoaded { model_name, fields } => {
                    if self.state.config.anki.note_type == model_name {
                        self.state.model_fields = fields;
                        self.state.loaded_fields_for_model = model_name;
                    }
                }
                UiMessage::SudachiProgress(p) => {
                    self.state.download_progress = Some((p.downloaded_bytes, p.total_bytes));
                }
                UiMessage::SudachiFinished(res) => {
                    self.state.busy_label = None;
                    self.state.download_progress = None;
                    match res {
                        Ok(path) => {
                            self.state.refresh_local_status();
                            self.state.status_banner = Some((
                                false,
                                format!("Sudachi dictionary installed at {}", path.display()),
                            ));
                        }
                        Err(err) => {
                            self.state.status_banner =
                                Some((true, format!("Sudachi download failed: {err}")));
                        }
                    }
                }
                UiMessage::DictDownloadProgress {
                    current_index,
                    total,
                    dict_name,
                    progress,
                } => {
                    self.state.busy_label =
                        Some(format!("[{current_index}/{total}] Downloading {dict_name}..."));
                    self.state.download_progress =
                        Some((progress.downloaded_bytes, progress.total_bytes));
                }
                UiMessage::DictDownloadFinished { imported, errors } => {
                    self.state.busy_label = None;
                    self.state.download_progress = None;
                    self.state.refresh_local_status();
                    if errors.is_empty() {
                        self.state.status_banner = Some((
                            false,
                            format!("Imported {imported} recommended dictionary(ies)."),
                        ));
                    } else {
                        self.state.status_banner = Some((
                            true,
                            format!("Imported {imported}; errors: {}", errors.join("; ")),
                        ));
                    }
                }
                UiMessage::LocalDictImportFinished { imported, errors } => {
                    self.state.busy_label = None;
                    self.state.refresh_local_status();
                    if errors.is_empty() {
                        self.state.status_banner =
                            Some((false, format!("Imported {imported} dictionary(ies).")));
                    } else {
                        self.state.status_banner = Some((
                            true,
                            format!("Imported {imported}; errors: {}", errors.join("; ")),
                        ));
                    }
                }
                UiMessage::MiningEvent(ev) => {
                    self.mine.handle_mining_event(ev, &mut self.state);
                }
                UiMessage::PreviewFinished { job_index, result } => {
                    self.mine.handle_preview_finished(job_index, result, &mut self.state);
                }
                UiMessage::BatchPreviewDone { cancelled } => {
                    self.state.can_cancel = false;
                    self.mine
                        .handle_batch_preview_done(ctx, &mut self.state, cancelled);
                }
                UiMessage::ExportFinished {
                    job_index,
                    source_name,
                    result,
                } => {
                    self.mine
                        .handle_export_finished(job_index, source_name, result, &mut self.state);
                }
                UiMessage::BatchExportDone { cancelled } => {
                    self.state.can_cancel = false;
                    self.mine
                        .handle_batch_export_done(&mut self.state, cancelled);
                }
                UiMessage::BusyLabelUpdate(label) => {
                    if self.state.busy_label.is_some() {
                        self.state.busy_label = Some(label);
                    }
                }
                UiMessage::AudioTestFinished(res) => {
                    self.state.busy_label = None;
                    self.state.audio_test_result = Some(match res {
                        Ok(msg) => (false, msg),
                        Err(err) => (true, err),
                    });
                }
                UiMessage::DictLookupFinished(res) => {
                    self.state.busy_label = None;
                    self.state.dict_lookup_result = Some(match res {
                        Ok(msg) => (false, msg),
                        Err(err) => (true, err),
                    });
                }
                UiMessage::AudioTracksProbed { video_path, tracks } => {
                    self.mine.handle_audio_tracks_probed(video_path, tracks);
                }
                UiMessage::PreviewAudioFinished {
                    row_index,
                    play_id,
                    error,
                } => {
                    self.mine.handle_preview_audio_finished(
                        row_index,
                        play_id,
                        error,
                        &mut self.state,
                    );
                }
                UiMessage::PreviewImageReady {
                    word,
                    sentence,
                    timestamp_label,
                    path,
                    rgba,
                    error,
                } => {
                    self.mine.handle_preview_image_ready(
                        ctx,
                        word,
                        sentence,
                        timestamp_label,
                        path,
                        rgba,
                        error,
                        &mut self.state,
                    );
                }
            }
        }
    }
}

impl eframe::App for JpAutoMineApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if !self.initial_refresh_sent {
            self.initial_refresh_sent = true;
            self.state.spawn_anki_refresh(ui.ctx());
        }
        self.process_messages(ui.ctx());

        match self.state.config.theme {
            ThemePreference::Dark => ui.ctx().set_visuals(egui::Visuals::dark()),
            ThemePreference::Light => ui.ctx().set_visuals(egui::Visuals::light()),
        }

        // Global keyboard shortcuts
        if ui.ctx().input(|i| i.key_pressed(egui::Key::Escape)) {
            self.mine.image_modal = None;
            self.dictionaries.show_recommended_modal = false;
            self.dictionaries.confirm_remove_dir = None;
        }
        if self.state.active_tab == AppTab::Config
            && self.state.busy_label.is_none()
            && (self.state.is_config_dirty() || self.config.ignored_words_dirty)
            && ui
                .ctx()
                .input(|i| i.modifiers.command && i.key_pressed(egui::Key::S))
        {
            self.config.save_all(&mut self.state);
        }
        if self.state.active_tab == AppTab::Mine
            && !ui.ctx().egui_wants_keyboard_input()
            && self.mine.playing_preview.is_some()
            && ui.ctx().input(|i| i.key_pressed(egui::Key::Space))
        {
            self.state.stop_preview_audio();
            self.mine.playing_preview = None;
        }

        if self.state.show_onboarding {
            egui::CentralPanel::default().show(ui, |ui| {
                self.onboarding.show(ui, &mut self.state);
            });
            return;
        }

        let settings_dirty = self.state.is_config_dirty() || self.config.ignored_words_dirty;
        let settings_label = if settings_dirty { "Settings •" } else { "Settings" };

        let compact_nav = ui.available_width() < 700.0;
        if compact_nav {
            egui::Panel::top("compact_nav").show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.strong("jpautomine");
                    ui.separator();
                    for (tab, label) in [
                        (AppTab::Mine, "Mine"),
                        (AppTab::Dictionaries, "Dictionaries"),
                        (AppTab::Config, settings_label),
                    ] {
                        let selected = self.state.active_tab == tab;
                        if ui.selectable_label(selected, label).clicked() {
                            self.state.active_tab = tab;
                        }
                    }
                    ui.separator();
                    let theme_label = match self.state.config.theme {
                        ThemePreference::Dark => "Theme: Dark",
                        ThemePreference::Light => "Theme: Light",
                    };
                    if ui.small_button(theme_label).clicked() {
                        self.state.config.theme = match self.state.config.theme {
                            ThemePreference::Dark => ThemePreference::Light,
                            ThemePreference::Light => ThemePreference::Dark,
                        };
                        self.state.saved_config.theme = self.state.config.theme;
                        let _ = self.state.config.save_default();
                    }
                    if ui
                        .add_enabled(
                            self.state.busy_label.is_none(),
                            egui::Button::new("Setup Wizard").small(),
                        )
                        .on_disabled_hover_text("Wait for the current operation to finish.")
                        .clicked()
                    {
                        self.state.show_onboarding = true;
                    }
                    match self.state.anki_connected {
                        Some(true) => {
                            ui.colored_label(
                                egui::Color32::from_rgb(80, 180, 110),
                                egui::RichText::new("Anki: Connected").small(),
                            );
                        }
                        Some(false) => {
                            if ui
                                .small_button(
                                    egui::RichText::new("Anki: Offline (Retry)")
                                        .color(egui::Color32::from_rgb(220, 80, 80)),
                                )
                                .on_hover_text("Click to reconnect to AnkiConnect")
                                .clicked()
                            {
                                self.state.spawn_anki_refresh(ui.ctx());
                            }
                        }
                        None => {
                            ui.small("Anki: ...");
                        }
                    }
                    let sudachi_text = if self.state.sudachi_path.is_some() {
                        "Sudachi: Ready"
                    } else {
                        "Sudachi: Missing"
                    };
                    ui.small(sudachi_text);
                    if self.state.ffmpeg_ok && self.state.ffprobe_ok {
                        ui.small("FFmpeg: Ready");
                    } else if ui
                        .small_button(
                            egui::RichText::new("FFmpeg: Missing")
                                .color(egui::Color32::from_rgb(220, 160, 60)),
                        )
                        .on_hover_text("Click to re-check FFmpeg on PATH")
                        .clicked()
                    {
                        self.state.refresh_local_status();
                    }
                });
            });
        } else {
            egui::Panel::left("sidebar")
                .resizable(true)
                .default_size(195.0)
                .min_size(150.0)
                .max_size(260.0)
                .show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("sidebar_scroll")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.add_space(8.0);
                            ui.heading("jpautomine");
                            ui.label("Japanese Sentence Mining");
                            ui.separator();

                            for (tab, label) in [
                                (AppTab::Mine, "Mine"),
                                (AppTab::Dictionaries, "Dictionaries"),
                                (AppTab::Config, settings_label),
                            ] {
                                let selected = self.state.active_tab == tab;
                                if ui
                                    .add_sized(
                                        [ui.available_width(), 32.0],
                                        egui::Button::selectable(selected, label),
                                    )
                                    .clicked()
                                {
                                    self.state.active_tab = tab;
                                }
                            }

                            ui.add_space(12.0);
                            ui.separator();
                            match self.state.anki_connected {
                                Some(true) => {
                                    ui.colored_label(
                                        egui::Color32::from_rgb(80, 180, 110),
                                        "AnkiConnect: Connected",
                                    );
                                }
                                Some(false) => {
                                    if ui
                                        .button(
                                            egui::RichText::new("AnkiConnect: Offline (Retry)")
                                                .color(egui::Color32::from_rgb(220, 80, 80)),
                                        )
                                        .on_hover_text("Click to reconnect to AnkiConnect")
                                        .clicked()
                                    {
                                        self.state.spawn_anki_refresh(ui.ctx());
                                    }
                                }
                                None => {
                                    ui.label("AnkiConnect: Checking...");
                                }
                            }
                            let sudachi_text = if self.state.sudachi_path.is_some() {
                                "Sudachi: Ready"
                            } else {
                                "Sudachi: Missing"
                            };
                            ui.label(sudachi_text);
                            if self.state.ffmpeg_ok && self.state.ffprobe_ok {
                                ui.label("FFmpeg: Ready");
                            } else if ui
                                .button(
                                    egui::RichText::new("FFmpeg: Missing (Re-check)")
                                        .color(egui::Color32::from_rgb(220, 160, 60)),
                                )
                                .on_hover_text("Click to re-check FFmpeg on PATH")
                                .clicked()
                            {
                                self.state.refresh_local_status();
                            }
                            ui.add_space(4.0);
                            let theme_label = match self.state.config.theme {
                                ThemePreference::Dark => "Theme: Dark",
                                ThemePreference::Light => "Theme: Light",
                            };
                            if ui.button(theme_label).clicked() {
                                self.state.config.theme = match self.state.config.theme {
                                    ThemePreference::Dark => ThemePreference::Light,
                                    ThemePreference::Light => ThemePreference::Dark,
                                };
                                self.state.saved_config.theme = self.state.config.theme;
                                let _ = self.state.config.save_default();
                            }
                            if ui
                                .add_enabled(
                                    self.state.busy_label.is_none(),
                                    egui::Button::new("Run Setup Wizard"),
                                )
                                .on_disabled_hover_text("Wait for the current operation to finish.")
                                .clicked()
                            {
                                self.state.show_onboarding = true;
                            }
                        });
                });
        }

        egui::CentralPanel::default().show(ui, |ui| {
            if let Some(label) = self.state.busy_label.clone() {
                egui::Frame::group(ui.style())
                    .stroke(egui::Stroke::new(1.5, egui::Color32::from_rgb(220, 165, 50)))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.strong(&label);
                            if self.state.can_cancel {
                                let cancelling = self
                                    .state
                                    .cancel_flag
                                    .load(std::sync::atomic::Ordering::SeqCst);
                                if ui
                                    .add_enabled(
                                        !cancelling,
                                        egui::Button::new(if cancelling {
                                            "Cancelling..."
                                        } else {
                                            "Cancel"
                                        })
                                        .small(),
                                    )
                                    .clicked()
                                {
                                    self.state.request_cancel();
                                }
                            }
                        });
                        if let Some((dl, Some(total))) = self.state.download_progress
                            && total > 0
                        {
                            ui.add(
                                egui::ProgressBar::new((dl as f32 / total as f32).clamp(0.0, 1.0))
                                    .show_percentage(),
                            );
                        } else if let Some((cur, total, word)) = &self.mine.audio_progress
                            && *total > 0
                        {
                            let frac = (*cur as f32 / *total as f32).clamp(0.0, 1.0);
                            ui.add(
                                egui::ProgressBar::new(frac)
                                    .text(format!("{cur}/{total} Fetching expression audio: {word}")),
                            );
                        } else if let Some((cur, total, word)) = &self.mine.media_progress
                            && *total > 0
                        {
                            let frac = (*cur as f32 / *total as f32).clamp(0.0, 1.0);
                            ui.add(
                                egui::ProgressBar::new(frac)
                                    .text(format!("{cur}/{total} Extracting media: {word}")),
                            );
                        }
                        ui.colored_label(
                            egui::Color32::from_rgb(220, 175, 80),
                            "Operation in progress — please wait for it to finish before making changes.",
                        );
                    });
                ui.add_space(6.0);
            }
            let mut dismiss_banner = false;
            if let Some((is_err, msg)) = &self.state.status_banner {
                let color = if *is_err {
                    egui::Color32::from_rgb(220, 80, 80)
                } else {
                    egui::Color32::from_rgb(80, 180, 110)
                };
                ui.horizontal(|ui| {
                    ui.add(egui::Label::new(egui::RichText::new(msg).color(color)).wrap());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("×").on_hover_text("Dismiss").clicked() {
                            dismiss_banner = true;
                        }
                    });
                });
                ui.separator();
            }
            if dismiss_banner {
                self.state.status_banner = None;
            }
            match self.state.active_tab {
                AppTab::Mine => self.mine.show(ui, &mut self.state),
                AppTab::Dictionaries => self.dictionaries.show(ui, &mut self.state),
                AppTab::Config => {
                    let ctx = ui.ctx().clone();
                    self.config.ui(ui, &ctx, &mut self.state);
                    if self.config.rerun_wizard_requested {
                        self.config.rerun_wizard_requested = false;
                        self.onboarding.sync_from_config(&self.state);
                        self.state.show_onboarding = true;
                    }
                }
            }
        });
    }
}
