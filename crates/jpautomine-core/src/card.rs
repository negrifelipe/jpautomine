use std::collections::BTreeMap;
use std::sync::LazyLock;

use regex::Regex;

use crate::config::GlossaryConfig;
use crate::dictionary::structured_content::{
    glossary_json_to_html, glossary_json_to_html_with_compact, glossary_json_to_plain_items,
};
use crate::dictionary::{
    DictionaryEntry, FrequencyInfo, GlossaryItem, InstalledDictionary, PitchInfo,
};
use crate::filter::MiningCandidate;
use crate::tokenizer::filter::escape_html;

pub const VALID_CARD_DATA_KEYS: &[&str] = &[
    "expression",
    "reading",
    "sentence",
    "sentence_highlighted",
    "glossary_first",
    "glossary_all",
    "pitch_accent",
    "frequency_rank",
    "sentence_audio",
    "expression_audio",
    "picture",
    "source_filename",
];

pub const YOMITAN_TERM_MARKERS: &[&str] = &[
    "audio",
    "clipboard-image",
    "clipboard-text",
    "cloze-body",
    "cloze-body-kana",
    "cloze-prefix",
    "cloze-suffix",
    "conjugation",
    "dictionary",
    "dictionary-alias",
    "document-title",
    "expression",
    "frequencies",
    "frequency-average-occurrence",
    "frequency-average-rank",
    "frequency-harmonic-occurrence",
    "frequency-harmonic-rank",
    "furigana",
    "furigana-plain",
    "glossary",
    "glossary-brief",
    "glossary-first",
    "glossary-first-brief",
    "glossary-first-no-dictionary",
    "glossary-no-dictionary",
    "glossary-plain",
    "glossary-plain-no-dictionary",
    "part-of-speech",
    "phonetic-transcriptions",
    "pitch-accent-categories",
    "pitch-accent-graphs",
    "pitch-accent-graphs-jj",
    "pitch-accent-positions",
    "pitch-accents",
    "popup-selection-text",
    "reading",
    "screenshot",
    "search-query",
    "sentence",
    "sentence-furigana",
    "sentence-furigana-plain",
    "sentence-highlighted",
    "tags",
    "url",
    "url-plain",
];

static MARKER_BRACE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\{([\p{L}\p{N}_-]+)\}").unwrap());

/// Converts a dictionary title to Yomitan's kebab-case marker slug.
pub fn dict_kebab_case(name: &str) -> String {
    let mut raw = String::with_capacity(name.len());
    for c in name.chars() {
        if c.is_whitespace() || c == '_' || c == '\u{3000}' {
            raw.push('-');
        } else if c.is_alphabetic() || c.is_numeric() || c == '-' {
            raw.push(c);
        }
    }
    let mut collapsed = String::with_capacity(raw.len());
    let mut prev_dash = false;
    for c in raw.chars() {
        if c == '-' {
            if !prev_dash && !collapsed.is_empty() {
                collapsed.push('-');
            }
            prev_dash = true;
        } else {
            prev_dash = false;
            collapsed.extend(c.to_lowercase());
        }
    }
    collapsed.trim_matches('-').to_string()
}

/// Returns `true` if `marker` is a valid `CardData` key, standard Yomitan term marker,
/// or dynamic `single-glossary-*` / `single-frequency-*` marker.
pub fn is_valid_marker_name(marker: &str) -> bool {
    if VALID_CARD_DATA_KEYS.contains(&marker) || YOMITAN_TERM_MARKERS.contains(&marker) {
        return true;
    }
    if let Some(rest) = marker.strip_prefix("single-glossary-") {
        let slug = rest
            .strip_suffix("-plain-no-dictionary")
            .or_else(|| rest.strip_suffix("-no-dictionary"))
            .or_else(|| rest.strip_suffix("-brief"))
            .or_else(|| rest.strip_suffix("-plain"))
            .unwrap_or(rest);
        return !slug.is_empty();
    }
    if let Some(slug) = marker.strip_prefix("single-frequency-number-") {
        return !slug.is_empty();
    }
    if let Some(slug) = marker.strip_prefix("single-frequency-") {
        return !slug.is_empty();
    }
    false
}

