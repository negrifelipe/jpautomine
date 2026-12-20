use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use tokio::sync::mpsc;

use crate::anki::{AnkiClient, AnkiNoteOptions, AnkiNotePayload};
use crate::audio::{fetch_expression_audio_batch, md5_hex};
use crate::card::{CardData, uses_expression_audio};
use crate::config::{Config, SubtitleSyncMode};
use crate::dictionary::frequency::{extract_frequency_rank, passes_frequency_threshold};
use crate::dictionary::{DictionaryLookup, DictionaryManager};
use crate::events::{EventEmitter, MiningEvent};
use crate::filter::{load_ignored_words, select_candidates_with_seen};
use crate::media::{MediaJob, extract_media_batch, sanitize_filename_stem};
use crate::subtitles::extract::extract_embedded_subtitles_with_config;
use crate::subtitles::parse_subtitle_file_with_config;
use crate::subtitles::sync::{apply_manual_offset, sync_subtitles};
use crate::tokenizer::{SudachiTokenizer, Tokenizer};

#[derive(Debug, Clone)]
pub struct MineRequest {
    pub video_path: Option<PathBuf>,
    pub subtitle_path: Option<PathBuf>,
    pub deck_override: Option<String>,
    pub dry_run: bool,
    pub sub_offset_ms: i64,
    pub sync_mode_override: Option<SubtitleSyncMode>,
    pub ref_sub_path: Option<PathBuf>,
    pub previously_seen_words: HashSet<String>,
    pub audio_stream_override: Option<usize>,
}

/// Records each candidate card's `lemma` and `expression` into `seen` so
/// subsequent episodes in a batch skip words already mined or previewed.
pub fn record_seen_words(seen: &mut HashSet<String>, cards: &[CardData]) {
    for card in cards {
        if !card.lemma.is_empty() {
            seen.insert(card.lemma.clone());
        }
        if !card.expression.is_empty() {
            seen.insert(card.expression.clone());
        }
    }
}

#[derive(Debug, Clone)]
pub struct MineSummary {
    pub source_name: String,
    pub subtitle_lines: usize,
    pub candidates: Vec<CardData>,
    pub notes_created: usize,
    pub notes_skipped: usize,
}

#[derive(Debug, Clone)]
pub struct AnalysisResult {
    pub source_name: String,
    pub source_stem: String,
    pub subtitle_lines: usize,
    pub candidates: Vec<CardData>,
}

#[derive(Debug, Clone, Copy)]
pub struct ExportResult {
    pub notes_created: usize,
    pub notes_skipped: usize,
}

pub async fn analyze_mining_candidates(
    config: &Config,
    req: &MineRequest,
    events: Option<mpsc::Sender<MiningEvent>>,
) -> Result<AnalysisResult> {
    let anki = AnkiClient::new(&config.anki.url);
    let tokenizer = SudachiTokenizer::from_config(config)?;
    let dict_mgr = DictionaryManager::open_default()?;
    let dict = dict_mgr.load_engine()?;
    analyze_mining_candidates_with_deps(config, req, &anki, &tokenizer, &dict, events).await
}

pub async fn export_cards_to_anki(
    config: &Config,
    cards: &mut [CardData],
    video_path: Option<&Path>,
    source_name: &str,
    source_stem: &str,
    deck_override: Option<&str>,
    audio_stream_override: Option<usize>,
    events: Option<mpsc::Sender<MiningEvent>>,
) -> Result<ExportResult> {
    let anki = AnkiClient::new(&config.anki.url);
    export_cards_to_anki_with_deps(
        config,
        cards,
        video_path,
        source_name,
        source_stem,
        deck_override,
        audio_stream_override,
        &anki,
        events,
    )
    .await
}

