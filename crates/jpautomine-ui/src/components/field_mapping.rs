use std::collections::BTreeMap;

use eframe::egui;
use jpautomine_core::card::{
    CardData, MarkerGroup, available_field_markers, is_valid_field_mapping_value,
};
use jpautomine_core::config::GlossaryConfig;
use jpautomine_core::dictionary::InstalledDictionary;

#[derive(Default)]
pub struct FieldMappingEditorState {
    pub token_filter: String,
    pub show_preview: bool,
}

pub fn show_field_mapping_editor(
    ui: &mut egui::Ui,
    id_salt: &str,
    mapping: &mut BTreeMap<String, String>,
    model_fields: &[String],
    glossary_cfg: &GlossaryConfig,
    dicts: &[InstalledDictionary],
    editor_state: &mut FieldMappingEditorState,
) {
    let markers = available_field_markers(dicts);

    let fields_to_show: Vec<String> = if !model_fields.is_empty() {
        model_fields.to_vec()
    } else {
        mapping.keys().cloned().collect()
    };

    ui.horizontal_wrapped(|ui| {
        if ui.button("Auto-fill Empty Fields").clicked() {
            for field in &fields_to_show {
                let entry = mapping.entry(field.clone()).or_default();
                if entry.trim().is_empty() {
                    *entry = suggest_card_key(field).to_string();
                }
            }
        }
        ui.checkbox(&mut editor_state.show_preview, "Show Live Card Preview");
    });

    if fields_to_show.is_empty() {
        ui.label("No Note Type fields loaded. Connect to AnkiConnect and select a Note Type.");
        return;
    }

    ui.add_space(4.0);
    egui::ScrollArea::horizontal()
        .id_salt(format!("{id_salt}_hscroll"))
        .auto_shrink([false, true])
        .show(ui, |ui| {
            egui::Grid::new(format!("{id_salt}_grid"))
        .num_columns(4)
        .spacing([8.0, 6.0])
        .striped(true)
        .show(ui, |ui| {
            ui.strong("Anki Field");
            ui.strong("Value (Token, {template} HTML, or literal)");
            ui.strong("Insert Token");
            ui.strong("");
            ui.end_row();

            for field in &fields_to_show {
                let val = mapping.entry(field.clone()).or_default();

                ui.label(field);
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(val)
                            .desired_width(280.0)
                            .hint_text("e.g. expression or {cloze-prefix}<b>{cloze-body}</b>"),
                    );
                    if !is_valid_field_mapping_value(val) {
                        ui.colored_label(egui::Color32::from_rgb(220, 80, 80), "⚠")
                            .on_hover_text("Invalid template or unknown Yomitan marker.");
                    }
                });

                egui::ComboBox::from_id_salt(format!("{id_salt}_combo_{field}"))
                    .selected_text("+ Token")
                    .width(220.0)
                    .show_ui(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label("Filter:");
                            ui.text_edit_singleline(&mut editor_state.token_filter);
                            if !editor_state.token_filter.is_empty()
                                && ui.small_button("×").clicked()
                            {
                                editor_state.token_filter.clear();
                            }
                        });
                        ui.separator();

                        let filter_lower = editor_state.token_filter.trim().to_ascii_lowercase();
                        for group in [
                            MarkerGroup::Standard,
                            MarkerGroup::Glossary,
                            MarkerGroup::SingleGlossary,
                            MarkerGroup::Frequency,
                            MarkerGroup::PitchAccent,
                            MarkerGroup::SentenceCloze,
                            MarkerGroup::MediaSource,
                        ] {
                            let group_items: Vec<_> = markers
                                .iter()
                                .filter(|m| {
                                    m.group == group
                                        && (filter_lower.is_empty()
                                            || m.token.to_ascii_lowercase().contains(&filter_lower)
                                            || m.description
                                                .to_ascii_lowercase()
                                                .contains(&filter_lower))
                                })
                                .collect();
                            if group_items.is_empty() {
                                continue;
                            }
                            ui.strong(group.label());
                            for item in group_items {
                                let label = format!("{} — {}", item.token, item.description);
                                if ui.selectable_label(false, label).clicked() {
                                    apply_token_selection(val, &item.token);
                                }
                            }
                            ui.separator();
                        }
                    });

                if ui.small_button("×").on_hover_text("Clear field").clicked() {
                    val.clear();
                }
                ui.end_row();
            }
        });
        });

    if editor_state.show_preview {
        ui.add_space(8.0);
        egui::CollapsingHeader::new("Live Card Preview (Sample: 食べる)")
            .default_open(true)
            .show(ui, |ui| {
                let sample = CardData::sample_preview(dicts);
                let resolved = sample.resolve_anki_fields_with_options(mapping, glossary_cfg);
                egui::ScrollArea::horizontal()
                    .id_salt(format!("{id_salt}_preview_hscroll"))
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        egui::Grid::new(format!("{id_salt}_preview_grid"))
                    .num_columns(2)
                    .spacing([12.0, 4.0])
                    .max_col_width(480.0)
                    .striped(true)
                    .show(ui, |ui| {
                        for (k, v) in resolved {
                            ui.strong(k);
                            ui.label(v);
                            ui.end_row();
                        }
                    });
                    });
            });
    }
}

fn apply_token_selection(current: &mut String, token: &str) {
    let trimmed = current.trim();
    if trimmed.contains('{') || trimmed.contains('<') {
        current.push_str(&format!("{{{token}}}"));
    } else {
        *current = token.to_string();
    }
}

fn suggest_card_key(anki_field: &str) -> &'static str {
    let lower = anki_field.to_ascii_lowercase();
    if lower.contains("audio") {
        "sentence_audio"
    } else if lower.contains("picture") || lower.contains("image") || lower.contains("screenshot") {
        "picture"
    } else if lower.contains("reading") || lower.contains("furigana") {
        "reading"
    } else if lower.contains("sentence") || lower.contains("context") {
        "sentence_highlighted"
    } else if lower.contains("main") || lower.contains("primary") {
        "glossary-first-brief"
    } else if lower.contains("glossary") || lower.contains("def") || lower.contains("meaning") {
        "glossary"
    } else if lower.contains("pitch") && lower.contains("cat") {
        "pitch-accent-categories"
    } else if lower.contains("pitch") {
        "pitch-accent-positions"
    } else if lower == "frequency" || lower == "frequencies" {
        "frequencies"
    } else if lower.contains("freq") {
        "frequency_rank"
    } else if lower.contains("misc") || lower.contains("source") {
        "source_filename"
    } else if lower.contains("expr")
        || lower.contains("word")
        || lower.contains("vocab")
        || lower == "front"
    {
        "expression"
    } else {
        ""
    }
}