/// Validates a `[field_mapping]` value (either a `{marker}` template, a bare marker/key,
/// or a static literal string such as `"x"`).
pub fn is_valid_field_mapping_value(template: &str) -> bool {
    let trimmed = template.trim();
    if trimmed.is_empty() {
        return true;
    }
    if trimmed.contains('{') || trimmed.contains('}') {
        let mut matched_any = false;
        let stripped = MARKER_BRACE_RE.replace_all(trimmed, |caps: &regex::Captures| {
            matched_any = true;
            if is_valid_marker_name(&caps[1]) {
                ""
            } else {
                "__INVALID__"
            }
        });
        return matched_any
            && !stripped.contains('{')
            && !stripped.contains('}')
            && !stripped.contains("__INVALID__");
    }
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkerGroup {
    Standard,
    Glossary,
    SingleGlossary,
    Frequency,
    PitchAccent,
    SentenceCloze,
    MediaSource,
}

impl MarkerGroup {
    pub fn label(self) -> &'static str {
        match self {
            MarkerGroup::Standard => "Standard",
            MarkerGroup::Glossary => "Glossary",
            MarkerGroup::SingleGlossary => "Single-Dictionary Glossary",
            MarkerGroup::Frequency => "Frequency",
            MarkerGroup::PitchAccent => "Pitch Accent",
            MarkerGroup::SentenceCloze => "Sentence & Cloze",
            MarkerGroup::MediaSource => "Media & Source",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkerOption {
    pub token: String,
    pub group: MarkerGroup,
    pub description: String,
}

/// Returns all standard Yomitan markers plus dynamic per-dictionary markers
/// for the user's installed dictionaries.
pub fn available_field_markers(dicts: &[InstalledDictionary]) -> Vec<MarkerOption> {
    let mut out = vec![
        MarkerOption { token: "expression".into(), group: MarkerGroup::Standard, description: "Dictionary headword".into() },
        MarkerOption { token: "reading".into(), group: MarkerGroup::Standard, description: "Kana reading".into() },
        MarkerOption { token: "furigana".into(), group: MarkerGroup::Standard, description: "HTML <ruby> furigana".into() },
        MarkerOption { token: "furigana-plain".into(), group: MarkerGroup::Standard, description: "Bracketed furigana: 食べる[たべる]".into() },
        MarkerOption { token: "part-of-speech".into(), group: MarkerGroup::Standard, description: "Part of speech".into() },
        MarkerOption { token: "tags".into(), group: MarkerGroup::Standard, description: "Definition & term tags".into() },
        MarkerOption { token: "dictionary".into(), group: MarkerGroup::Standard, description: "Primary dictionary name".into() },
        MarkerOption { token: "search-query".into(), group: MarkerGroup::Standard, description: "Matched lemma".into() },

        MarkerOption { token: "glossary".into(), group: MarkerGroup::Glossary, description: "All glossaries (Yomitan HTML)".into() },
        MarkerOption { token: "glossary-brief".into(), group: MarkerGroup::Glossary, description: "All glossaries without tags/dict name".into() },
        MarkerOption { token: "glossary-no-dictionary".into(), group: MarkerGroup::Glossary, description: "All glossaries without dict name".into() },
        MarkerOption { token: "glossary-plain".into(), group: MarkerGroup::Glossary, description: "All glossaries as plain text".into() },
        MarkerOption { token: "glossary-first".into(), group: MarkerGroup::Glossary, description: "First dictionary glossary".into() },
        MarkerOption { token: "glossary-first-brief".into(), group: MarkerGroup::Glossary, description: "First glossary without tags/dict name".into() },
        MarkerOption { token: "glossary-first-no-dictionary".into(), group: MarkerGroup::Glossary, description: "First glossary without dict name".into() },
        MarkerOption { token: "glossary_all".into(), group: MarkerGroup::Glossary, description: "Legacy: all glossaries wrapped in .dict-entry".into() },
        MarkerOption { token: "glossary_first".into(), group: MarkerGroup::Glossary, description: "Legacy: first glossary HTML".into() },

        MarkerOption { token: "frequencies".into(), group: MarkerGroup::Frequency, description: "HTML list of all frequencies".into() },
        MarkerOption { token: "frequency_rank".into(), group: MarkerGroup::Frequency, description: "Best numeric frequency rank".into() },
        MarkerOption { token: "frequency-harmonic-rank".into(), group: MarkerGroup::Frequency, description: "Harmonic mean frequency rank".into() },
        MarkerOption { token: "frequency-average-rank".into(), group: MarkerGroup::Frequency, description: "Average frequency rank".into() },

        MarkerOption { token: "pitch-accents".into(), group: MarkerGroup::PitchAccent, description: "Formatted pitch accent(s)".into() },
        MarkerOption { token: "pitch-accent-positions".into(), group: MarkerGroup::PitchAccent, description: "Pitch accent downstep number [N]".into() },
        MarkerOption { token: "pitch-accent-categories".into(), group: MarkerGroup::PitchAccent, description: "heiban, atamadaka, nakadaka".into() },
        MarkerOption { token: "pitch-accent-graphs".into(), group: MarkerGroup::PitchAccent, description: "Inline SVG pitch contour graph".into() },
        MarkerOption { token: "pitch_accent".into(), group: MarkerGroup::PitchAccent, description: "Legacy: formatted pitch accent".into() },

        MarkerOption { token: "sentence_highlighted".into(), group: MarkerGroup::SentenceCloze, description: "Sentence with <b>target</b>".into() },
        MarkerOption { token: "sentence".into(), group: MarkerGroup::SentenceCloze, description: "Plain sentence".into() },
        MarkerOption { token: "cloze-prefix".into(), group: MarkerGroup::SentenceCloze, description: "Text before target word".into() },
        MarkerOption { token: "cloze-body".into(), group: MarkerGroup::SentenceCloze, description: "Target word surface in sentence".into() },
        MarkerOption { token: "cloze-body-kana".into(), group: MarkerGroup::SentenceCloze, description: "Target word kana reading".into() },
        MarkerOption { token: "cloze-suffix".into(), group: MarkerGroup::SentenceCloze, description: "Text after target word".into() },

        MarkerOption { token: "audio".into(), group: MarkerGroup::MediaSource, description: "Expression pronunciation audio ([sound:...])".into() },
        MarkerOption { token: "sentence_audio".into(), group: MarkerGroup::MediaSource, description: "Sentence audio clip from video ([sound:...])".into() },
        MarkerOption { token: "picture".into(), group: MarkerGroup::MediaSource, description: "Anki <img> screenshot tag".into() },
        MarkerOption { token: "source_filename".into(), group: MarkerGroup::MediaSource, description: "Source video/subtitle filename".into() },
    ];

    for d in dicts.iter().filter(|d| d.enabled) {
        let slug = dict_kebab_case(&d.title);
        if slug.is_empty() {
            continue;
        }
        if d.terms > 0 {
            out.push(MarkerOption {
                token: format!("single-glossary-{slug}-brief"),
                group: MarkerGroup::SingleGlossary,
                description: format!("{} (brief, no tags)", d.title),
            });
            out.push(MarkerOption {
                token: format!("single-glossary-{slug}"),
                group: MarkerGroup::SingleGlossary,
                description: format!("{} (full)", d.title),
            });
            out.push(MarkerOption {
                token: format!("single-glossary-{slug}-no-dictionary"),
                group: MarkerGroup::SingleGlossary,
                description: format!("{} (no dict tag)", d.title),
            });
            out.push(MarkerOption {
                token: format!("single-glossary-{slug}-plain"),
                group: MarkerGroup::SingleGlossary,
                description: format!("{} (plain text)", d.title),
            });
        }
        if d.freq > 0 {
            out.push(MarkerOption {
                token: format!("single-frequency-number-{slug}"),
                group: MarkerGroup::Frequency,
                description: format!("{} numeric rank", d.title),
            });
            out.push(MarkerOption {
                token: format!("single-frequency-{slug}"),
                group: MarkerGroup::Frequency,
                description: format!("{} HTML list", d.title),
            });
        }
    }

    out
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CardData {
    pub expression: String,
    pub reading: String,
    pub sentence: String,
    pub sentence_highlighted: String,
    pub glossary_first: String,
    pub glossary_all: String,
    pub pitch_accent: String,
    pub frequency_rank: String,
    pub sentence_audio: String,
    pub expression_audio: String,
    pub picture: String,
    pub source_filename: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub frequency_value: Option<u32>,
    pub cloze_prefix: String,
    pub cloze_body: String,
    pub cloze_body_kana: String,
    pub cloze_suffix: String,
    pub glossaries: Vec<GlossaryItem>,
    pub frequencies: Vec<FrequencyInfo>,
    pub pitches: Vec<PitchInfo>,
    pub pos_tags: Vec<String>,
    pub lemma: String,
}

impl CardData {
    pub fn from_lookup(
        candidate: &MiningCandidate,
        entry: Option<&DictionaryEntry>,
        freq_rank: Option<u32>,
        source_filename: &str,
    ) -> Self {
        let expression = entry
            .map(|e| e.expression.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| candidate.target_token.lemma.clone());

        let reading = entry
            .map(|e| e.reading.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| candidate.target_token.reading_hiragana.clone());

        let (glossary_first, glossary_all) = match entry {
            Some(e) if !e.glossaries.is_empty() => {
                let first = glossary_json_to_html(&e.glossaries[0].raw_glossary);
                let mut all = String::new();
                for g in &e.glossaries {
                    let body = glossary_json_to_html(&g.raw_glossary);
                    all.push_str(&format!(
                        "<div class=\"dict-entry\" data-dict=\"{}\"><div class=\"dict-name\">{}</div><div class=\"dict-glossary\">{}</div></div>",
                        escape_html(&g.dict_name),
                        escape_html(&g.dict_name),
                        body
                    ));
                }
                (first, all)
            }
            _ => (String::new(), String::new()),
        };

        let pitch_accent = entry
            .map(|e| format_pitches(&e.pitches))
            .unwrap_or_default();

        let (cloze_prefix, cloze_body, cloze_suffix) = split_cloze(
            &candidate.line.text,
            candidate.target_token.byte_start,
            candidate.target_token.byte_end,
            &candidate.target_token.surface,
        );

        Self {
            expression,
            reading,
            sentence: candidate.line.text.clone(),
            sentence_highlighted: candidate.sentence_highlighted.clone(),
            glossary_first,
            glossary_all,
            pitch_accent,
            frequency_rank: freq_rank.map(|r| r.to_string()).unwrap_or_default(),
            sentence_audio: String::new(),
            expression_audio: String::new(),
            picture: String::new(),
            source_filename: source_filename.to_string(),
            start_ms: candidate.line.start_ms,
            end_ms: candidate.line.end_ms,
            frequency_value: freq_rank,
            cloze_prefix,
            cloze_body,
            cloze_body_kana: candidate.target_token.reading_hiragana.clone(),
            cloze_suffix,
            glossaries: entry.map(|e| e.glossaries.clone()).unwrap_or_default(),
            frequencies: entry.map(|e| e.frequencies.clone()).unwrap_or_default(),
            pitches: entry.map(|e| e.pitches.clone()).unwrap_or_default(),
            pos_tags: candidate.target_token.pos.clone(),
            lemma: candidate.target_token.lemma.clone(),
        }
    }

    pub fn set_audio_filename(&mut self, filename: &str) {
        self.sentence_audio = format!("[sound:{}]", filename.to_lowercase());
    }

    pub fn set_expression_audio_filename(&mut self, filename: &str) {
        self.expression_audio = format!("[sound:{}]", filename.to_lowercase());
    }

    pub fn set_picture_filename(&mut self, filename: &str) {
        self.picture = format!("<img src=\"{}\">", escape_html(&filename.to_lowercase()));
    }

    pub fn to_field_map(&self) -> BTreeMap<&'static str, String> {
        let mut map = BTreeMap::new();
        map.insert("expression", self.expression.clone());
        map.insert("reading", self.reading.clone());
        map.insert("sentence", self.sentence.clone());
        map.insert("sentence_highlighted", self.sentence_highlighted.clone());
        map.insert("glossary_first", self.glossary_first.clone());
        map.insert("glossary_all", self.glossary_all.clone());
        map.insert("pitch_accent", self.pitch_accent.clone());
        map.insert("frequency_rank", self.frequency_rank.clone());
        map.insert("sentence_audio", self.sentence_audio.clone());
        map.insert("expression_audio", self.expression_audio.clone());
        map.insert("picture", self.picture.clone());
        map.insert("source_filename", self.source_filename.clone());
        map
    }

    /// Resolves any `CardData` key or Yomitan marker name.
    pub fn resolve_marker(&self, marker: &str, opts: &GlossaryConfig) -> Option<String> {
        // 1. Dynamic single-glossary-* markers
        if let Some(rest) = marker.strip_prefix("single-glossary-") {
            if let Some(slug) = rest.strip_suffix("-plain-no-dictionary") {
                return Some(render_yomitan_glossaries_plain(
                    &self.glossaries,
                    true,
                    Some(slug),
                ));
            }
            if let Some(slug) = rest.strip_suffix("-no-dictionary") {
                return Some(render_yomitan_glossaries(
                    &self.glossaries,
                    opts,
                    false,
                    true,
                    false,
                    Some(slug),
                ));
            }
            if let Some(slug) = rest.strip_suffix("-brief") {
                return Some(render_yomitan_glossaries(
                    &self.glossaries,
                    opts,
                    true,
                    false,
                    false,
                    Some(slug),
                ));
            }
            if let Some(slug) = rest.strip_suffix("-plain") {
                return Some(render_yomitan_glossaries_plain(
                    &self.glossaries,
                    false,
                    Some(slug),
                ));
            }
            return Some(render_yomitan_glossaries(
                &self.glossaries,
                opts,
                false,
                false,
                false,
                Some(rest),
            ));
        }

        // 2. Dynamic single-frequency-number-* and single-frequency-* markers
        if let Some(slug) = marker.strip_prefix("single-frequency-number-") {
            return Some(render_single_frequency_number(&self.frequencies, slug));
        }
        if let Some(slug) = marker.strip_prefix("single-frequency-") {
            return Some(render_single_frequency_list(&self.frequencies, slug));
        }

        // 3. Standard CardData + Yomitan term markers
        let val = match marker {
            "expression" | "popup-selection-text" => self.expression.clone(),
            "reading" => self.reading.clone(),
            "furigana" => format_furigana(&self.expression, &self.reading, false),
            "furigana-plain" => format_furigana(&self.expression, &self.reading, true),
            "sentence" | "sentence-furigana" | "sentence-furigana-plain" => self.sentence.clone(),
            "sentence_highlighted" => self.sentence_highlighted.clone(),
            "cloze-prefix" => self.cloze_prefix.clone(),
            "cloze-body" => self.cloze_body.clone(),
            "cloze-body-kana" => self.cloze_body_kana.clone(),
            "cloze-suffix" => self.cloze_suffix.clone(),
            "glossary" => {
                render_yomitan_glossaries(&self.glossaries, opts, false, false, false, None)
            }
            "glossary-brief" => {
                render_yomitan_glossaries(&self.glossaries, opts, true, false, false, None)
            }
            "glossary-no-dictionary" => {
                render_yomitan_glossaries(&self.glossaries, opts, false, true, false, None)
            }
            "glossary-plain" => render_yomitan_glossaries_plain(&self.glossaries, false, None),
            "glossary-plain-no-dictionary" => {
                render_yomitan_glossaries_plain(&self.glossaries, true, None)
            }
            "glossary-first" => {
                render_yomitan_glossaries(&self.glossaries, opts, false, false, true, None)
            }
            "glossary-first-brief" => {
                render_yomitan_glossaries(&self.glossaries, opts, true, false, true, None)
            }
            "glossary-first-no-dictionary" => {
                render_yomitan_glossaries(&self.glossaries, opts, false, true, true, None)
            }
            "glossary_first" => {
                if opts.compact_glossaries && !self.glossaries.is_empty() {
                    render_yomitan_glossaries(&self.glossaries, opts, false, false, true, None)
                } else {
                    self.glossary_first.clone()
                }
            }
            "glossary_all" => {
                if opts.compact_glossaries && !self.glossaries.is_empty() {
                    render_yomitan_glossaries(&self.glossaries, opts, false, false, false, None)
                } else {
                    self.glossary_all.clone()
                }
            }
            "dictionary" | "dictionary-alias" => self
                .glossaries
                .first()
                .map(|g| g.dict_name.clone())
                .unwrap_or_default(),
            "pitch_accent" => self.pitch_accent.clone(),
            "pitch-accents" => render_pitch_accents(&self.pitches, &self.reading),
            "pitch-accent-positions" => render_pitch_positions(&self.pitches),
            "pitch-accent-categories" => render_pitch_categories(&self.pitches, &self.reading),
            "pitch-accent-graphs" | "pitch-accent-graphs-jj" => {
                render_pitch_graphs(&self.pitches, &self.reading)
            }
            "frequencies" => render_frequencies_list(&self.frequencies),
            "frequency_rank" => self.frequency_rank.clone(),
            "frequency-harmonic-rank" => render_harmonic_rank(&self.frequencies, self.frequency_value),
            "frequency-average-rank" => render_average_rank(&self.frequencies, self.frequency_value),
            "frequency-harmonic-occurrence" | "frequency-average-occurrence" => "0".to_string(),
            "audio" | "expression_audio" => self.expression_audio.clone(),
            "sentence_audio" | "sentence-audio" => self.sentence_audio.clone(),
            "picture" | "screenshot" => self.picture.clone(),
            "source_filename" | "document-title" => self.source_filename.clone(),
            "search-query" => {
                if self.lemma.is_empty() {
                    self.expression.clone()
                } else {
                    self.lemma.clone()
                }
            }
            "part-of-speech" => format_part_of_speech(&self.glossaries, &self.pos_tags),
            "tags" => collect_tags(&self.glossaries),
            "conjugation" | "phonetic-transcriptions" | "clipboard-image" | "clipboard-text"
            | "url" | "url-plain" => String::new(),
            _ => return None,
        };
        Some(val)
    }

    /// Renders either a bare marker name (`"single-glossary-jmdict-brief"`) or an
    /// inline Yomitan brace template (`"{expression} [{reading}]"`).
    pub fn render_field_value(&self, template: &str, opts: &GlossaryConfig) -> String {
        let trimmed = template.trim();
        if trimmed.is_empty() {
            return String::new();
        }
        if trimmed.contains('{') {
            return MARKER_BRACE_RE
                .replace_all(trimmed, |caps: &regex::Captures| {
                    self.resolve_marker(&caps[1], opts).unwrap_or_default()
                })
                .into_owned();
        }
        self.resolve_marker(trimmed, opts)
            .unwrap_or_else(|| trimmed.to_string())
    }

    pub fn resolve_anki_fields_with_options(
        &self,
        mapping: &BTreeMap<String, String>,
        opts: &GlossaryConfig,
    ) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        for (anki_field, template) in mapping {
            let trimmed = template.trim();
            if trimmed.is_empty() {
                continue;
            }
            out.insert(anki_field.clone(), self.render_field_value(trimmed, opts));
        }
        out
    }

    /// Resolves `mapping` (Anki field -> `CardData` key / Yomitan marker) using default options.
    pub fn resolve_anki_fields(
        &self,
        mapping: &BTreeMap<String, String>,
    ) -> BTreeMap<String, String> {
        self.resolve_anki_fields_with_options(mapping, &GlossaryConfig::default())
    }

    /// Generates a realistic sample `CardData` for live preview in the field mapping editor.
    pub fn sample_preview(dicts: &[InstalledDictionary]) -> Self {
        let term_name = dicts
            .iter()
            .find(|d| d.enabled && d.terms > 0)
            .map(|d| d.title.clone())
            .unwrap_or_else(|| "JMdict".to_string());
        let freq_name = dicts
            .iter()
            .find(|d| d.enabled && d.freq > 0)
            .map(|d| d.title.clone())
            .unwrap_or_else(|| "Jiten".to_string());
        let pitch_name = dicts
            .iter()
            .find(|d| d.enabled && d.pitch > 0)
            .map(|d| d.title.clone())
            .unwrap_or_else(|| "Kanjium".to_string());

        let cand = MiningCandidate {
            line: crate::subtitles::SubtitleLine {
                index: 0,
                start_ms: 1000,
                end_ms: 3000,
                text: "パンを食べる。".into(),
            },
            target_token: crate::tokenizer::Token {
                surface: "食べる".into(),
                lemma: "食べる".into(),
                normalized_form: "食べる".into(),
                reading_katakana: "タベル".into(),
                reading_hiragana: "たべる".into(),
                pos: vec!["動詞".into()],
                char_start: 3,
                char_end: 6,
                byte_start: 9,
                byte_end: 18,
            },
            sentence_highlighted: "パンを<b>食べる</b>。".into(),
        };

        let entry = DictionaryEntry {
            expression: "食べる".into(),
            reading: "たべる".into(),
            score: 100,
            glossaries: vec![GlossaryItem {
                dict_name: term_name,
                raw_glossary: r#"["to eat", "to live on"]"#.into(),
                definition_tags: "v1".into(),
                term_tags: String::new(),
            }],
            frequencies: vec![FrequencyInfo {
                dict_name: freq_name,
                value: 350,
                display_value: "350".into(),
            }],
            pitches: vec![PitchInfo {
                dict_name: pitch_name,
                position: 2,
                pattern: "中高".into(),
                nasal: vec![],
                devoice: vec![],
            }],
        };

        let mut card = Self::from_lookup(&cand, Some(&entry), Some(350), "episode_01.mkv");
        card.set_audio_filename("episode_01_0000.opus");
        card.set_expression_audio_filename("jpautomine_word_猫_ねこ.mp3");
        card.set_picture_filename("episode_01_0000.webp");
        card
    }
}

/// Returns `true` if any `[field_mapping]` entry references `{audio}` or `expression_audio`.
pub fn uses_expression_audio(field_mapping: &BTreeMap<String, String>) -> bool {
    field_mapping.values().any(|v| {
        let t = v.trim();
        t == "audio"
            || t == "expression_audio"
            || t.contains("{audio}")
            || t.contains("{expression_audio}")
    })
}

fn split_cloze(sentence: &str, byte_start: usize, byte_end: usize, surface: &str) -> (String, String, String) {
    if byte_start < byte_end
        && byte_end <= sentence.len()
        && sentence.is_char_boundary(byte_start)
        && sentence.is_char_boundary(byte_end)
    {
        return (
            sentence[..byte_start].to_string(),
            sentence[byte_start..byte_end].to_string(),
            sentence[byte_end..].to_string(),
        );
    }
    if !surface.is_empty()
        && let Some(pos) = sentence.find(surface)
    {
        let end = pos + surface.len();
        return (
            sentence[..pos].to_string(),
            sentence[pos..end].to_string(),
            sentence[end..].to_string(),
        );
    }
    (String::new(), surface.to_string(), String::new())
}

fn render_glossary_single(
    item: &GlossaryItem,
    opts: &GlossaryConfig,
    brief: bool,
    no_dictionary_tag: bool,
    prev_dict: Option<&str>,
) -> String {
    let mut out = String::new();
    if !brief {
        let mut tags: Vec<&str> = item
            .definition_tags
            .split_whitespace()
            .filter(|t| !t.is_empty())
            .collect();
        let show_dict = !no_dictionary_tag
            && (!opts.compact_tags || prev_dict != Some(item.dict_name.as_str()));
        if show_dict && !item.dict_name.is_empty() {
            tags.push(&item.dict_name);
        }
        if !tags.is_empty() {
            out.push_str("<i>(");
            for (i, t) in tags.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                out.push_str(&escape_html(t));
            }
            out.push_str(")</i> ");
        }
    }
    out.push_str(&glossary_json_to_html_with_compact(
        &item.raw_glossary,
        opts.compact_glossaries,
    ));
    out
}

const YOMITAN_COMPACT_GLOSSARY_STYLE: &str = concat!(
    "<style>",
    ".yomitan-glossary ul[data-sc-content=\"glossary\"] > li:not(:first-child)::before { white-space: pre-wrap; content: \" | \"; display: inline; color: rgb(119, 119, 119); }\n",
    ".yomitan-glossary ul[data-sc-content=\"glossary\"] > li { display: inline; }\n",
    ".yomitan-glossary ul[data-sc-content=\"glossary\"] { display: inline; list-style: none; padding-left: 0px; }",
    "</style>"
);

fn render_yomitan_glossaries(
    items: &[GlossaryItem],
    opts: &GlossaryConfig,
    brief: bool,
    no_dictionary_tag: bool,
    first_only: bool,
    selected_dict_kebab: Option<&str>,
) -> String {
    let mut filtered: Vec<&GlossaryItem> = items
        .iter()
        .filter(|g| match selected_dict_kebab {
            Some(slug) => dict_kebab_case(&g.dict_name) == slug,
            None => true,
        })
        .collect();

    if first_only && filtered.len() > 1 {
        filtered.truncate(1);
    }
    if filtered.is_empty() {
        return String::new();
    }

    let mut out = String::from("<div style=\"text-align: left;\" class=\"yomitan-glossary\">");
    if filtered.len() == 1 {
        out.push_str(&render_glossary_single(
            filtered[0],
            opts,
            brief,
            no_dictionary_tag,
            None,
        ));
    } else {
        out.push_str("<ol>");
        let mut prev_dict: Option<&str> = None;
        for g in filtered {
            out.push_str("<li data-dictionary=\"");
            out.push_str(&escape_html(&g.dict_name));
            out.push_str("\">");
            out.push_str(&render_glossary_single(
                g,
                opts,
                brief,
                no_dictionary_tag,
                prev_dict,
            ));
            out.push_str("</li>");
            prev_dict = Some(g.dict_name.as_str());
        }
        out.push_str("</ol>");
    }
    if opts.compact_glossaries && out.contains("data-sc-content=\"glossary\"") {
        out.push_str(YOMITAN_COMPACT_GLOSSARY_STYLE);
    }
    out.push_str("</div>");
    out
}

fn render_yomitan_glossaries_plain(
    items: &[GlossaryItem],
    no_dictionary_tag: bool,
    selected_dict_kebab: Option<&str>,
) -> String {
    let filtered: Vec<&GlossaryItem> = items
        .iter()
        .filter(|g| match selected_dict_kebab {
            Some(slug) => dict_kebab_case(&g.dict_name) == slug,
            None => true,
        })
        .collect();
    if filtered.is_empty() {
        return String::new();
    }

    let mut sections = Vec::new();
    for g in filtered {
        let mut lines = Vec::new();
        if !no_dictionary_tag && !g.dict_name.is_empty() {
            lines.push(format!("({})", g.dict_name));
        }
        lines.extend(glossary_json_to_plain_items(&g.raw_glossary));
        sections.push(lines.join("<br>"));
    }
    sections.join("<br>")
}

fn format_furigana(expression: &str, reading: &str, plain: bool) -> String {
    if reading.is_empty() || expression == reading {
        return if plain {
            expression.to_string()
        } else {
            escape_html(expression)
        };
    }
    if plain {
        format!("{expression}[{reading}]")
    } else {
        format!(
            "<ruby>{}<rt>{}</rt></ruby>",
            escape_html(expression),
            escape_html(reading)
        )
    }
}

fn render_pitch_positions(pitches: &[PitchInfo]) -> String {
    if pitches.is_empty() {
        return String::new();
    }
    if pitches.len() == 1 {
        return format!("<span>[{}]</span>", pitches[0].position);
    }
    let mut out = String::from("<ol>");
    for p in pitches {
        out.push_str(&format!("<li><span>[{}]</span></li>", p.position));
    }
    out.push_str("</ol>");
    out
}

fn count_morae(reading: &str) -> usize {
    reading
        .chars()
        .filter(|&c| {
            !matches!(
                c,
                'ゃ' | 'ゅ' | 'ょ' | 'ぁ' | 'ぃ' | 'ぅ' | 'ぇ' | 'ぉ'
                    | 'ャ' | 'ュ' | 'ョ' | 'ァ' | 'ィ' | 'ゥ' | 'ェ' | 'ォ'
                    | 'ゎ' | 'ヮ'
            )
        })
        .count()
}

fn pitch_category(position: i32, pattern: &str, mora_count: usize) -> &'static str {
    if pattern.contains("尾高") {
        return "odaka";
    }
    if pattern.contains("平板") {
        return "heiban";
    }
    if pattern.contains("頭高") {
        return "atamadaka";
    }
    if pattern.contains("中高") {
        return "nakadaka";
    }
    match position {
        0 => "heiban",
        1 => "atamadaka",
        n if mora_count > 1 && (n as usize) >= mora_count => "odaka",
        _ => "nakadaka",
    }
}

