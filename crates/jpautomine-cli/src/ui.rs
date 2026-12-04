use std::path::PathBuf;
use std::time::Duration;

use anyhow::Result;
use comfy_table::{ContentArrangement, Table};
use indicatif::{ProgressBar, ProgressStyle};
use jpautomine_core::card::CardData;
use jpautomine_core::dictionary::download::{RecommendedDict, download_and_import_recommended};
use jpautomine_core::dictionary::{DictionaryManager, InstalledDictionary};
use jpautomine_core::events::MiningEvent;
use jpautomine_core::tokenizer::download::{SudachiDictVariant, download_sudachi_dict};
use tokio::sync::mpsc;

pub fn spawn_progress_listener(
    mut rx: mpsc::Receiver<MiningEvent>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let spinner = ProgressBar::new_spinner();
        spinner.set_style(
            ProgressStyle::with_template("{spinner:.cyan} {msg}")
                .unwrap_or_else(|_| ProgressStyle::default_spinner()),
        );
        spinner.enable_steady_tick(Duration::from_millis(80));
        spinner.set_message("Parsing subtitles...");

        let mut media_bar: Option<ProgressBar> = None;
        let mut audio_bar: Option<ProgressBar> = None;

        while let Some(ev) = rx.recv().await {
            match ev {
                MiningEvent::SubtitlesParsed { source, line_count } => {
                    spinner.set_message(format!(
                        "Parsed {line_count} subtitle lines from {source}; loading known words..."
                    ));
                }
                MiningEvent::SubtitlesSynced {
                    reference,
                    median_offset_ms,
                    split_count,
                } => {
                    spinner.suspend(|| {
                        println!(
                            "Synced subtitles via {reference} (median offset: {median_offset_ms:+} ms, {split_count} segment(s))"
                        );
                    });
                }
                MiningEvent::KnownWordsLoaded { count } => {
                    spinner.set_message(format!(
                        "Loaded {count} known words; filtering candidates..."
                    ));
                }
                MiningEvent::CandidatesFiltered {
                    total_lines,
                    candidate_count,
                    after_frequency_count,
                } => {
                    spinner.finish_and_clear();
                    println!(
                        "Filtered {total_lines} lines -> {candidate_count} i+1 candidates -> {after_frequency_count} after frequency filter"
                    );
                }
                MiningEvent::MediaProgress {
                    current,
                    total,
                    word,
                } => {
                    let bar = media_bar.get_or_insert_with(|| {
                        let pb = ProgressBar::new(total as u64);
                        pb.set_style(
                            ProgressStyle::with_template(
                                "{bar:30.green/black} {pos}/{len} Extracting media: {msg}",
                            )
                            .unwrap_or_else(|_| ProgressStyle::default_bar()),
                        );
                        pb
                    });
                    bar.set_position(current as u64);
                    bar.set_message(word);
                    if current >= total {
                        bar.finish_with_message("done");
                    }
                }
                MiningEvent::ExpressionAudioProgress {
                    current,
                    total,
                    word,
                    ..
                } => {
                    let bar = audio_bar.get_or_insert_with(|| {
                        let pb = ProgressBar::new(total as u64);
                        pb.set_style(
                            ProgressStyle::with_template(
                                "{bar:30.cyan/black} {pos}/{len} Fetching expression audio: {msg}",
                            )
                            .unwrap_or_else(|_| ProgressStyle::default_bar()),
                        );
                        pb
                    });
                    bar.set_position(current as u64);
                    bar.set_message(word);
                    if current >= total {
                        bar.finish_with_message("done");
                    }
                }
                MiningEvent::NotesUploaded {
                    count,
                    skipped_duplicates,
                } => {
                    println!(
                        "Uploaded {count} notes to Anki ({skipped_duplicates} skipped/duplicates)"
                    );
                }
                MiningEvent::Warning { message } => {
                    spinner.suspend(|| {
                        eprintln!("Warning: {message}");
                    });
                }
            }
        }

        spinner.finish_and_clear();
        if let Some(bar) = media_bar {
            bar.finish_and_clear();
        }
        if let Some(bar) = audio_bar {
            bar.finish_and_clear();
        }
    })
}

fn strip_html_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out
}

