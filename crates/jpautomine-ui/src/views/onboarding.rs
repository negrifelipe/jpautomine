use eframe::egui;
use jpautomine_core::config::{AudioSourceConfig, AudioSourceKind};
use jpautomine_core::dictionary::download::RecommendedDict;
use jpautomine_core::tokenizer::download::SudachiDictVariant;

use crate::components::field_mapping::{FieldMappingEditorState, show_field_mapping_editor};
use crate::state::{AppState, AppTab};

pub struct OnboardingView {
    pub step: usize,
    pub sudachi_variant: SudachiDictVariant,
    pub selected_recommended: [bool; 5],
    pub selected_audio_sources: [bool; 4],
    pub known_fields_text: String,
    pub mapping_editor: FieldMappingEditorState,
}

impl Default for OnboardingView {
    fn default() -> Self {
        Self {
            step: 0,
            sudachi_variant: SudachiDictVariant::Core,
            selected_recommended: [true, true, true, true, true],
            selected_audio_sources: [true, true, true, true],
            known_fields_text: "Expression, Word, Vocab, Front".to_string(),
            mapping_editor: FieldMappingEditorState::default(),
        }
    }
}

impl OnboardingView {
    pub fn sync_from_config(&mut self, state: &AppState) {
        self.known_fields_text = state.config.anki.known_word_fields.join(", ");
        let kinds = [
            AudioSourceKind::Jpod101,
            AudioSourceKind::Jisho,
            AudioSourceKind::LinguaLibre,
            AudioSourceKind::Wiktionary,
        ];
        for (i, kind) in kinds.iter().enumerate() {
            self.selected_audio_sources[i] = state
                .config
                .audio
                .sources
                .iter()
                .any(|s| s.kind == *kind && s.enabled);
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, state: &mut AppState) {
        let busy = state.busy_label.is_some();
        ui.heading("Welcome to jpautomine — First-Time Setup");
        ui.horizontal_wrapped(|ui| {
            for (idx, label) in [
                "1. Sudachi",
                "2. Dictionaries",
                "3. Anki",
                "4. Field Mapping",
                "5. Review",
            ]
            .iter()
            .enumerate()
            {
                let selected = self.step == idx;
                if ui
                    .add_enabled(!busy, egui::Button::selectable(selected, *label))
                    .clicked()
                {
                    if self.step == 2 {
                        apply_known_fields_text(&self.known_fields_text, state);
                    }
                    self.step = idx;
                }
            }
        });
        ui.add(egui::ProgressBar::new((self.step + 1) as f32 / 5.0));
        ui.separator();

        egui::ScrollArea::vertical()
            .id_salt("onboarding_scroll")
            .max_height((ui.available_height() - 48.0).max(100.0))
            .auto_shrink([false, false])
            .show(ui, |ui| match self.step {
                0 => self.show_step_1_sudachi(ui, state),
                1 => self.show_step_2_dicts(ui, state),
                2 => self.show_step_3_anki(ui, state),
                3 => self.show_step_4_mapping(ui, state),
                _ => self.show_step_5_summary(ui, state),
            });

        ui.separator();
        let busy = state.busy_label.is_some();
        let busy_hint = "Please wait for the download to finish before continuing.";
        ui.horizontal(|ui| {
            if self.step > 0
                && ui
                    .add_enabled(!busy, egui::Button::new("Back"))
                    .on_disabled_hover_text(busy_hint)
                    .clicked()
            {
                self.step -= 1;
            }
            if ui
                .add_enabled(!busy, egui::Button::new("Skip Wizard"))
                .on_disabled_hover_text(busy_hint)
                .clicked()
            {
                state.config.onboarding_completed = true;
                state.save_config();
                state.show_onboarding = false;
                state.active_tab = AppTab::Mine;
            }
            if busy {
                ui.colored_label(
                    egui::Color32::from_rgb(220, 175, 80),
                    "Please wait for the download to finish before leaving this step.",
                );
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.step < 4 {
                    if ui
                        .add_enabled(!busy, egui::Button::new("Next →"))
                        .on_disabled_hover_text(busy_hint)
                        .clicked()
                    {
                        if self.step == 2 {
                            apply_known_fields_text(&self.known_fields_text, state);
                        }
                        self.step += 1;
                    }
                } else {
                    let finish_btn = if !busy {
                        egui::Button::new(
                            egui::RichText::new("Save & Start Mining").color(egui::Color32::WHITE),
                        )
                        .fill(egui::Color32::from_rgb(40, 115, 195))
                    } else {
                        egui::Button::new("Save & Start Mining")
                    };
                    if ui
                        .add_enabled(!busy, finish_btn)
                        .on_disabled_hover_text(busy_hint)
                        .clicked()
                    {
                        apply_known_fields_text(&self.known_fields_text, state);
                        state.config.onboarding_completed = true;
                        state.save_config();
                        state.show_onboarding = false;
                        state.active_tab = AppTab::Mine;
                    }
                }
            });
        });
    }