fn render_pitch_categories(pitches: &[PitchInfo], reading: &str) -> String {
    let mora_count = count_morae(reading);
    let mut cats: Vec<&'static str> = Vec::new();
    for p in pitches {
        let cat = pitch_category(p.position, &p.pattern, mora_count);
        if !cats.contains(&cat) {
            cats.push(cat);
        }
    }
    cats.join(",")
}

fn render_pitch_accents(pitches: &[PitchInfo], reading: &str) -> String {
    if pitches.is_empty() {
        return String::new();
    }
    let render_one = |p: &PitchInfo| {
        if reading.is_empty() {
            return format!("<span>[{}]</span>", p.position);
        }
        format!(
            "<span class=\"pronunciation\">{} [{}]</span>",
            escape_html(reading),
            p.position
        )
    };
    if pitches.len() == 1 {
        return render_one(&pitches[0]);
    }
    let mut out = String::from("<ol>");
    for p in pitches {
        out.push_str("<li>");
        out.push_str(&render_one(p));
        out.push_str("</li>");
    }
    out.push_str("</ol>");
    out
}

fn render_pitch_graphs(pitches: &[PitchInfo], reading: &str) -> String {
    if pitches.is_empty() {
        return String::new();
    }
    let mora_count = reading.chars().count().max(1);
    let render_svg = |p: &PitchInfo| {
        let width = (mora_count + 1) * 20;
        let mut points = Vec::with_capacity(mora_count);
        for i in 0..mora_count {
            let m = i as i32 + 1;
            let high = if p.position == 0 {
                m > 1
            } else if p.position == 1 {
                m == 1
            } else {
                m > 1 && m <= p.position
            };
            let x = 10 + i * 20;
            let y = if high { 10 } else { 30 };
            points.push(format!("{x},{y}"));
        }
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"40\" viewBox=\"0 0 {width} 40\"><polyline fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" points=\"{}\"/></svg>",
            points.join(" ")
        )
    };
    if pitches.len() == 1 {
        return render_svg(&pitches[0]);
    }
    let mut out = String::from("<ol>");
    for p in pitches {
        out.push_str("<li>");
        out.push_str(&render_svg(p));
        out.push_str("</li>");
    }
    out.push_str("</ol>");
    out
}

