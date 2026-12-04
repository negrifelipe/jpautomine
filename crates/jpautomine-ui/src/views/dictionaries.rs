use eframe::egui;
use jpautomine_core::card::dict_kebab_case;
use jpautomine_core::dictionary::download::RecommendedDict;
use jpautomine_core::dictionary::{DictionaryCategory, DictionaryManager, InstalledDictionary};

use crate::state::AppState;

pub struct DictionariesView {
    pub show_recommended_modal: bool,
    pub selected_recommended: [bool; 5],
    pub low_ram_import: bool,
    pub confirm_remove_dir: Option<String>,
}

impl Default for DictionariesView {
    fn default() -> Self {
        Self {
            show_recommended_modal: false,
            selected_recommended: [true, true, true, true, true],
            low_ram_import: false,
            confirm_remove_dir: None,
        }
    }
}

impl DictionariesView {
    pub fn show(&mut self, ui: &mut egui::Ui, state: &mut AppState) {
        ui.heading("Dictionaries");
        ui.label("Organize lookup priority by category. Top-to-bottom order determines glossary-first and lookup precedence.");
        ui.add_space(6.0);

        let busy = state.busy_label.is_some();
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!busy, egui::Button::new("Import .zip..."))
                .clicked()
                && let Some(paths) = rfd::FileDialog::new()
                    .add_filter("Yomitan dictionary", &["zip"])
                    .pick_files()
            {
                state.spawn_import_local_zips(ui.ctx(), paths, self.low_ram_import);
            }

            if ui
                .add_enabled(!busy, egui::Button::new("Download Recommended..."))
                .clicked()
            {
                self.show_recommended_modal = true;
            }

            if ui.button("Refresh").clicked() {
                state.refresh_local_status();
            }

            ui.checkbox(&mut self.low_ram_import, "Low RAM import");
        });

        if let Some(label) = &state.busy_label {
            ui.add_space(4.0);
            ui.label(label);
            if let Some((dl, Some(total))) = state.download_progress
                && total > 0
            {
                ui.add(egui::ProgressBar::new((dl as f32 / total as f32).clamp(0.0, 1.0)).show_percentage());
            } else {
                ui.spinner();
            }
        }

        ui.separator();

        egui::ScrollArea::vertical().show(ui, |ui| {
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
        });

        if self.show_recommended_modal {
            egui::Window::new("Download Recommended Yomitan Dictionaries")
                .collapsible(false)
                .resizable(false)
                .show(ui.ctx(), |ui| {
                    for (idx, dict) in RecommendedDict::ALL.iter().enumerate() {
                        ui.checkbox(
                            &mut self.selected_recommended[idx],
                            format!("{} — {}", dict.display_name(), dict.description()),
                        );
                    }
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

                egui::Grid::new(format!("dict_grid_{title}"))
                    .num_columns(6)
                    .spacing([10.0, 6.0])
                    .striped(true)
                    .show(ui, |ui| {
                        ui.strong("#");
                        ui.strong("On");
                        ui.strong("Name");
                        ui.strong("Entries / Marker");
                        ui.strong("Priority");
                        ui.strong("");
                        ui.end_row();

                        let len = dicts.len();
                        for (idx, d) in dicts.iter().enumerate() {
                            ui.label(format!("{}", idx + 1));

                            let mut enabled = d.enabled;
                            if ui.checkbox(&mut enabled, "").changed() {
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
                            ui.horizontal(|ui| {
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
                            });

                            ui.horizontal(|ui| {
                                if ui
                                    .add_enabled(idx > 0, egui::Button::new("↑").small())
                                    .clicked()
                                {
                                    if let Ok(mut mgr) = DictionaryManager::open_default() {
                                        let _ = mgr.move_in_category(category, &d.dir_name, -1);
                                    }
                                    state.refresh_local_status();
                                }
                                if ui
                                    .add_enabled(idx + 1 < len, egui::Button::new("↓").small())
                                    .clicked()
                                {
                                    if let Ok(mut mgr) = DictionaryManager::open_default() {
                                        let _ = mgr.move_in_category(category, &d.dir_name, 1);
                                    }
                                    state.refresh_local_status();
                                }
                            });

                            if ui.small_button("Remove").clicked() {
                                self.confirm_remove_dir = Some(d.dir_name.clone());
                            }
                            ui.end_row();
                        }
                    });
            });
    }
}