    fn show_step_1_sudachi(&mut self, ui: &mut egui::Ui, state: &mut AppState) {
        ui.heading("1. Environment & Sudachi Japanese Tokenizer");
        ui.label("jpautomine uses FFmpeg for media extraction and Sudachi for accurate Japanese word segmentation.");
        ui.add_space(8.0);

        if state.ffmpeg_ok && state.ffprobe_ok {
            ui.colored_label(
                egui::Color32::from_rgb(80, 180, 110),
                "FFmpeg & FFprobe: Detected on PATH",
            );
        } else {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(
                    egui::Color32::from_rgb(220, 160, 60),
                    "FFmpeg / FFprobe: Not found on PATH (required for audio/screenshot extraction)",
                );
                ui.hyperlink_to("Download FFmpeg", "https://ffmpeg.org/download.html");
                if ui.small_button("Re-check").clicked() {
                    state.refresh_local_status();
                }
            });
        }

        if let Some(path) = &state.sudachi_path {
            ui.colored_label(
                egui::Color32::from_rgb(80, 180, 110),
                format!("Sudachi dictionary ready: {}", path.display()),
            );
        } else {
            ui.colored_label(
                egui::Color32::from_rgb(220, 160, 60),
                "Sudachi dictionary not found.",
            );
        }

        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.label("Variant:");
            egui::ComboBox::from_id_salt("onb_sudachi_variant")
                .selected_text(match self.sudachi_variant {
                    SudachiDictVariant::Core => "Core (Recommended)",
                    SudachiDictVariant::Small => "Small",
                    SudachiDictVariant::Full => "Full",
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(
                        &mut self.sudachi_variant,
                        SudachiDictVariant::Core,
                        "Core (Recommended)",
                    );
                    ui.selectable_value(
                        &mut self.sudachi_variant,
                        SudachiDictVariant::Small,
                        "Small",
                    );
                    ui.selectable_value(
                        &mut self.sudachi_variant,
                        SudachiDictVariant::Full,
                        "Full",
                    );
                });

            let busy = state.busy_label.is_some();
            if ui
                .add_enabled(!busy, egui::Button::new("Download Sudachi V1 Automatically"))
                .clicked()
            {
                state.spawn_download_sudachi(ui.ctx(), self.sudachi_variant);
            }

            if ui
                .add_enabled(!busy, egui::Button::new("Browse Local .dic..."))
                .clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("Sudachi dictionary", &["dic"])
                    .pick_file()
            {
                state.config.tokenizer.sudachi_dict_path = Some(path);
                state.refresh_local_status();
            }
        });

        show_busy_progress(ui, state);
    }

    fn show_step_2_dicts(&mut self, ui: &mut egui::Ui, state: &mut AppState) {
        ui.heading("2. Yomitan Dictionaries");
        ui.label("Select which recommended dictionaries to download and import, or import your own .zip files.");
        ui.add_space(6.0);

        if !state.dicts.is_empty() {
            ui.label(format!("Currently installed: {} dictionary(ies).", state.dicts.len()));
        }

        for (idx, dict) in RecommendedDict::ALL.iter().enumerate() {
            ui.checkbox(
                &mut self.selected_recommended[idx],
                format!("{} — {}", dict.display_name(), dict.description()),
            );
        }

        ui.add_space(8.0);
        let busy = state.busy_label.is_some();
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(!busy, egui::Button::new("Download & Import Selected"))
                .clicked()
            {
                let chosen: Vec<RecommendedDict> = RecommendedDict::ALL
                    .iter()
                    .enumerate()
                    .filter_map(|(i, &d)| if self.selected_recommended[i] { Some(d) } else { None })
                    .collect();
                state.spawn_download_recommended_dicts(ui.ctx(), chosen, false);
            }
            if ui
                .add_enabled(!busy, egui::Button::new("Import Local .zip..."))
                .clicked()
                && let Some(paths) = rfd::FileDialog::new()
                    .add_filter("Yomitan dictionary", &["zip"])
                    .pick_files()
            {
                state.spawn_import_local_zips(ui.ctx(), paths, false);
            }
        });

        show_busy_progress(ui, state);

        ui.separator();
        ui.strong("Expression Audio Sources (Yomitan Defaults)");
        ui.label("Used when {audio} is mapped in your Anki fields. You can customize or add custom URLs later in Settings -> Audio.");
        let recommended = AudioSourceConfig::recommended();
        for (idx, rec) in recommended.iter().enumerate() {
            if ui
                .checkbox(&mut self.selected_audio_sources[idx], rec.name.as_str())
                .changed()
            {
                let checked = self.selected_audio_sources[idx];
                if let Some(existing) = state
                    .config
                    .audio
                    .sources
                    .iter_mut()
                    .find(|s| s.kind == rec.kind)
                {
                    existing.enabled = checked;
                } else if checked {
                    state.config.audio.sources.push(rec.clone());
                }
            }
        }
    }

    fn show_step_3_anki(&mut self, ui: &mut egui::Ui, state: &mut AppState) {
        ui.heading("3. AnkiConnect, Known Vocabulary & Target Deck");
        ui.label("Make sure Anki Desktop is running with the AnkiConnect add-on (code 2055492159).");
        ui.add_space(6.0);

        ui.horizontal_wrapped(|ui| {
            ui.label("AnkiConnect URL:");
            ui.text_edit_singleline(&mut state.config.anki.url);
            if ui.button("Connect & Refresh Decks").clicked() {
                state.spawn_anki_refresh(ui.ctx());
            }
        });

        match state.anki_connected {
            Some(true) => {
                ui.colored_label(
                    egui::Color32::from_rgb(80, 180, 110),
                    format!(
                        "Connected! Found {} deck(s) and {} note type(s).",
                        state.decks.len(),
                        state.models.len()
                    ),
                );
            }
            Some(false) => {
                ui.colored_label(
                    egui::Color32::from_rgb(220, 80, 80),
                    state
                        .anki_error
                        .as_deref()
                        .unwrap_or("Unable to connect to AnkiConnect."),
                );
            }
            None => {
                ui.label("Checking AnkiConnect...");
            }
        }

        ui.add_space(8.0);
        ui.strong("Known Vocabulary Decks (words here will be skipped as already known):");
        if state.decks.is_empty() {
            ui.label("Connect to AnkiConnect to pick decks from a list.");
        } else {
            egui::Frame::group(ui.style()).show(ui, |ui| {
                egui::ScrollArea::vertical().max_height(140.0).show(ui, |ui| {
                    for deck in &state.decks {
                        let mut checked = state.config.anki.known_decks.contains(deck);
                        if ui.checkbox(&mut checked, deck).changed() {
                            if checked {
                                if !state.config.anki.known_decks.contains(deck) {
                                    state.config.anki.known_decks.push(deck.clone());
                                }
                            } else {
                                state.config.anki.known_decks.retain(|d| d != deck);
                            }
                        }
                    }
                });
            });
        }

        ui.checkbox(
            &mut state.config.anki.ignore_new_cards,
            "Exclude New (unstudied) cards (-is:new) from known vocabulary",
        );

        ui.horizontal_wrapped(|ui| {
            ui.label("Known word fields (comma-separated):");
            ui.text_edit_singleline(&mut self.known_fields_text);
        });

        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.label("Target Mining Deck:");
            if state.decks.is_empty() {
                ui.text_edit_singleline(&mut state.config.anki.target_deck);
            } else {
                egui::ComboBox::from_id_salt("onb_target_deck")
                    .selected_text(&state.config.anki.target_deck)
                    .width(260.0)
                    .show_ui(ui, |ui| {
                        for deck in &state.decks {
                            ui.selectable_value(
                                &mut state.config.anki.target_deck,
                                deck.clone(),
                                deck,
                            );
                        }
                    });
            }
        });

        ui.horizontal_wrapped(|ui| {
            ui.label("Anki Note Type:");
            if state.models.is_empty() {
                ui.text_edit_singleline(&mut state.config.anki.note_type);
            } else {
                let prev = state.config.anki.note_type.clone();
                egui::ComboBox::from_id_salt("onb_note_type")
                    .selected_text(&state.config.anki.note_type)
                    .width(260.0)
                    .show_ui(ui, |ui| {
                        for model in &state.models {
                            ui.selectable_value(
                                &mut state.config.anki.note_type,
                                model.clone(),
                                model,
                            );
                        }
                    });
                if state.config.anki.note_type != prev {
                    state.spawn_load_model_fields(ui.ctx(), state.config.anki.note_type.clone());
                }
            }
        });
    }

    fn show_step_4_mapping(&mut self, ui: &mut egui::Ui, state: &mut AppState) {
        ui.heading("4. Field Mapping (Yomitan-Style)");
        ui.label("Map each Anki Note Type field to a Yomitan token, custom HTML template, or literal value.");
        ui.checkbox(
            &mut state.config.glossary.compact_glossaries,
            "Compact glossaries (join multiple definitions with ' | ')",
        );
        ui.add_space(6.0);

        show_field_mapping_editor(
            ui,
            "onb_mapping",
            &mut state.config.field_mapping,
            &state.model_fields,
            &state.config.glossary,
            &state.dicts,
            &mut self.mapping_editor,
        );
    }

    fn show_step_5_summary(&mut self, ui: &mut egui::Ui, state: &mut AppState) {
        ui.heading("5. Review & Finish");
        ui.label("Your configuration is ready. You can adjust any setting later from the Settings tab.");
        ui.add_space(8.0);

        let mapped_count = state
            .config
            .field_mapping
            .values()
            .filter(|v| !v.trim().is_empty())
            .count();

        egui::Grid::new("onb_summary_grid")
            .num_columns(2)
            .spacing([16.0, 6.0])
            .show(ui, |ui| {
                ui.strong("Sudachi dictionary:");
                ui.label(
                    state
                        .sudachi_path
                        .as_ref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|| "Not configured".into()),
                );
                ui.end_row();

                ui.strong("Installed dictionaries:");
                ui.label(format!("{} dictionary(ies)", state.dicts.len()));
                ui.end_row();

                let enabled_audio = state
                    .config
                    .audio
                    .sources
                    .iter()
                    .filter(|s| s.enabled)
                    .count();
                ui.strong("Expression audio sources:");
                ui.label(format!("{enabled_audio} enabled"));
                ui.end_row();

                ui.strong("Known decks:");
                ui.label(state.config.anki.known_decks.join(", "));
                ui.end_row();

                ui.strong("Target mining deck:");
                ui.label(&state.config.anki.target_deck);
                ui.end_row();

                ui.strong("Note Type:");
                ui.label(&state.config.anki.note_type);
                ui.end_row();

                ui.strong("Mapped fields:");
                ui.label(format!("{mapped_count} field(s)"));
                ui.end_row();
            });

        let mut warnings = Vec::new();
        if state.sudachi_path.is_none() {
            warnings.push("Sudachi dictionary is not configured (required for tokenization).");
        }
        if !(state.ffmpeg_ok && state.ffprobe_ok) {
            warnings.push("FFmpeg / FFprobe not found on PATH (media extraction will fail).");
        }
        if state.anki_connected != Some(true) {
            warnings.push("AnkiConnect is offline (start Anki Desktop before mining).");
        }
        if mapped_count == 0 {
            warnings.push("No Anki fields are mapped in Step 4.");
        }
        if !warnings.is_empty() {
            ui.add_space(10.0);
            egui::Frame::group(ui.style())
                .stroke(egui::Stroke::new(1.2, egui::Color32::from_rgb(220, 160, 60)))
                .show(ui, |ui| {
                    ui.colored_label(
                        egui::Color32::from_rgb(220, 160, 60),
                        egui::RichText::new("Setup Warnings").strong(),
                    );
                    for w in warnings {
                        ui.colored_label(egui::Color32::from_rgb(220, 160, 60), format!("• {w}"));
                    }
                });
        }
    }
}

fn apply_known_fields_text(text: &str, state: &mut AppState) {
    let fields: Vec<String> = text
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if !fields.is_empty() {
        state.config.anki.known_word_fields = fields;
    }
}

fn show_busy_progress(ui: &mut egui::Ui, state: &AppState) {
    if let Some(label) = &state.busy_label {
        ui.add_space(8.0);
        ui.label(label);
        if let Some((dl, Some(total))) = state.download_progress
            && total > 0
        {
            let frac = (dl as f32 / total as f32).clamp(0.0, 1.0);
            ui.add(egui::ProgressBar::new(frac).show_percentage());
        } else {
            ui.spinner();
        }
    }
}