fn render_frequencies_list(freqs: &[FrequencyInfo]) -> String {
    if freqs.is_empty() {
        return String::new();
    }
    let mut out = String::from("<ul style=\"text-align: left;\">");
    for f in freqs {
        let val = if f.display_value.is_empty() {
            f.value.to_string()
        } else {
            f.display_value.clone()
        };
        out.push_str(&format!(
            "<li>{}: {}</li>",
            escape_html(&f.dict_name),
            escape_html(&val)
        ));
    }
    out.push_str("</ul>");
    out
}

fn render_single_frequency_list(freqs: &[FrequencyInfo], slug: &str) -> String {
    let matched: Vec<FrequencyInfo> = freqs
        .iter()
        .filter(|f| dict_kebab_case(&f.dict_name) == slug)
        .cloned()
        .collect();
    render_frequencies_list(&matched)
}

fn render_single_frequency_number(freqs: &[FrequencyInfo], slug: &str) -> String {
    freqs
        .iter()
        .find(|f| dict_kebab_case(&f.dict_name) == slug && f.value > 0)
        .map(|f| f.value.to_string())
        .unwrap_or_default()
}

fn render_harmonic_rank(freqs: &[FrequencyInfo], fallback: Option<u32>) -> String {
    let vals: Vec<f64> = freqs
        .iter()
        .filter(|f| f.value > 0)
        .map(|f| f.value as f64)
        .collect();
    if vals.is_empty() {
        return fallback
            .map(|r| r.to_string())
            .unwrap_or_else(|| "9999999".to_string());
    }
    let denom: f64 = vals.iter().map(|v| 1.0 / v).sum();
    ((vals.len() as f64 / denom).round() as u64).to_string()
}