pub async fn run_mining_pipeline(
    config: &Config,
    req: &MineRequest,
    events: Option<mpsc::Sender<MiningEvent>>,
) -> Result<MineSummary> {
    let anki = AnkiClient::new(&config.anki.url);
    let tokenizer = SudachiTokenizer::from_config(config)?;
    let dict_mgr = DictionaryManager::open_default()?;
    let dict = dict_mgr.load_engine()?;
    run_mining_pipeline_with_deps(config, req, &anki, &tokenizer, &dict, events).await
}

pub async fn run_mining_pipeline_with_deps(
    config: &Config,
    req: &MineRequest,
    anki: &AnkiClient,
    tokenizer: &dyn Tokenizer,
    dict: &dyn DictionaryLookup,
    events: Option<mpsc::Sender<MiningEvent>>,
) -> Result<MineSummary> {
    let mut analysis =
        analyze_mining_candidates_with_deps(config, req, anki, tokenizer, dict, events.clone())
            .await?;

    if req.dry_run || analysis.candidates.is_empty() {
        return Ok(MineSummary {
            source_name: analysis.source_name,
            subtitle_lines: analysis.subtitle_lines,
            candidates: analysis.candidates,
            notes_created: 0,
            notes_skipped: 0,
        });
    }

    let exported = export_cards_to_anki_with_deps(
        config,
        &mut analysis.candidates,
        req.video_path.as_deref(),
        &analysis.source_name,
        &analysis.source_stem,
        req.deck_override.as_deref(),
        req.audio_stream_override,
        anki,
        events,
    )
    .await?;

    Ok(MineSummary {
        source_name: analysis.source_name,
        subtitle_lines: analysis.subtitle_lines,
        candidates: analysis.candidates,
        notes_created: exported.notes_created,
        notes_skipped: exported.notes_skipped,
    })
}

