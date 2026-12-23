use std::path::PathBuf;

use eframe::egui;
use jpautomine_core::{
    config::{AudioFormat, AudioSourceConfig, AudioSourceKind, Config, SubtitleSyncMode, UiTheme},
    subtitles::{SubtitleFormat, filter::validate_custom_regexes, parse_subtitle_str_with_config},
    tokenizer::download::SudachiDictVariant,
};

use crate::{
    components::field_mapping::{FieldMappingEditorState, show_field_mapping_editor},
    preview_media::open_file_externally,
    state::AppState,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum ConfigSubTab {
    #[default]
    AnkiAndMapping,
    Subtitles,
    Audio,
    Filters,
    Glossary,
    Media,
    TokenizerAndApp,
}

pub struct ConfigView {
    sub_tab: ConfigSubTab,
    field_editor: FieldMappingEditorState,
    ignored_words_text: String,
    ignored_words_loaded: bool,
    pub ignored_words_dirty: bool,
    last_ignored_words_version: u64,
    sudachi_path_text: String,
    sudachi_path_synced: bool,
    new_audio_kind: AudioSourceKind,
    new_audio_name: String,
    new_audio_url: String,
    test_audio_expr: String,
    test_audio_reading: String,
    custom_regex_text: String,
    custom_regex_synced: bool,
    subtitle_preview_input: String,
    pub rerun_wizard_requested: bool,
}

impl Default for ConfigView {
    fn default() -> Self {
        Self {
            sub_tab: ConfigSubTab::default(),
            field_editor: FieldMappingEditorState::default(),
            ignored_words_text: String::new(),
            ignored_words_loaded: false,
            ignored_words_dirty: false,
            last_ignored_words_version: 0,
            sudachi_path_text: String::new(),
            sudachi_path_synced: false,
            new_audio_kind: AudioSourceKind::CustomJson,
            new_audio_name: String::new(),
            new_audio_url: String::new(),
            test_audio_expr: "猫".to_string(),
            test_audio_reading: "ねこ".to_string(),
            custom_regex_text: String::new(),
            custom_regex_synced: false,
            subtitle_preview_input: "1\n00:00:01,000 --> 00:00:03,000\n（くるみ）《あの頃　ニュースは\n１００年に一度の大不況だとか➨\n\n2\n00:00:03,000 --> 00:00:05,500\n世界的金融危機だとか》[拍手]♪\n".to_string(),
            rerun_wizard_requested: false,
        }
    }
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
        self.custom_regex_text = state.config.subtitles.custom_regex.join("\n");
        self.custom_regex_synced = true;
    }

    fn ensure_synced(&mut self, state: &AppState) {
        if !self.sudachi_path_synced || !self.custom_regex_synced {
            self.sync_from_config(state);
        }
        if !self.ignored_words_loaded
            || (!self.ignored_words_dirty
                && self.last_ignored_words_version != state.ignored_words_version)
        {
            if let Ok(path) = Self::ignored_path(state)
                && let Ok(text) = std::fs::read_to_string(path)
            {
                self.ignored_words_text = text;
            }
            self.ignored_words_loaded = true;
            self.ignored_words_dirty = false;
            self.last_ignored_words_version = state.ignored_words_version;
        }
    }

    fn ignored_path(state: &AppState) -> anyhow::Result<PathBuf> {
        if let Some(p) = &state.config.filters.ignored_words_path {
            return Ok(p.clone());
        }
        Ok(Config::config_dir()?.join("ignored.txt"))
    }

    pub fn save_all(&mut self, state: &mut AppState) {
        state.save_config();
        self.save_ignored_words(state);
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
            ui.selectable_value(&mut self.sub_tab, ConfigSubTab::Subtitles, "Subtitles");
            ui.selectable_value(&mut self.sub_tab, ConfigSubTab::Audio, "Audio");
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
        let avail_height = (ui.available_height() - 52.0).max(100.0);
        egui::ScrollArea::vertical()
            .id_salt("config_scroll")
            .max_height(avail_height)
            .auto_shrink([false, false])
            .show(ui, |ui| match self.sub_tab {
                ConfigSubTab::AnkiAndMapping => self.show_anki_and_mapping(ui, ctx, state),
                ConfigSubTab::Subtitles => self.show_subtitles(ui, state),
                ConfigSubTab::Audio => self.show_audio(ui, ctx, state),
                ConfigSubTab::Filters => self.show_filters(ui, state),
                ConfigSubTab::Glossary => self.show_glossary(ui, state),
                ConfigSubTab::Media => self.show_media(ui, state),
                ConfigSubTab::TokenizerAndApp => self.show_tokenizer_and_app(ui, ctx, state),
            });

        ui.separator();
        let busy = state.busy_label.is_some();
        let busy_hint = "Wait for the current operation to finish.";
        ui.horizontal_wrapped(|ui| {
            let dirty = state.is_config_dirty() || self.ignored_words_dirty;
            let save_btn = if dirty && !busy {
                egui::Button::new(egui::RichText::new("Save Settings").color(egui::Color32::WHITE))
                    .fill(egui::Color32::from_rgb(40, 115, 195))
            } else {
                egui::Button::new("Save Settings")
            };
            if ui
                .add_enabled(dirty && !busy, save_btn)
                .on_disabled_hover_text(if busy {
                    busy_hint
                } else {
                    "No unsaved changes."
                })
                .clicked()
            {
                self.save_all(state);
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
        ui.horizontal_wrapped(|ui| {
            ui.label("AnkiConnect URL:");
            ui.text_edit_singleline(&mut state.config.anki.url);
            if ui.button("Test & Refresh").clicked() {
                state.spawn_anki_refresh(ctx);
            }
        });

        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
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
        ui.horizontal_wrapped(|ui| {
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

        ui.horizontal_wrapped(|ui| {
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

    fn show_subtitles(&mut self, ui: &mut egui::Ui, state: &mut AppState) {
        let sub = &mut state.config.subtitles;
        ui.strong("Subtitle Cleaning & Cue Merging");
        ui.add_space(4.0);

        ui.checkbox(
            &mut sub.remove_parentheses,
            "Remove speaker names / parenthesized text ( (...) / （...） )",
        );
        ui.checkbox(
            &mut sub.merge_multiline,
            "Merge multi-line subtitles into one line",
        );
        ui.checkbox(
            &mut sub.remove_square_brackets,
            "Remove square-bracketed text ( [...] / ［...］ )",
        );
        ui.checkbox(
            &mut sub.remove_dialogue_brackets,
            "Remove dialogue brackets ( 《》, 〈〉, ≪≫, ＞, ＜, 「」, 『』 )",
        );
        ui.checkbox(
            &mut sub.remove_music_symbols,
            "Remove music symbols ( ♪, ♫, ♬, ♩ )",
        );
        ui.checkbox(
            &mut sub.skip_music_lines,
            "Skip lines containing music symbols",
        );
        ui.checkbox(
            &mut sub.remove_curly_braces,
            "Remove curly-braced text ( {...} / ｛...｝ )",
        );
        ui.checkbox(
            &mut sub.remove_all_uppercase,
            "Remove all-uppercase text lines",
        );

        ui.horizontal(|ui| {
            ui.checkbox(
                &mut sub.merge_continuation_cues,
                "Merge continuation subtitles (e.g. ➨, ➡, →)",
            );
            ui.label("Max gap (ms):");
            ui.add_enabled(
                sub.merge_continuation_cues,
                egui::DragValue::new(&mut sub.merge_continuation_max_gap_ms)
                    .range(0..=10_000)
                    .speed(100),
            );
        });
        ui.checkbox(
            &mut sub.remove_continuation_symbols,
            "Remove continuation symbols ( ➨, ➡, →, ... )",
        );

        ui.add_space(6.0);
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.strong("Subtitle Auto-Sync (alass)");
            ui.label("Automatically aligns external subtitles that are out of sync with your video (for example, when using Japanese subtitles from a different release).");
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label("Auto-Sync Mode:");
                egui::ComboBox::from_id_salt("cfg_sub_sync_mode")
                    .selected_text(sub.sync_mode.display_name())
                    .width(240.0)
                    .show_ui(ui, |ui| {
                        for mode in [
                            SubtitleSyncMode::Off,
                            SubtitleSyncMode::Auto,
                            SubtitleSyncMode::ReferenceSub,
                            SubtitleSyncMode::Audio,
                        ] {
                            ui.selectable_value(&mut sub.sync_mode, mode, mode.display_name());
                        }
                    });
            });
            let mode_desc = match sub.sync_mode {
                SubtitleSyncMode::Off => {
                    "Use subtitle timestamps as-is (fastest; choose this if your subtitles already match the video)."
                }
                SubtitleSyncMode::Auto => {
                    "Recommended when subtitles are out of sync. Aligns against an embedded subtitle track in the video (e.g. English subs) if available, or falls back to the video's speech audio."
                }
                SubtitleSyncMode::ReferenceSub => {
                    "Aligns your Japanese subtitles against an embedded subtitle track inside the video (very fast and accurate when the video includes timed subtitles)."
                }
                SubtitleSyncMode::Audio => {
                    "Aligns subtitles directly to spoken dialogue in the video's audio track (useful when the video has no embedded subtitle tracks)."
                }
            };
            ui.weak(mode_desc);
            ui.add_space(4.0);
            ui.checkbox(
                &mut sub.sync_no_splits,
                "Single global offset only (disable split alignment)",
            )
            .on_hover_text("Shifts the entire subtitle file by one fixed amount. Leave unchecked to also fix timing jumps after commercial breaks or intro/outro differences.");
            ui.horizontal(|ui| {
                let penalty_tip = "Controls how easily auto-sync splits the timeline for commercial breaks or scene cuts (default 7). Higher values keep fewer splits; lower values allow more frequent timing adjustments.";
                ui.label("Split penalty:").on_hover_text(penalty_tip);
                ui.add_enabled(
                    !sub.sync_no_splits,
                    egui::DragValue::new(&mut sub.sync_split_penalty)
                        .range(1.0..=100.0)
                        .speed(0.5),
                )
                .on_hover_text(penalty_tip);
            });
        });

        ui.add_space(6.0);
        ui.strong("Custom Regex Filters (one pattern per line):");
        if ui
            .add(
                egui::TextEdit::multiline(&mut self.custom_regex_text)
                    .desired_rows(4)
                    .desired_width(f32::INFINITY),
            )
            .changed()
        {
            sub.custom_regex = self
                .custom_regex_text
                .lines()
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty())
                .collect();
        }
        if let Err(err) = validate_custom_regexes(&sub.custom_regex) {
            ui.colored_label(egui::Color32::from_rgb(220, 80, 80), format!("{err:#}"));
        }

        ui.add_space(8.0);
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.strong("Live Filter Preview (SRT)");
            ui.add(
                egui::TextEdit::multiline(&mut self.subtitle_preview_input)
                    .desired_rows(5)
                    .desired_width(f32::INFINITY),
            );
            ui.add_space(4.0);
            match parse_subtitle_str_with_config(
                &self.subtitle_preview_input,
                SubtitleFormat::Srt,
                &state.config.subtitles,
            ) {
                Ok(lines) if lines.is_empty() => {
                    ui.weak("(No spoken lines remaining after filters)");
                }
                Ok(lines) => {
                    for line in lines {
                        ui.label(format!(
                            "{} --> {} | {}",
                            format_ms(line.start_ms),
                            format_ms(line.end_ms),
                            line.text
                        ));
                    }
                }
                Err(err) => {
                    ui.colored_label(egui::Color32::from_rgb(220, 80, 80), format!("{err:#}"));
                }
            }
        });
    }

    fn show_audio(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, state: &mut AppState) {
        let busy = state.busy_label.is_some();
        let busy_hint = "Wait for the current operation to finish.";

        ui.checkbox(
            &mut state.config.audio.enabled,
            "Enable expression audio ({audio})",
        );
        ui.horizontal_wrapped(|ui| {
            ui.label("Concurrency:");
            ui.add(egui::DragValue::new(&mut state.config.audio.concurrency).range(1..=16));
            ui.label("Timeout (secs):");
            ui.add(egui::DragValue::new(&mut state.config.audio.timeout_secs).range(2..=60));
        });

        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.strong("Audio Sources (tried top-to-bottom)");
            if ui
                .add_enabled(
                    !busy,
                    egui::Button::new("Add Recommended (Yomitan Defaults)"),
                )
                .on_disabled_hover_text(busy_hint)
                .clicked()
            {
                for rec in AudioSourceConfig::recommended() {
                    if !state.config.audio.sources.iter().any(|s| s.kind == rec.kind) {
                        state.config.audio.sources.push(rec);
                    }
                }
            }
        });

        ui.add_space(4.0);
        if state.config.audio.sources.is_empty() {
            ui.label("No audio sources configured.");
        } else {
            let len = state.config.audio.sources.len();
            let mut move_op: Option<(usize, isize)> = None;
            let mut remove_idx: Option<usize> = None;

            egui::ScrollArea::horizontal()
                .id_salt("cfg_audio_sources_hscroll")
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    egui::Grid::new("cfg_audio_sources_grid")
                .num_columns(6)
                .spacing([8.0, 4.0])
                .striped(true)
                .show(ui, |ui| {
                    ui.strong("#");
                    ui.strong("On");
                    ui.strong("Name");
                    ui.strong("Type");
                    ui.strong("URL");
                    ui.strong("Actions");
                    ui.end_row();

                    for (idx, src) in state.config.audio.sources.iter_mut().enumerate() {
                        ui.label(format!("{}", idx + 1));
                        ui.add_enabled(!busy, egui::Checkbox::new(&mut src.enabled, ""))
                            .on_disabled_hover_text(busy_hint);
                        ui.label(&src.name);
                        ui.label(src.kind.display_name());
                        let url_label = src.url.as_deref().unwrap_or("-");
                        ui.add(egui::Label::new(url_label).truncate())
                            .on_hover_text(url_label);
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(!busy && idx > 0, egui::Button::new("↑").small())
                                .on_disabled_hover_text(busy_hint)
                                .clicked()
                            {
                                move_op = Some((idx, -1));
                            }
                            if ui
                                .add_enabled(!busy && idx + 1 < len, egui::Button::new("↓").small())
                                .on_disabled_hover_text(busy_hint)
                                .clicked()
                            {
                                move_op = Some((idx, 1));
                            }
                            if ui
                                .add_enabled(!busy, egui::Button::new("Remove").small())
                                .on_disabled_hover_text(busy_hint)
                                .clicked()
                            {
                                remove_idx = Some(idx);
                            }
                        });
                        ui.end_row();
                    }
                });
                });

            if let Some((idx, delta)) = move_op {
                let target = (idx as isize + delta) as usize;
                state.config.audio.sources.swap(idx, target);
            }
            if let Some(idx) = remove_idx {
                state.config.audio.sources.remove(idx);
            }
        }

        ui.add_space(8.0);
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.strong("Add Audio Source");
            ui.horizontal_wrapped(|ui| {
                ui.label("Type:");
                egui::ComboBox::from_id_salt("cfg_new_audio_kind")
                    .selected_text(self.new_audio_kind.display_name())
                    .width(200.0)
                    .show_ui(ui, |ui| {
                        for kind in [
                            AudioSourceKind::Jpod101,
                            AudioSourceKind::Jisho,
                            AudioSourceKind::LinguaLibre,
                            AudioSourceKind::Wiktionary,
                            AudioSourceKind::Custom,
                            AudioSourceKind::CustomJson,
                        ] {
                            ui.selectable_value(
                                &mut self.new_audio_kind,
                                kind,
                                kind.display_name(),
                            );
                        }
                    });
                ui.label("Name:");
                ui.add(
                    egui::TextEdit::singleline(&mut self.new_audio_name)
                        .hint_text(self.new_audio_kind.display_name())
                        .desired_width(150.0),
                );
            });

            if self.new_audio_kind.requires_url() {
                ui.horizontal_wrapped(|ui| {
                    ui.label("URL:");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.new_audio_url)
                            .hint_text("http://localhost:5050/?term={term}&reading={reading}")
                            .desired_width((ui.available_width() - 50.0).clamp(160.0, 380.0)),
                    );
                });
            }

            let can_add = !busy
                && (!self.new_audio_kind.requires_url()
                    || !self.new_audio_url.trim().is_empty());
            if ui
                .add_enabled(can_add, egui::Button::new("Add Source"))
                .on_disabled_hover_text(busy_hint)
                .clicked()
            {
                let name = if self.new_audio_name.trim().is_empty() {
                    self.new_audio_kind.display_name().to_string()
                } else {
                    self.new_audio_name.trim().to_string()
                };
                let url = if self.new_audio_kind.requires_url() {
                    Some(self.new_audio_url.trim().to_string())
                } else {
                    None
                };
                state.config.audio.sources.push(AudioSourceConfig {
                    name,
                    kind: self.new_audio_kind,
                    url,
                    enabled: true,
                });
                self.new_audio_name.clear();
                self.new_audio_url.clear();
            }
        });

        ui.add_space(8.0);
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.strong("Test Audio Lookup");
            ui.horizontal_wrapped(|ui| {
                ui.label("Expression:");
                ui.add(egui::TextEdit::singleline(&mut self.test_audio_expr).desired_width(100.0));
                ui.label("Reading:");
                ui.add(egui::TextEdit::singleline(&mut self.test_audio_reading).desired_width(100.0));
                if ui
                    .add_enabled(
                        !busy && !self.test_audio_expr.trim().is_empty(),
                        egui::Button::new("Test"),
                    )
                    .on_disabled_hover_text(busy_hint)
                    .clicked()
                {
                    state.spawn_audio_test(
                        ctx,
                        self.test_audio_expr.trim().to_string(),
                        self.test_audio_reading.trim().to_string(),
                    );
                }
            });
            if let Some((is_err, msg)) = &state.audio_test_result {
                let color = if *is_err {
                    egui::Color32::from_rgb(220, 80, 80)
                } else {
                    egui::Color32::from_rgb(80, 180, 110)
                };
                ui.colored_label(color, msg);
            }
        });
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
        ui.checkbox(
            &mut state.config.filters.skip_kana_only,
            "Skip kana-only words (hiragana / katakana only)",
        )
        .on_hover_text("Skips target words written only in hiragana or katakana (e.g. filler words, interjections, and onomatopoeia).");

        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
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
        ui.horizontal_wrapped(|ui| {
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
        ui.strong("Derived Forms");
        ui.checkbox(
            &mut state.config.filters.derived_forms.enabled,
            "Treat derived forms of known words as known",
        )
        .on_hover_text(
            "When enabled, dictionary entries derived from words you already know (e.g. verb stem nouns, お〜/ご〜 prefixes, 〜さ/〜み) are skipped as known during i+1 mining.",
        );
        egui::Frame::group(ui.style()).show(ui, |ui| {
            let df = &mut state.config.filters.derived_forms;
            ui.add_enabled_ui(df.enabled, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Enable All").clicked() {
                        df.enable_all_categories();
                    }
                    if ui.button("Disable All").clicked() {
                        df.disable_all_categories();
                    }
                });
                ui.add_space(2.0);
                ui.checkbox(&mut df.verb_stem_nouns, "Verb stem nouns (動く → 動き)");
                ui.checkbox(&mut df.honorific_prefixes, "お～ / ご～ prefixes (茶 → お茶)");
                ui.checkbox(&mut df.potential_passive, "Potential / passive forms (読む → 読める)");
                ui.checkbox(
                    &mut df.adverbial_forms,
                    "Adverbial forms ～く, ～に, ～て (詳しい → 詳しく)",
                );
                ui.checkbox(
                    &mut df.verb_adj_variants,
                    "Verb and adjective variants (済ませる → 済ます)",
                );
                ui.checkbox(
                    &mut df.appearance_impression,
                    "Appearance & impression ～げ, ～そう, ～っぽい (怪しい → 怪しげ)",
                );
                ui.checkbox(&mut df.adjective_nouns, "Adjective nouns ～さ, ～み (強い → 強さ)");
                ui.checkbox(&mut df.degree, "Degree ～め, ～すぎる (多い → 多め)");
                ui.checkbox(
                    &mut df.feelings_tendencies,
                    "Feelings & tendencies ～がる, ～がり (怖い → 怖がる)",
                );
                ui.checkbox(&mut df.tendency, "Tendency ～がち, ～気味 (遅れる → 遅れがち)");
                ui.checkbox(&mut df.intensifying_ma, "Intensifying 真っ～ (白い → 真っ白)");
            });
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
        ui.horizontal_wrapped(|ui| {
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
        ui.horizontal_wrapped(|ui| {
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
        ui.horizontal_wrapped(|ui| {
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
        ui.horizontal_wrapped(|ui| {
            ui.label("Sudachi Dictionary Path (optional override):");
            if ui.text_edit_singleline(&mut self.sudachi_path_text).changed() {
                let trimmed = self.sudachi_path_text.trim();
                state.config.tokenizer.sudachi_dict_path = if trimmed.is_empty() {
                    None
                } else {
                    Some(PathBuf::from(trimmed))
                };
            }
            if ui.button("Browse...").clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("Sudachi dictionary", &["dic"])
                    .pick_file()
            {
                self.sudachi_path_text = path.display().to_string();
                state.config.tokenizer.sudachi_dict_path = Some(path);
                state.refresh_local_status();
            }
        });

        let busy = state.busy_label.is_some();
        let busy_hint = "Wait for the current operation to finish.";

        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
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
        ui.horizontal_wrapped(|ui| {
            ui.label("Theme:");
            ui.selectable_value(&mut state.config.theme, UiTheme::Dark, "Dark");
            ui.selectable_value(&mut state.config.theme, UiTheme::Light, "Light");
        });

        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(!busy, egui::Button::new("Re-run Setup Wizard"))
                .on_disabled_hover_text(busy_hint)
                .clicked()
            {
                self.rerun_wizard_requested = true;
            }
            if ui.button("Open Config Folder").clicked() {
                match Config::config_dir() {
                    Ok(dir) => {
                        let _ = std::fs::create_dir_all(&dir);
                        if let Err(e) = open_file_externally(&dir) {
                            state.status_banner =
                                Some((true, format!("Failed to open config folder: {e:#}")));
                        }
                    }
                    Err(e) => {
                        state.status_banner =
                            Some((true, format!("Failed to resolve config dir: {e:#}")));
                    }
                }
            }
        });
    }
}

fn format_ms(ms: u64) -> String {
    let total_secs = ms / 1000;
    let rem_ms = ms % 1000;
    let h = total_secs / 3600;
    let m = (total_secs % 3600) / 60;
    let s = total_secs % 60;
    format!("{h:02}:{m:02}:{s:02}.{rem_ms:03}")
}