fn render_average_rank(freqs: &[FrequencyInfo], fallback: Option<u32>) -> String {
    let vals: Vec<f64> = freqs
        .iter()
        .filter(|f| f.value > 0)
        .map(|f| f.value as f64)
        .collect();
    if vals.is_empty() {
        return fallback
            .map(|r| r.to_string())
            .unwrap_or_else(|| "9999999".to_string());
    }
    let sum: f64 = vals.iter().sum();
    ((sum / vals.len() as f64).round() as u64).to_string()
}

fn format_part_of_speech(glossaries: &[GlossaryItem], pos_tags: &[String]) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for g in glossaries {
        for tag in g.definition_tags.split_whitespace() {
            let pretty = match tag {
                "v1" => "Ichidan verb",
                "v5" => "Godan verb",
                "vk" => "Kuru verb",
                "vs" => "Suru verb",
                "vz" => "Zuru verb",
                "adj-i" => "I-adjective",
                "n" => "Noun",
                other => other,
            };
            if !pretty.is_empty() && !parts.contains(&pretty) {
                parts.push(pretty);
            }
        }
    }
    if parts.is_empty() {
        if let Some(first) = pos_tags.first() {
            return first.clone();
        }
        return "Unknown".to_string();
    }
    parts.join(", ")
}

fn collect_tags(glossaries: &[GlossaryItem]) -> String {
    let mut tags: Vec<&str> = Vec::new();
    for g in glossaries {
        for t in g
            .definition_tags
            .split_whitespace()
            .chain(g.term_tags.split_whitespace())
        {
            if !t.is_empty() && !tags.contains(&t) {
                tags.push(t);
            }
        }
    }
    tags.join(", ")
}