pub async fn analyze_mining_candidates_with_deps(
    config: &Config,
    req: &MineRequest,
    anki: &AnkiClient,
    tokenizer: &dyn Tokenizer,
    dict: &dyn DictionaryLookup,
    events: Option<mpsc::Sender<MiningEvent>>,
) -> Result<AnalysisResult> {
    let emitter = EventEmitter::new(events);

    let source_path = req
        .video_path
        .as_ref()
        .or(req.subtitle_path.as_ref())
        .context("neither video_path nor subtitle_path was provided")?;
    let source_name = source_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("unknown")
        .to_string();
    let source_stem = source_path
        .file_stem()
        .and_then(|n| n.to_str())
        .unwrap_or("episode")
        .to_string();

    let mut lines = match &req.subtitle_path {
        Some(sub_path) => parse_subtitle_file_with_config(sub_path, &config.subtitles)?,
        None => {
            let video_path = req
                .video_path
                .as_ref()
                .context("video_path required when subtitle_path is omitted")?;
            extract_embedded_subtitles_with_config(video_path, &config.subtitles).await?
        }
    };
    let subtitle_lines = lines.len();
    emitter
        .emit(MiningEvent::SubtitlesParsed {
            source: source_name.clone(),
            line_count: subtitle_lines,
        })
        .await;

    let effective_sync_mode = req.sync_mode_override.unwrap_or(config.subtitles.sync_mode);
    if effective_sync_mode != SubtitleSyncMode::Off
        && (req.subtitle_path.is_some() || req.ref_sub_path.is_some())
    {
        match sync_subtitles(
            &mut lines,
            req.video_path.as_deref(),
            req.ref_sub_path.as_deref(),
            effective_sync_mode,
            config.subtitles.sync_split_penalty,
            config.subtitles.sync_no_splits,
            req.audio_stream_override,
        )
        .await
        {
            Ok(Some(report)) => {
                emitter
                    .emit(MiningEvent::SubtitlesSynced {
                        reference: report.reference,
                        median_offset_ms: report.median_offset_ms,
                        split_count: report.split_count,
                    })
                    .await;
            }
            Ok(None) => {
                emitter
                    .warn("Auto-sync skipped: no reference track or video available.")
                    .await;
            }
            Err(err) => {
                emitter
                    .warn(format!(
                        "Auto-sync failed ({err:#}); continuing with original timestamps."
                    ))
                    .await;
            }
        }
    }

    if req.sub_offset_ms != 0 {
        apply_manual_offset(&mut lines, req.sub_offset_ms);
    }

    let target_deck = req
        .deck_override
        .clone()
        .unwrap_or_else(|| config.anki.target_deck.clone());

    let decks_to_query = if config.anki.known_decks.is_empty() {
        vec![target_deck.clone()]
    } else {
        config.anki.known_decks.clone()
    };

    let known_words = match anki
        .collect_known_words_with_options(
            &decks_to_query,
            &config.anki.known_word_fields,
            config.anki.ignore_new_cards,
        )
        .await
    {
        Ok(set) => set,
        Err(err) if req.dry_run => {
            emitter
                .warn(format!(
                    "AnkiConnect unavailable during --dry-run ({err}); treating all words as unknown"
                ))
                .await;
            HashSet::new()
        }
        Err(err) => return Err(err),
    };

    emitter
        .emit(MiningEvent::KnownWordsLoaded {
            count: known_words.len(),
        })
        .await;

    let ignored_path = config.ignored_words_path()?;
    let ignored_words = load_ignored_words(&ignored_path)?;

    let candidates = select_candidates_with_seen(
        &lines,
        tokenizer,
        &known_words,
        &ignored_words,
        &req.previously_seen_words,
        &config.filters,
    )?;

    if !dict.has_frequency_dicts() && config.filters.max_frequency_rank.is_some() {
        emitter
            .warn("no frequency dictionary loaded; skipping max_frequency_rank filter")
            .await;
    }

    let mut cards = Vec::new();
    let mut seen_expressions_in_episode: HashSet<String> = HashSet::new();
    for cand in &candidates {
        let entry = dict.lookup(
            &cand.target_token.lemma,
            Some(&cand.target_token.reading_hiragana),
        )?;
        let freq_rank = entry
            .as_ref()
            .and_then(|e| extract_frequency_rank(e, config.filters.frequency_dictionary.as_deref()));

        if !passes_frequency_threshold(
            freq_rank,
            config.filters.max_frequency_rank,
            dict.has_frequency_dicts(),
        ) {
            continue;
        }

        let card = CardData::from_lookup(cand, entry.as_ref(), freq_rank, &source_name);
        if req.previously_seen_words.contains(&card.expression)
            || seen_expressions_in_episode.contains(&card.expression)
        {
            continue;
        }
        seen_expressions_in_episode.insert(card.expression.clone());
        cards.push(card);
    }

    emitter
        .emit(MiningEvent::CandidatesFiltered {
            total_lines: subtitle_lines,
            candidate_count: candidates.len(),
            after_frequency_count: cards.len(),
        })
        .await;

    Ok(AnalysisResult {
        source_name,
        source_stem,
        subtitle_lines,
        candidates: cards,
    })
}