pub fn render_dry_run_table(cards: &[CardData]) -> String {
    if cards.is_empty() {
        return "No mining candidates found.".to_string();
    }

    let mut table = Table::new();
    table.set_content_arrangement(ContentArrangement::Dynamic);
    table.set_header(vec![
        "#",
        "Word",
        "Reading",
        "Freq",
        "Pitch",
        "Sentence (Highlighted)",
    ]);

    for (idx, card) in cards.iter().enumerate() {
        let freq = if card.frequency_rank.is_empty() {
            "-".to_string()
        } else {
            card.frequency_rank.clone()
        };
        let pitch_clean = strip_html_tags(&card.pitch_accent);
        let pitch = if pitch_clean.trim().is_empty() {
            "-".to_string()
        } else {
            pitch_clean
        };

        table.add_row(vec![
            (idx + 1).to_string(),
            card.expression.clone(),
            card.reading.clone(),
            freq,
            pitch,
            card.sentence_highlighted.clone(),
        ]);
    }

    table.to_string()
}

pub async fn download_sudachi_with_progress(variant: SudachiDictVariant) -> Result<PathBuf> {
    let pb = ProgressBar::new_spinner();
    pb.set_style(
        ProgressStyle::with_template("{spinner:.cyan} Downloading {msg}")
            .unwrap_or_else(|_| ProgressStyle::default_spinner()),
    );
    pb.enable_steady_tick(Duration::from_millis(80));
    pb.set_message(variant.filename().to_string());

    let mut bar_initialized = false;
    let path = download_sudachi_dict(variant, |p| {
        if let Some(total) = p.total_bytes
            && !bar_initialized
        {
            pb.set_length(total);
            pb.set_style(
                ProgressStyle::with_template(
                    "{bar:30.cyan/blue} {bytes}/{total_bytes} ({bytes_per_sec}, {eta}) {msg}",
                )
                .unwrap_or_else(|_| ProgressStyle::default_bar()),
            );
            bar_initialized = true;
        }
        pb.set_position(p.downloaded_bytes);
    })
    .await?;

    pb.finish_with_message("done");
    Ok(path)
}

pub async fn download_recommended_dicts_with_progress(
    mgr: &mut DictionaryManager,
    dicts: &[RecommendedDict],
    low_ram: bool,
) -> Result<Vec<InstalledDictionary>> {
    let total = dicts.len();
    let mut installed = Vec::new();
    let mut failures = 0usize;

    for (idx, &dict) in dicts.iter().enumerate() {
        let label = format!("[{}/{}] {}", idx + 1, total, dict.display_name());
        let pb = ProgressBar::new_spinner();
        pb.set_style(
            ProgressStyle::with_template("{spinner:.cyan} Downloading {msg}")
                .unwrap_or_else(|_| ProgressStyle::default_spinner()),
        );
        pb.enable_steady_tick(Duration::from_millis(80));
        pb.set_message(label.clone());

        let mut bar_initialized = false;
        let res = download_and_import_recommended(mgr, dict, low_ram, |p| {
            if let Some(total_bytes) = p.total_bytes
                && !bar_initialized
            {
                pb.set_length(total_bytes);
                pb.set_style(
                    ProgressStyle::with_template(
                        "{bar:30.cyan/blue} {bytes}/{total_bytes} ({bytes_per_sec}, {eta}) {msg}",
                    )
                    .unwrap_or_else(|_| ProgressStyle::default_bar()),
                );
                bar_initialized = true;
            }
            pb.set_position(p.downloaded_bytes);
        })
        .await;

        match res {
            Ok(info) => {
                pb.finish_and_clear();
                println!(
                    "Imported '{}' (terms={}, freq={}, pitch={}, kanji={})",
                    info.title, info.terms, info.freq, info.pitch, info.kanji
                );
                installed.push(info);
            }
            Err(err) => {
                pb.finish_and_clear();
                eprintln!("Failed to download/import {}: {err:#}", dict.display_name());
                failures += 1;
            }
        }
    }

    if failures > 0 {
        anyhow::bail!("{failures} recommended dictionary download(s) failed");
    }
    Ok(installed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_dry_run_preview_table() {
        let card = CardData {
            expression: "食べる".into(),
            reading: "たべる".into(),
            sentence: "パンを食べる。".into(),
            sentence_highlighted: "パンを<b>食べる</b>。".into(),
            glossary_first: String::new(),
            glossary_all: String::new(),
            pitch_accent: "<span class=\"pitch-accent\">[2] (中高)</span>".into(),
            frequency_rank: "350".into(),
            sentence_audio: String::new(),
            picture: String::new(),
            source_filename: "ep01.mkv".into(),
            start_ms: 1000,
            end_ms: 2000,
            frequency_value: Some(350),
            ..Default::default()
        };

        let rendered = render_dry_run_table(&[card]);
        assert!(rendered.contains("食べる"));
        assert!(rendered.contains("たべる"));
        assert!(rendered.contains("350"));
        assert!(rendered.contains("[2] (中高)"));
        assert!(rendered.contains("パンを<b>食べる</b>。"));
    }
}
