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
                UiMessage::BatchPreviewDone => {
                    self.mine.handle_batch_preview_done(ctx, &mut self.state);
                }
                UiMessage::ExportFinished {
                    job_index,
                    source_name,
                    result,
                } => {
                    self.mine
                        .handle_export_finished(job_index, source_name, result, &mut self.state);
                }
                UiMessage::BatchExportDone => {
                    self.mine.handle_batch_export_done(&mut self.state);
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

        match self.state.theme {
            ThemePreference::Dark => ui.ctx().set_visuals(egui::Visuals::dark()),
            ThemePreference::Light => ui.ctx().set_visuals(egui::Visuals::light()),
        }

        if self.state.show_onboarding {
            egui::CentralPanel::default().show(ui, |ui| {
                self.onboarding.show(ui, &mut self.state);
            });
            return;
        }

        let compact_nav = ui.available_width() < 700.0;
        if compact_nav {
            egui::Panel::top("compact_nav").show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.strong("jpautomine");
                    ui.separator();
                    for (tab, label) in [
                        (AppTab::Mine, "Mine"),
                        (AppTab::Dictionaries, "Dictionaries"),
                        (AppTab::Config, "Settings"),
                    ] {
                        let selected = self.state.active_tab == tab;
                        if ui.selectable_label(selected, label).clicked() {
                            self.state.active_tab = tab;
                        }
                    }
                    ui.separator();
                    let theme_label = match self.state.theme {
                        ThemePreference::Dark => "Theme: Dark",
                        ThemePreference::Light => "Theme: Light",
                    };
                    if ui.small_button(theme_label).clicked() {
                        self.state.theme = match self.state.theme {
                            ThemePreference::Dark => ThemePreference::Light,
                            ThemePreference::Light => ThemePreference::Dark,
                        };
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
                    let anki_text = match self.state.anki_connected {
                        Some(true) => "Anki: Connected",
                        Some(false) => "Anki: Offline",
                        None => "Anki: ...",
                    };
                    ui.small(anki_text);
                    let sudachi_text = if self.state.sudachi_path.is_some() {
                        "Sudachi: Ready"
                    } else {
                        "Sudachi: Missing"
                    };
                    ui.small(sudachi_text);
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
                                (AppTab::Config, "Settings"),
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
                            let anki_text = match self.state.anki_connected {
                                Some(true) => "AnkiConnect: Connected",
                                Some(false) => "AnkiConnect: Offline",
                                None => "AnkiConnect: Checking...",
                            };
                            ui.label(anki_text);
                            let sudachi_text = if self.state.sudachi_path.is_some() {
                                "Sudachi: Ready"
                            } else {
                                "Sudachi: Missing"
                            };
                            ui.label(sudachi_text);
                            ui.add_space(4.0);
                            let theme_label = match self.state.theme {
                                ThemePreference::Dark => "Theme: Dark",
                                ThemePreference::Light => "Theme: Light",
                            };
                            if ui.button(theme_label).clicked() {
                                self.state.theme = match self.state.theme {
                                    ThemePreference::Dark => ThemePreference::Light,
                                    ThemePreference::Light => ThemePreference::Dark,
                                };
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
            if let Some((is_err, msg)) = &self.state.status_banner {
                let color = if *is_err {
                    egui::Color32::from_rgb(220, 80, 80)
                } else {
                    egui::Color32::from_rgb(80, 180, 110)
                };
                ui.add(egui::Label::new(egui::RichText::new(msg).color(color)).wrap());
                ui.separator();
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