#[allow(clippy::too_many_arguments)]
pub async fn export_cards_to_anki_with_deps(
    config: &Config,
    cards: &mut [CardData],
    video_path: Option<&Path>,
    source_name: &str,
    source_stem: &str,
    deck_override: Option<&str>,
    audio_stream_override: Option<usize>,
    anki: &AnkiClient,
    events: Option<mpsc::Sender<MiningEvent>>,
) -> Result<ExportResult> {
    let emitter = EventEmitter::new(events);
    if cards.is_empty() {
        return Ok(ExportResult {
            notes_created: 0,
            notes_skipped: 0,
        });
    }

    let target_deck = deck_override
        .map(str::to_string)
        .unwrap_or_else(|| config.anki.target_deck.clone());

    // Fail fast before running FFmpeg if target deck or [field_mapping] is invalid.
    anki.validate_deck_exists(&target_deck).await?;
    anki.validate_field_mapping(&config.anki.note_type, &config.field_mapping)
        .await?;

    if let Some(video_path) = video_path {
        let temp_dir = tempfile::tempdir().context("failed to create temp dir for media")?;
        let jobs: Vec<MediaJob> = cards
            .iter()
            .enumerate()
            .map(|(id, c)| MediaJob {
                id,
                word: c.expression.clone(),
                start_ms: c.start_ms,
                end_ms: c.end_ms,
            })
            .collect();

        let outputs = extract_media_batch(
            video_path,
            source_stem,
            &jobs,
            &config.media,
            temp_dir.path(),
            &emitter,
            audio_stream_override,
        )
        .await?;

        for out in outputs {
            if let Some(card) = cards.get_mut(out.id) {
                if let (Some(path), Some(fname)) = (&out.audio_path, &out.audio_filename) {
                    let bytes = std::fs::read(path)
                        .with_context(|| format!("failed to read audio {}", path.display()))?;
                    anki.store_media_file(fname, &bytes).await?;
                    card.set_audio_filename(fname);
                }
                if let (Some(path), Some(fname)) = (&out.picture_path, &out.picture_filename) {
                    let bytes = std::fs::read(path)
                        .with_context(|| format!("failed to read picture {}", path.display()))?;
                    anki.store_media_file(fname, &bytes).await?;
                    card.set_picture_filename(fname);
                }
            }
        }
    }

    if config.audio.enabled
        && uses_expression_audio(&config.field_mapping)
        && config.audio.sources.iter().any(|s| s.enabled)
    {
        let audio_jobs: Vec<(usize, String, String)> = cards
            .iter()
            .enumerate()
            .map(|(id, c)| (id, c.expression.clone(), c.reading.clone()))
            .collect();
        let fetched_list =
            fetch_expression_audio_batch(&audio_jobs, &config.audio, &emitter).await;
        for (id, fetched) in fetched_list {
            if let Some(card) = cards.get_mut(id) {
                if let Some(audio) = fetched {
                    let hash = &md5_hex(
                        format!("{}_{}", card.expression, card.reading).as_bytes(),
                    )[..8];
                    let fname = format!("jpautomine_word_{hash}.{}", audio.extension).to_lowercase();
                    anki.store_media_file(&fname, &audio.bytes).await?;
                    card.set_expression_audio_filename(&fname);
                } else {
                    emitter
                        .warn(format!("No expression audio found for '{}'", card.expression))
                        .await;
                }
            }
        }
    }

    let mut tags = config.anki.tags.clone();
    tags.push(format!("jpautomine::{}", sanitize_filename_stem(source_name)));

    let payloads: Vec<AnkiNotePayload> = cards
        .iter()
        .map(|card| AnkiNotePayload {
            deck_name: target_deck.clone(),
            model_name: config.anki.note_type.clone(),
            fields: card.resolve_anki_fields_with_options(&config.field_mapping, &config.glossary),
            options: AnkiNoteOptions {
                allow_duplicate: config.anki.allow_duplicate,
            },
            tags: tags.clone(),
        })
        .collect();

    let results = anki.add_notes(&payloads).await?;
    let notes_created = results.iter().filter(|r| r.is_some()).count();
    let notes_skipped = results.len().saturating_sub(notes_created);

    emitter
        .emit(MiningEvent::NotesUploaded {
            count: notes_created,
            skipped_duplicates: notes_skipped,
        })
        .await;

    Ok(ExportResult {
        notes_created,
        notes_skipped,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dictionary::{DictionaryEntry, GlossaryItem};
    use crate::tokenizer::Token;
    use serde_json::{Value, json};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    struct StubTokenizer;
    impl Tokenizer for StubTokenizer {
        fn tokenize(&self, _text: &str) -> Result<Vec<Token>> {
            Ok(vec![Token {
                surface: "猫".into(),
                lemma: "猫".into(),
                normalized_form: "猫".into(),
                reading_katakana: "ネコ".into(),
                reading_hiragana: "ねこ".into(),
                pos: vec!["名詞".into()],
                char_start: 0,
                char_end: 1,
                byte_start: 0,
                byte_end: 3,
            }])
        }
    }

    struct StubDict;
    impl DictionaryLookup for StubDict {
        fn lookup(&self, lemma: &str, _reading: Option<&str>) -> Result<Option<DictionaryEntry>> {
            Ok(Some(DictionaryEntry {
                expression: lemma.into(),
                reading: "ねこ".into(),
                score: 10,
                glossaries: vec![GlossaryItem {
                    dict_name: "JMdict".into(),
                    raw_glossary: r#"["cat"]"#.into(),
                    definition_tags: String::new(),
                    term_tags: String::new(),
                }],
                frequencies: vec![],
                pitches: vec![],
            }))
        }

        fn has_frequency_dicts(&self) -> bool {
            false
        }
    }

    async fn spawn_mock_anki<F>(handler: F) -> String
    where
        F: Fn(&str, &Value) -> Value + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = vec![0u8; 65536];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                if n == 0 {
                    continue;
                }
                let req_str = String::from_utf8_lossy(&buf[..n]);
                let body_str = req_str.split("\r\n\r\n").nth(1).unwrap_or("{}");
                let req_json: Value = serde_json::from_str(body_str).unwrap_or(json!({}));
                let action = req_json["action"].as_str().unwrap_or("");
                let resp_body = handler(action, &req_json["params"]).to_string();
                let http_resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    resp_body.len(),
                    resp_body
                );
                let _ = socket.write_all(http_resp.as_bytes()).await;
            }
        });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn dry_run_returns_candidates_without_uploading() {
        let dir = tempfile::tempdir().unwrap();
        let sub_path = dir.path().join("ep01.srt");
        std::fs::write(&sub_path, "1\n00:00:01,000 --> 00:00:03,000\n猫がいる。\n").unwrap();

        let cfg = Config::default();
        let anki = AnkiClient::new("http://127.0.0.1:1"); // unreachable
        let req = MineRequest {
            video_path: None,
            subtitle_path: Some(sub_path),
            deck_override: None,
            dry_run: true,
            sub_offset_ms: 0,
            sync_mode_override: None,
            ref_sub_path: None,
            previously_seen_words: HashSet::new(),
            audio_stream_override: None,
        };

        let summary = run_mining_pipeline_with_deps(
            &cfg,
            &req,
            &anki,
            &StubTokenizer,
            &StubDict,
            None,
        )
        .await
        .unwrap();

        assert_eq!(summary.candidates.len(), 1);
        assert_eq!(summary.candidates[0].expression, "猫");
        assert_eq!(summary.notes_created, 0);
    }

    #[tokio::test]
    async fn live_pipeline_validates_fields_and_uploads_notes() {
        let dir = tempfile::tempdir().unwrap();
        let sub_path = dir.path().join("ep01.srt");
        std::fs::write(&sub_path, "1\n00:00:01,000 --> 00:00:03,000\n猫がいる。\n").unwrap();

        let url = spawn_mock_anki(|action, _params| match action {
            "deckNames" => json!({"result": ["Japanese::Mining"], "error": null}),
            "findNotes" => json!({"result": [], "error": null}),
            "modelFieldNames" => json!({
                "result": ["Expression", "Reading", "Sentence", "MainDefinition", "Glossary", "PitchPosition", "FreqSort", "SentenceAudio", "Picture", "MiscInfo"],
                "error": null
            }),
            "addNotes" => json!({"result": [123456], "error": null}),
            _ => json!({"result": null, "error": "unexpected"}),
        })
        .await;

        let mut cfg = Config::default();
        cfg.anki.url = url;
        let anki = AnkiClient::new(&cfg.anki.url);
        let req = MineRequest {
            video_path: None,
            subtitle_path: Some(sub_path),
            deck_override: None,
            dry_run: false,
            sub_offset_ms: 0,
            sync_mode_override: None,
            ref_sub_path: None,
            previously_seen_words: HashSet::new(),
            audio_stream_override: None,
        };

        let summary = run_mining_pipeline_with_deps(
            &cfg,
            &req,
            &anki,
            &StubTokenizer,
            &StubDict,
            None,
        )
        .await
        .unwrap();

        assert_eq!(summary.notes_created, 1);
        assert_eq!(summary.notes_skipped, 0);
    }

    #[tokio::test]
    async fn batch_analysis_deduplicates_words_across_episodes_keeping_first() {
        let dir = tempfile::tempdir().unwrap();
        let ep1_path = dir.path().join("ep01.srt");
        let ep2_path = dir.path().join("ep02.srt");
        std::fs::write(&ep1_path, "1\n00:00:01,000 --> 00:00:03,000\n猫がいる。\n").unwrap();
        std::fs::write(
            &ep2_path,
            "1\n00:00:01,000 --> 00:00:03,000\n猫がいる。\n\n2\n00:00:04,000 --> 00:00:06,000\n犬が走る。\n",
        )
        .unwrap();

        struct TwoWordTokenizer;
        impl Tokenizer for TwoWordTokenizer {
            fn tokenize(&self, text: &str) -> Result<Vec<Token>> {
                if text.contains('猫') {
                    Ok(vec![Token {
                        surface: "猫".into(),
                        lemma: "猫".into(),
                        normalized_form: "猫".into(),
                        reading_katakana: "ネコ".into(),
                        reading_hiragana: "ねこ".into(),
                        pos: vec!["名詞".into(), "普通名詞".into()],
                        byte_start: 0,
                        byte_end: "猫".len(),
                        char_start: 0,
                        char_end: 1,
                    }])
                } else if text.contains('犬') {
                    Ok(vec![Token {
                        surface: "犬".into(),
                        lemma: "犬".into(),
                        normalized_form: "犬".into(),
                        reading_katakana: "イヌ".into(),
                        reading_hiragana: "いぬ".into(),
                        pos: vec!["名詞".into(), "普通名詞".into()],
                        byte_start: 0,
                        byte_end: "犬".len(),
                        char_start: 0,
                        char_end: 1,
                    }])
                } else {
                    Ok(vec![])
                }
            }
        }

        let cfg = Config::default();
        let anki = AnkiClient::new("http://127.0.0.1:1");
        let mut seen = HashSet::new();

        let req1 = MineRequest {
            video_path: None,
            subtitle_path: Some(ep1_path),
            deck_override: None,
            dry_run: true,
            sub_offset_ms: 0,
            sync_mode_override: None,
            ref_sub_path: None,
            previously_seen_words: seen.clone(),
            audio_stream_override: None,
        };
        let ep1 = analyze_mining_candidates_with_deps(
            &cfg,
            &req1,
            &anki,
            &TwoWordTokenizer,
            &StubDict,
            None,
        )
        .await
        .unwrap();
        assert_eq!(ep1.candidates.len(), 1);
        assert_eq!(ep1.candidates[0].expression, "猫");
        assert_eq!(ep1.candidates[0].source_filename, "ep01.srt");

        record_seen_words(&mut seen, &ep1.candidates);

        let req2 = MineRequest {
            video_path: None,
            subtitle_path: Some(ep2_path),
            deck_override: None,
            dry_run: true,
            sub_offset_ms: 0,
            sync_mode_override: None,
            ref_sub_path: None,
            previously_seen_words: seen.clone(),
            audio_stream_override: None,
        };
        let ep2 = analyze_mining_candidates_with_deps(
            &cfg,
            &req2,
            &anki,
            &TwoWordTokenizer,
            &StubDict,
            None,
        )
        .await
        .unwrap();
        assert_eq!(ep2.candidates.len(), 1);
        assert_eq!(ep2.candidates[0].expression, "犬");
        assert_eq!(ep2.candidates[0].source_filename, "ep02.srt");
    }
}
