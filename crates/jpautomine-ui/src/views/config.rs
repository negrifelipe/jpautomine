use std::path::PathBuf;

use eframe::egui;
use jpautomine_core::{
    config::{AudioFormat, Config},
    tokenizer::download::SudachiDictVariant,
};

use crate::{
    components::field_mapping::{FieldMappingEditorState, show_field_mapping_editor},
    state::AppState,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum ConfigSubTab {
    #[default]
    AnkiAndMapping,
    Filters,
    Glossary,
    Media,
    TokenizerAndApp,
}

#[derive(Default)]
pub struct ConfigView {
    sub_tab: ConfigSubTab,
    field_editor: FieldMappingEditorState,
    ignored_words_text: String,
    ignored_words_loaded: bool,
    ignored_words_dirty: bool,
    sudachi_path_text: String,
    sudachi_path_synced: bool,
    pub rerun_wizard_requested: bool,
}

impl ConfigView {
    pub fn sync_from_config(&mut self, state: &AppState) {
        self.sudachi_path_text = state
            .config
            .tokenizer
            .sudachi_dict_path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        self.sudachi_path_synced = true;
    }

    fn ensure_synced(&mut self, state: &AppState) {
        if !self.sudachi_path_synced {
            self.sync_from_config(state);
        }
        if !self.ignored_words_loaded {
            if let Ok(path) = Self::ignored_path(state)
                && let Ok(text) = std::fs::read_to_string(path)
            {
                self.ignored_words_text = text;
            }
            self.ignored_words_loaded = true;
            self.ignored_words_dirty = false;
        }
    }

    fn ignored_path(state: &AppState) -> anyhow::Result<PathBuf> {
        if let Some(p) = &state.config.filters.ignored_words_path {
            return Ok(p.clone());
        }
        Ok(Config::config_dir()?.join("ignored.txt"))
    }

    fn save_ignored_words(&mut self, state: &mut AppState) {
        if !self.ignored_words_dirty {
            return;
        }
        match Self::ignored_path(state) {
            Ok(path) => {
                if let Some(parent) = path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                match std::fs::write(&path, &self.ignored_words_text) {
                    Ok(()) => self.ignored_words_dirty = false,
                    Err(e) => {
                        state.status_banner =
                            Some((true, format!("Failed to save ignored.txt: {e}")));
                    }
                }
            }
            Err(e) => {
                state.status_banner = Some((true, format!("Failed to resolve ignored.txt: {e}")));
            }
        }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, state: &mut AppState) {
        self.ensure_synced(state);

        ui.heading("Settings");
        ui.add_space(4.0);

        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(
                &mut self.sub_tab,
                ConfigSubTab::AnkiAndMapping,
                "Anki & Mapping",
            );
            ui.selectable_value(&mut self.sub_tab, ConfigSubTab::Filters, "Filters");
            ui.selectable_value(&mut self.sub_tab, ConfigSubTab::Glossary, "Glossary");
            ui.selectable_value(&mut self.sub_tab, ConfigSubTab::Media, "Media");
            ui.selectable_value(
                &mut self.sub_tab,
                ConfigSubTab::TokenizerAndApp,
                "Tokenizer & App",
            );
        });
        ui.separator();

        // Reserve space at the bottom for the sticky Save/Discard bar.
        let avail_height = (ui.available_height() - 44.0).max(160.0);
        egui::ScrollArea::vertical()
            .max_height(avail_height)
            .show(ui, |ui| match self.sub_tab {
                ConfigSubTab::AnkiAndMapping => self.show_anki_and_mapping(ui, ctx, state),
                ConfigSubTab::Filters => self.show_filters(ui, state),
                ConfigSubTab::Glossary => self.show_glossary(ui, state),
                ConfigSubTab::Media => self.show_media(ui, state),
                ConfigSubTab::TokenizerAndApp => self.show_tokenizer_and_app(ui, ctx, state),
            });

        ui.separator();
        let busy = state.busy_label.is_some();
        let busy_hint = "Wait for the current operation to finish.";
        ui.horizontal(|ui| {
            let dirty = state.is_config_dirty() || self.ignored_words_dirty;
            if ui
                .add_enabled(dirty && !busy, egui::Button::new("Save Settings"))
                .on_disabled_hover_text(if busy {
                    busy_hint
                } else {
                    "No unsaved changes."
                })
                .clicked()
            {
                state.save_config();
                self.save_ignored_words(state);
            }
            if ui
                .add_enabled(dirty, egui::Button::new("Discard Changes"))
                .clicked()
            {
                state.config = state.saved_config.clone();
                self.sync_from_config(state);
                self.ignored_words_loaded = false;
                self.ignored_words_dirty = false;
                state.status_banner = Some((false, "Unsaved changes discarded.".to_owned()));
            }
            if dirty {
                ui.colored_label(
                    egui::Color32::from_rgb(220, 160, 60),
                    "You have unsaved changes.",
                );
            }
        });
    }

    fn show_anki_and_mapping(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        state: &mut AppState,
    ) {
        ui.horizontal(|ui| {
            ui.label("AnkiConnect URL:");
            ui.text_edit_singleline(&mut state.config.anki.url);
            if ui.button("Test & Refresh").clicked() {
                state.spawn_anki_refresh(ctx);
            }
        });

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label("Target Deck:");
            if state.decks.is_empty() {
                ui.text_edit_singleline(&mut state.config.anki.target_deck);
            } else {
                egui::ComboBox::from_id_salt("cfg_target_deck")
                    .selected_text(&state.config.anki.target_deck)
                    .width(240.0)
                    .show_ui(ui, |ui| {
                        for d in &state.decks {
                            ui.selectable_value(
                                &mut state.config.anki.target_deck,
                                d.clone(),
                                d,
                            );
                        }
                    });
            }

            ui.label("Note Type:");
            if state.models.is_empty() {
                ui.text_edit_singleline(&mut state.config.anki.note_type);
            } else {
                let prev = state.config.anki.note_type.clone();
                egui::ComboBox::from_id_salt("cfg_note_type")
                    .selected_text(&state.config.anki.note_type)
                    .width(220.0)
                    .show_ui(ui, |ui| {
                        for m in &state.models {
                            ui.selectable_value(
                                &mut state.config.anki.note_type,
                                m.clone(),
                                m,
                            );
                        }
                    });
                if state.config.anki.note_type != prev {
                    state.spawn_load_model_fields(ctx, state.config.anki.note_type.clone());
                }
            }
        });

        ui.add_space(6.0);
        ui.strong("Known Words Decks:");
        if state.decks.is_empty() {
            let mut text = state.config.anki.known_decks.join(", ");
            if ui.text_edit_singleline(&mut text).changed() {
                state.config.anki.known_decks = text
                    .split(',')
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty())
                    .collect();
            }
        } else {
            egui::Frame::group(ui.style()).show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("cfg_known_decks")
                    .max_height(110.0)
                    .show(ui, |ui| {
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
            "Ignore New (unstudied) cards in known decks (-is:new)",
        );

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label("Known Word Fields:");
            let mut expr_text = state.config.anki.known_word_fields.join(", ");
            if ui.text_edit_singleline(&mut expr_text).changed() {
                state.config.anki.known_word_fields = expr_text
                    .split(',')
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty())
                    .collect();
            }
        });

        ui.horizontal(|ui| {
            ui.label("Tags (comma-separated):");
            let mut tags_text = state.config.anki.tags.join(", ");
            if ui.text_edit_singleline(&mut tags_text).changed() {
                state.config.anki.tags = tags_text
                    .split(',')
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty())
                    .collect();
            }
            ui.checkbox(
                &mut state.config.anki.allow_duplicate,
                "Allow duplicate notes",
            );
        });

        ui.separator();
        ui.strong("Field Mapping ([field_mapping])");
        show_field_mapping_editor(
            ui,
            "cfg_field_mapping",
            &mut state.config.field_mapping,
            &state.model_fields,
            &state.config.glossary,
            &state.dicts,
            &mut self.field_editor,
        );
    }

    fn show_filters(&mut self, ui: &mut egui::Ui, state: &mut AppState) {
        ui.checkbox(
            &mut state.config.filters.only_i_plus_one,
            "Only mine i+1 sentences (exactly 1 unknown word)",
        );
        ui.checkbox(
            &mut state.config.filters.exclude_proper_nouns,
            "Exclude proper nouns",
        );

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label("Min sentence length (chars):");
            ui.add(
                egui::DragValue::new(&mut state.config.filters.min_sentence_chars).range(0..=200),
            );
            ui.label("Max sentence length:");
            ui.add(
                egui::DragValue::new(&mut state.config.filters.max_sentence_chars).range(1..=500),
            );
        });

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let mut has_max_freq = state.config.filters.max_frequency_rank.is_some();
            if ui
                .checkbox(&mut has_max_freq, "Max frequency rank:")
                .changed()
            {
                state.config.filters.max_frequency_rank = if has_max_freq { Some(20_000) } else { None };
            }
            if let Some(rank) = &mut state.config.filters.max_frequency_rank {
                ui.add(egui::DragValue::new(rank).range(100..=200_000).speed(100));
            }
        });

        ui.add_space(8.0);
        ui.strong("Ignored Words (ignored.txt — one word per line):");
        let resp = ui.add(
            egui::TextEdit::multiline(&mut self.ignored_words_text)
                .desired_rows(8)
                .desired_width(f32::INFINITY),
        );
        if resp.changed() {
            self.ignored_words_dirty = true;
        }
    }

    fn show_glossary(&mut self, ui: &mut egui::Ui, state: &mut AppState) {
        ui.checkbox(
            &mut state.config.glossary.compact_glossaries,
            "Compact glossaries (single-line style)",
        );
        ui.checkbox(
            &mut state.config.glossary.compact_tags,
            "Compact tags (omit repeated dictionary tags on consecutive entries)",
        );
        ui.add_space(6.0);
        ui.weak("Dictionary priority order is managed in the Dictionaries tab.");
    }

    fn show_media(&mut self, ui: &mut egui::Ui, state: &mut AppState) {
        ui.checkbox(&mut state.config.media.extract_audio, "Extract sentence audio");
        ui.checkbox(&mut state.config.media.extract_picture, "Extract screenshot");

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label("Audio Format:");
            egui::ComboBox::from_id_salt("cfg_audio_fmt")
                .selected_text(match state.config.media.audio_format {
                    AudioFormat::Opus => "Opus (.opus)",
                    AudioFormat::Mp3 => "MP3 (.mp3)",
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(
                        &mut state.config.media.audio_format,
                        AudioFormat::Opus,
                        "Opus (.opus)",
                    );
                    ui.selectable_value(
                        &mut state.config.media.audio_format,
                        AudioFormat::Mp3,
                        "MP3 (.mp3)",
                    );
                });
            ui.label("Audio bitrate:");
            ui.text_edit_singleline(&mut state.config.media.audio_bitrate);
        });

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label("Audio padding (ms):");
            ui.add(
                egui::DragValue::new(&mut state.config.media.audio_padding_ms)
                    .range(0..=5000)
                    .speed(25),
            );
            ui.label("FFmpeg concurrency:");
            ui.add(egui::DragValue::new(&mut state.config.media.concurrency).range(1..=16));
        });

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label("Screenshot height (px):");
            ui.add(
                egui::DragValue::new(&mut state.config.media.screenshot_height)
                    .range(120..=2160)
                    .speed(10),
            );
            ui.label("WebP quality (1-100):");
            ui.add(
                egui::DragValue::new(&mut state.config.media.screenshot_quality).range(1..=100),
            );
        });
    }

    fn show_tokenizer_and_app(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        state: &mut AppState,
    ) {
        ui.horizontal(|ui| {
            ui.label("Sudachi Dictionary Path (optional override):");
            if ui.text_edit_singleline(&mut self.sudachi_path_text).changed() {
                let trimmed = self.sudachi_path_text.trim();
                state.config.tokenizer.sudachi_dict_path = if trimmed.is_empty() {
                    None
                } else {
                    Some(PathBuf::from(trimmed))
                };
            }
        });

        let busy = state.busy_label.is_some();
        let busy_hint = "Wait for the current operation to finish.";

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label("Download Sudachi V1:");
            if ui
                .add_enabled(!busy, egui::Button::new("Core (~65 MB)"))
                .on_disabled_hover_text(busy_hint)
                .clicked()
            {
                state.spawn_download_sudachi(ctx, SudachiDictVariant::Core);
            }
            if ui
                .add_enabled(!busy, egui::Button::new("Full (~100 MB)"))
                .on_disabled_hover_text(busy_hint)
                .clicked()
            {
                state.spawn_download_sudachi(ctx, SudachiDictVariant::Full);
            }
        });

        ui.separator();
        ui.horizontal(|ui| {
            ui.label("Theme:");
            if ui.button("Dark").clicked() {
                ctx.set_visuals(egui::Visuals::dark());
            }
            if ui.button("Light").clicked() {
                ctx.set_visuals(egui::Visuals::light());
            }
        });

        ui.add_space(8.0);
        if ui
            .add_enabled(!busy, egui::Button::new("Re-run Setup Wizard"))
            .on_disabled_hover_text(busy_hint)
            .clicked()
        {
            self.rerun_wizard_requested = true;
        }
    }
}
