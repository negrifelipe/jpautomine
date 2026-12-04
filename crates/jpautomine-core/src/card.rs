use std::collections::BTreeMap;

use crate::dictionary::DictionaryEntry;
use crate::dictionary::structured_content::glossary_json_to_html;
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
    "picture",
    "source_filename",
];

#[derive(Debug, Clone, PartialEq, Eq)]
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
    pub picture: String,
    pub source_filename: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub frequency_value: Option<u32>,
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
            picture: String::new(),
            source_filename: source_filename.to_string(),
            start_ms: candidate.line.start_ms,
            end_ms: candidate.line.end_ms,
            frequency_value: freq_rank,
        }
    }

    pub fn set_audio_filename(&mut self, filename: &str) {
        self.sentence_audio = format!("[sound:{filename}]");
    }

    pub fn set_picture_filename(&mut self, filename: &str) {
        self.picture = format!("<img src=\"{}\">", escape_html(filename));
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
        map.insert("picture", self.picture.clone());
        map.insert("source_filename", self.source_filename.clone());
        map
    }

    /// Resolves `mapping` (Anki field -> `CardData` key) into Anki note fields.
    pub fn resolve_anki_fields(
        &self,
        mapping: &BTreeMap<String, String>,
    ) -> BTreeMap<String, String> {
        let data = self.to_field_map();
        let mut out = BTreeMap::new();
        for (anki_field, card_key) in mapping {
            let trimmed = card_key.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(val) = data.get(trimmed) {
                out.insert(anki_field.clone(), val.clone());
            }
        }
        out
    }
}

fn format_pitches(pitches: &[crate::dictionary::PitchInfo]) -> String {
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
    use crate::dictionary::{GlossaryItem, PitchInfo};
    use crate::subtitles::SubtitleLine;
    use crate::tokenizer::Token;

    #[test]
    fn builds_card_data_and_resolves_anki_fields() {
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
            glossaries: vec![GlossaryItem {
                dict_name: "JMdict".into(),
                raw_glossary: r#"["to eat"]"#.into(),
                definition_tags: String::new(),
                term_tags: String::new(),
            }],
            frequencies: vec![],
            pitches: vec![PitchInfo {
                dict_name: "Kanjium".into(),
                position: 2,
                pattern: "中高".into(),
                nasal: vec![],
                devoice: vec![],
            }],
        };

        let mut card = CardData::from_lookup(&cand, Some(&entry), Some(350), "ep01.mkv");
        card.set_audio_filename("ep01_0000.opus");
        card.set_picture_filename("ep01_0000.webp");

        let map = card.to_field_map();
        assert_eq!(map.len(), VALID_CARD_DATA_KEYS.len());
        assert_eq!(map["expression"], "食べる");
        assert_eq!(map["frequency_rank"], "350");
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
}
