use eframe::egui;
use jpautomine_core::card::dict_kebab_case;
use jpautomine_core::config::Config;
use jpautomine_core::dictionary::download::RecommendedDict;
use jpautomine_core::dictionary::{DictionaryCategory, DictionaryManager, InstalledDictionary};

use crate::preview_media::open_file_externally;
use crate::state::AppState;

pub struct DictionariesView {
    pub show_recommended_modal: bool,
    pub selected_recommended: [bool; 5],
    pub low_ram_import: bool,
    pub confirm_remove_dir: Option<String>,
    pub test_lookup_expr: String,
    pub test_lookup_reading: String,
}

impl Default for DictionariesView {
    fn default() -> Self {
        Self {
            show_recommended_modal: false,
            selected_recommended: [true, true, true, true, true],
            low_ram_import: false,
            confirm_remove_dir: None,
            test_lookup_expr: "食べる".to_string(),
            test_lookup_reading: String::new(),
        }
    }
}

impl DictionariesView {
    pub fn show(&mut self, ui: &mut egui::Ui, state: &mut AppState) {
        ui.heading("Dictionaries");
        ui.label("Organize lookup priority by category. Top-to-bottom order determines glossary-first and lookup precedence.");
        ui.add_space(6.0);

        let busy = state.busy_label.is_some();
        let busy_hint = "Wait for the current operation to finish before modifying dictionaries.";
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(!busy, egui::Button::new("Import .zip..."))
                .on_disabled_hover_text(busy_hint)
                .clicked()
                && let Some(paths) = rfd::FileDialog::new()
                    .add_filter("Yomitan dictionary", &["zip"])
                    .pick_files()
            {
                state.spawn_import_local_zips(ui.ctx(), paths, self.low_ram_import);
            }

            if ui
                .add_enabled(!busy, egui::Button::new("Download Recommended..."))
                .on_disabled_hover_text(busy_hint)
                .clicked()
            {
                self.show_recommended_modal = true;
            }

            if ui
                .add_enabled(!busy, egui::Button::new("Refresh"))
                .on_disabled_hover_text(busy_hint)
                .clicked()
            {
                state.refresh_local_status();
            }

            ui.add_enabled(!busy, egui::Checkbox::new(&mut self.low_ram_import, "Low RAM import"))
                .on_disabled_hover_text(busy_hint);

            if ui
                .button("Open Folder")
                .on_hover_text("Open the dictionaries directory")
                .clicked()
            {
                match Config::dicts_dir() {
                    Ok(dir) => {
                        let _ = std::fs::create_dir_all(&dir);
                        if let Err(e) = open_file_externally(&dir) {
                            state.status_banner =
                                Some((true, format!("Failed to open folder: {e:#}")));
                        }
                    }
                    Err(e) => {
                        state.status_banner =
                            Some((true, format!("Failed to resolve dicts dir: {e:#}")));
                    }
                }
            }
        });

        ui.separator();

        egui::ScrollArea::vertical()
            .id_salt("dicts_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
            let term_dicts = state.term_dicts.clone();
            let freq_dicts = state.freq_dicts.clone();
            let pitch_dicts = state.pitch_dicts.clone();

            self.show_category_section(
                ui,
                state,
                "Term Dictionaries",
                "Used for definitions (glossary, glossary-first, single-glossary-<slug>-brief).",
                DictionaryCategory::Term,
                &term_dicts,
            );
            ui.add_space(10.0);

            self.show_category_section(
                ui,
                state,
                "Frequency Dictionaries",
                "Used for frequency_rank filtering and single-frequency-number-<slug>.",
                DictionaryCategory::Frequency,
                &freq_dicts,
            );
            ui.add_space(10.0);

            self.show_category_section(
                ui,
                state,
                "Pitch Accent Dictionaries",
                "Used for pitch-accents, pitch-accent-positions, and pitch-accent-categories.",
                DictionaryCategory::Pitch,
                &pitch_dicts,
            );
            ui.add_space(10.0);

            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.strong("Test Dictionary Lookup");
                ui.horizontal_wrapped(|ui| {
                    ui.label("Word:");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.test_lookup_expr).desired_width(120.0),
                    );
                    ui.label("Reading (optional):");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.test_lookup_reading)
                            .desired_width(110.0),
                    );
                    if ui
                        .add_enabled(
                            !busy && !self.test_lookup_expr.trim().is_empty(),
                            egui::Button::new("Lookup"),
                        )
                        .clicked()
                    {
                        state.spawn_dict_lookup(
                            ui.ctx(),
                            self.test_lookup_expr.clone(),
                            self.test_lookup_reading.clone(),
                        );
                    }
                });
                if let Some((is_err, msg)) = &state.dict_lookup_result {
                    let color = if *is_err {
                        egui::Color32::from_rgb(220, 80, 80)
                    } else {
                        egui::Color32::from_rgb(80, 180, 110)
                    };
                    ui.colored_label(color, msg);
                }
            });
        });

        if self.show_recommended_modal {
            egui::Window::new("Download Recommended Yomitan Dictionaries")
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .collapsible(false)
                .resizable(false)
                .show(ui.ctx(), |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("rec_dicts_modal_scroll")
                        .max_height(280.0)
                        .show(ui, |ui| {
                            for (idx, dict) in RecommendedDict::ALL.iter().enumerate() {
                                ui.checkbox(
                                    &mut self.selected_recommended[idx],
                                    format!("{} — {}", dict.display_name(), dict.description()),
                                );
                            }
                        });
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(!busy, egui::Button::new("Download & Import"))
                            .clicked()
                        {
                            let chosen: Vec<RecommendedDict> = RecommendedDict::ALL
                                .iter()
                                .enumerate()
                                .filter_map(|(i, &d)| {
                                    if self.selected_recommended[i] { Some(d) } else { None }
                                })
                                .collect();
                            state.spawn_download_recommended_dicts(
                                ui.ctx(),
                                chosen,
                                self.low_ram_import,
                            );
                            self.show_recommended_modal = false;
                        }
                        if ui.button("Close").clicked() {
                            self.show_recommended_modal = false;
                        }
                    });
                });
        }

        if let Some(dir_name) = self.confirm_remove_dir.clone() {
            egui::Window::new("Remove Dictionary?")
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .collapsible(false)
                .resizable(false)
                .show(ui.ctx(), |ui| {
                    ui.label(format!(
                        "Remove '{dir_name}' from disk and manifest? This cannot be undone."
                    ));
                    ui.horizontal(|ui| {
                        if ui.button("Remove").clicked() {
                            if let Ok(mut mgr) = DictionaryManager::open_default() {
                                let _ = mgr.remove(&dir_name);
                            }
                            state.refresh_local_status();
                            self.confirm_remove_dir = None;
                        }
                        if ui.button("Cancel").clicked() {
                            self.confirm_remove_dir = None;
                        }
                    });
                });
        }
    }

    fn show_category_section(
        &mut self,
        ui: &mut egui::Ui,
        state: &mut AppState,
        title: &str,
        subtitle: &str,
        category: DictionaryCategory,
        dicts: &[InstalledDictionary],
    ) {
        egui::CollapsingHeader::new(format!("{title} ({})", dicts.len()))
            .default_open(true)
            .show(ui, |ui| {
                ui.label(subtitle);
                if dicts.is_empty() {
                    ui.label("No dictionaries in this category.");
                    return;
                }

                egui::ScrollArea::horizontal()
                    .id_salt(format!("dict_grid_hscroll_{title}"))
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        egui::Grid::new(format!("dict_grid_{title}"))
                    .num_columns(7)
                    .spacing([12.0, 6.0])
                    .max_col_width(340.0)
                    .striped(true)
                    .show(ui, |ui| {
                        ui.strong("#");
                        ui.strong("On");
                        ui.strong("Name");
                        ui.strong("Entries");
                        ui.strong("Marker");
                        ui.strong("Priority");
                        ui.strong("");
                        ui.end_row();

                        let busy = state.busy_label.is_some();
                        let busy_hint = "Wait for the current operation to finish before modifying dictionaries.";
                        let len = dicts.len();
                        for (idx, d) in dicts.iter().enumerate() {
                            ui.label(format!("{}", idx + 1));

                            let mut enabled = d.enabled;
                            if ui
                                .add_enabled(!busy, egui::Checkbox::new(&mut enabled, ""))
                                .on_disabled_hover_text(busy_hint)
                                .changed()
                            {
                                if let Ok(mut mgr) = DictionaryManager::open_default() {
                                    let _ = mgr.set_enabled(&d.dir_name, enabled);
                                }
                                state.refresh_local_status();
                            }

                            ui.label(&d.title);

                            let slug = dict_kebab_case(&d.title);
                            let (count, marker) = match category {
                                DictionaryCategory::Term => {
                                    (d.terms, format!("single-glossary-{slug}-brief"))
                                }
                                DictionaryCategory::Frequency => {
                                    (d.freq, format!("single-frequency-number-{slug}"))
                                }
                                DictionaryCategory::Pitch => {
                                    (d.pitch, "pitch-accent-positions".to_string())
                                }
                            };
                            ui.label(format!("{count}"));
                            if ui
                                .small_button(&marker)
                                .on_hover_text("Click to copy Yomitan marker")
                                .clicked()
                            {
                                ui.ctx().copy_text(marker.clone());
                                state.status_banner =
                                    Some((false, format!("Copied marker: {marker}")));
                            }

                            ui.horizontal(|ui| {
                                if ui
                                    .add_enabled(!busy && idx > 0, egui::Button::new("↑").small())
                                    .on_disabled_hover_text(busy_hint)
                                    .clicked()
                                {
                                    if let Ok(mut mgr) = DictionaryManager::open_default() {
                                        let _ = mgr.move_in_category(category, &d.dir_name, -1);
                                    }
                                    state.refresh_local_status();
                                }
                                if ui
                                    .add_enabled(!busy && idx + 1 < len, egui::Button::new("↓").small())
                                    .on_disabled_hover_text(busy_hint)
                                    .clicked()
                                {
                                    if let Ok(mut mgr) = DictionaryManager::open_default() {
                                        let _ = mgr.move_in_category(category, &d.dir_name, 1);
                                    }
                                    state.refresh_local_status();
                                }
                            });

                            if ui
                                .add_enabled(!busy, egui::Button::new("Remove").small())
                                .on_disabled_hover_text(busy_hint)
                                .clicked()
                            {
                                self.confirm_remove_dir = Some(d.dir_name.clone());
                            }
                            ui.end_row();
                        }
                    });
                    });
            });
    }
}