fn format_pitches(pitches: &[PitchInfo]) -> String {
    if pitches.is_empty() {
        return String::new();
    }
    let parts: Vec<String> = pitches
        .iter()
        .map(|p| {
            let label = if p.pattern.is_empty() {
                match p.position {
                    0 => "平板".to_string(),
                    1 => "頭高".to_string(),
                    n => format!("中高/尾高({n})"),
                }
            } else {
                p.pattern.clone()
            };
            format!(
                "<span class=\"pitch-accent\">[{}] ({})</span>",
                p.position,
                escape_html(&label)
            )
        })
        .collect();
    parts.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::subtitles::SubtitleLine;
    use crate::tokenizer::Token;

    fn sample_card() -> CardData {
        let cand = MiningCandidate {
            line: SubtitleLine {
                index: 0,
                start_ms: 1000,
                end_ms: 3000,
                text: "パンを食べる。".into(),
            },
            target_token: Token {
                surface: "食べる".into(),
                lemma: "食べる".into(),
                normalized_form: "食べる".into(),
                reading_katakana: "タベル".into(),
                reading_hiragana: "たべる".into(),
                pos: vec!["動詞".into()],
                char_start: 3,
                char_end: 6,
                byte_start: 9,
                byte_end: 18,
            },
            sentence_highlighted: "パンを<b>食べる</b>。".into(),
        };

        let entry = DictionaryEntry {
            expression: "食べる".into(),
            reading: "たべる".into(),
            score: 100,
            glossaries: vec![
                GlossaryItem {
                    dict_name: "JMdict".into(),
                    raw_glossary: r#"["to eat", "to consume"]"#.into(),
                    definition_tags: "v1".into(),
                    term_tags: String::new(),
                },
                GlossaryItem {
                    dict_name: "大辞林".into(),
                    raw_glossary: r#"["口に入れて噛み飲み込む"]"#.into(),
                    definition_tags: String::new(),
                    term_tags: String::new(),
                },
            ],
            frequencies: vec![
                FrequencyInfo {
                    dict_name: "Jiten".into(),
                    value: 300,
                    display_value: "300".into(),
                },
                FrequencyInfo {
                    dict_name: "BCCWJ".into(),
                    value: 600,
                    display_value: "600".into(),
                },
            ],
            pitches: vec![PitchInfo {
                dict_name: "Kanjium".into(),
                position: 2,
                pattern: "中高".into(),
                nasal: vec![],
                devoice: vec![],
            }],
        };

        let mut card = CardData::from_lookup(&cand, Some(&entry), Some(300), "ep01.mkv");
        card.set_audio_filename("ep01_0000.opus");
        card.set_picture_filename("ep01_0000.webp");
        card
    }

    #[test]
    fn builds_card_data_and_resolves_anki_fields() {
        let card = sample_card();
        let map = card.to_field_map();
        assert_eq!(map.len(), VALID_CARD_DATA_KEYS.len());
        assert_eq!(map["expression"], "食べる");
        assert_eq!(map["frequency_rank"], "300");
        assert_eq!(map["sentence_audio"], "[sound:ep01_0000.opus]");
        assert_eq!(map["picture"], "<img src=\"ep01_0000.webp\">");

        let mut mapping = BTreeMap::new();
        mapping.insert("Expression".into(), "expression".into());
        mapping.insert("Sentence".into(), "sentence_highlighted".into());
        mapping.insert("Empty".into(), "".into());

        let resolved = card.resolve_anki_fields(&mapping);
        assert_eq!(resolved.len(), 2);
        assert_eq!(resolved["Expression"], "食べる");
        assert_eq!(resolved["Sentence"], "パンを<b>食べる</b>。");
    }

    #[test]
    fn available_field_markers_includes_dynamic_dict_tokens() {
        let dicts = vec![InstalledDictionary {
            title: "JMdict".into(),
            dir_name: "JMdict".into(),
            terms: 100,
            meta: 10,
            freq: 10,
            pitch: 0,
            kanji: 0,
            media: 0,
            enabled: true,
        }];
        let markers = available_field_markers(&dicts);
        assert!(markers.iter().any(|m| m.token == "single-glossary-jmdict-brief"));
        assert!(markers.iter().any(|m| m.token == "single-frequency-number-jmdict"));
    }

    #[test]
    fn supports_yomitan_markers_compact_glossaries_and_single_glossary() {
        let card = sample_card();
        assert_eq!(dict_kebab_case("JMdict (English)"), "jmdict-english");
        assert_eq!(dict_kebab_case("BCCWJ_SUW_LUW"), "bccwj-suw-luw");

        let compact = GlossaryConfig {
            compact_glossaries: true,
            compact_tags: false,
        };
        assert_eq!(
            card.resolve_marker("single-glossary-jmdict-brief", &compact)
                .unwrap(),
            "<div style=\"text-align: left;\" class=\"yomitan-glossary\">to eat | to consume</div>"
        );
        assert_eq!(
            card.resolve_marker("single-glossary-jmdict", &GlossaryConfig::default())
                .unwrap(),
            "<div style=\"text-align: left;\" class=\"yomitan-glossary\"><i>(v1, JMdict)</i> <ul><li>to eat</li><li>to consume</li></ul></div>"
        );
        assert_eq!(
            card.resolve_marker("single-frequency-number-jiten", &compact)
                .unwrap(),
            "300"
        );
        assert_eq!(
            card.resolve_marker("frequency-harmonic-rank", &compact)
                .unwrap(),
            "400"
        );
        assert_eq!(
            card.resolve_marker("frequency-average-rank", &compact)
                .unwrap(),
            "450"
        );
        assert_eq!(card.resolve_marker("cloze-prefix", &compact).unwrap(), "パンを");
        assert_eq!(card.resolve_marker("cloze-body", &compact).unwrap(), "食べる");
        assert_eq!(card.resolve_marker("cloze-suffix", &compact).unwrap(), "。");
        assert_eq!(
            card.resolve_marker("furigana", &compact).unwrap(),
            "<ruby>食べる<rt>たべる</rt></ruby>"
        );
        assert_eq!(
            card.render_field_value("{expression} [{reading}]", &compact),
            "食べる [たべる]"
        );

        assert!(is_valid_field_mapping_value("single-glossary-jmdict-brief"));
        assert!(is_valid_field_mapping_value("{expression} ({pitch-accent-positions})"));
        assert!(is_valid_field_mapping_value("x"));
        assert_eq!(card.render_field_value("x", &compact), "x");
        assert!(!card.resolve_marker("frequencies", &compact).unwrap().is_empty());
        assert_eq!(
            card.resolve_marker("pitch-accent-positions", &compact).unwrap(),
            "<span>[2]</span>"
        );
        assert_eq!(
            card.resolve_marker("pitch-accent-categories", &compact).unwrap(),
            "nakadaka"
        );
        assert!(
            card.resolve_marker("glossary-first-brief", &compact)
                .unwrap()
                .contains("to eat | to consume")
        );
        assert!(!is_valid_field_mapping_value("{nonexistent-marker}"));
        assert!(!is_valid_field_mapping_value("{unclosed"));
    }

    #[test]
    fn expression_audio_marker_and_detection() {
        let mut card = CardData::sample_preview(&[]);
        card.set_audio_filename("sent.opus");
        card.set_expression_audio_filename("word.mp3");

        let opts = GlossaryConfig::default();
        assert_eq!(card.resolve_marker("audio", &opts).as_deref(), Some("[sound:word.mp3]"));
        assert_eq!(
            card.resolve_marker("expression_audio", &opts).as_deref(),
            Some("[sound:word.mp3]")
        );
        assert_eq!(
            card.resolve_marker("sentence_audio", &opts).as_deref(),
            Some("[sound:sent.opus]")
        );
        assert_eq!(
            card.resolve_marker("sentence-audio", &opts).as_deref(),
            Some("[sound:sent.opus]")
        );

        let mut map = BTreeMap::new();
        map.insert("SentenceAudio".into(), "sentence_audio".into());
        assert!(!uses_expression_audio(&map));

        map.insert("Audio".into(), "{audio}".into());
        assert!(uses_expression_audio(&map));
    }

    #[test]
    fn compact_structured_glossary_and_odaka_pitch_category() {
        let mut card = CardData::sample_preview(&[]);
        card.glossaries = vec![GlossaryItem {
            dict_name: "JMdict".into(),
            raw_glossary: r#"{"type":"structured-content","content":{"tag":"ul","data":{"content":"glossary"},"style":{"listStyleType":"circle"},"content":[{"tag":"li","content":"teaching"},{"tag":"li","content":"instruction"}]}}"#.into(),
            definition_tags: String::new(),
            term_tags: String::new(),
        }];
        let compact = GlossaryConfig {
            compact_glossaries: true,
            compact_tags: false,
        };
        let html = card.resolve_marker("glossary", &compact).unwrap();
        assert!(html.contains("data-sc-content=\"glossary\""));
        assert!(html.contains("<span><ul"));
        assert!(html.contains("<style>.yomitan-glossary ul[data-sc-content=\"glossary\"]"));

        assert_eq!(pitch_category(0, "", 2), "heiban");
        assert_eq!(pitch_category(1, "", 2), "atamadaka");
        assert_eq!(pitch_category(2, "", 2), "odaka");
        assert_eq!(pitch_category(2, "", 3), "nakadaka");
    }

    #[test]
    fn media_references_are_lowercased() {
        let mut card = CardData::sample_preview(&[]);
        card.set_audio_filename("MyShow_EP01_0000.OPUS");
        card.set_expression_audio_filename("JPAutoMine_Word_ABCD1234.MP3");
        card.set_picture_filename("MyShow_EP01_0000.WEBP");

        let opts = GlossaryConfig::default();
        let map = card.to_field_map();
        assert_eq!(map["sentence_audio"], "[sound:myshow_ep01_0000.opus]");
        assert_eq!(
            map["expression_audio"],
            "[sound:jpautomine_word_abcd1234.mp3]"
        );
        assert_eq!(map["picture"], "<img src=\"myshow_ep01_0000.webp\">");

        assert_eq!(
            card.resolve_marker("sentence_audio", &opts).as_deref(),
            Some("[sound:myshow_ep01_0000.opus]")
        );
        assert_eq!(
            card.resolve_marker("audio", &opts).as_deref(),
            Some("[sound:jpautomine_word_abcd1234.mp3]")
        );
        assert_eq!(
            card.resolve_marker("picture", &opts).as_deref(),
            Some("<img src=\"myshow_ep01_0000.webp\">")
        );
    }
}
