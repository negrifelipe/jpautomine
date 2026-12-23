use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use anyhow::{Context, Result};

use crate::config::{DerivedFormsConfig, FilterConfig};
use crate::derived::is_derived_from_known;
use crate::subtitles::SubtitleLine;
use crate::tokenizer::filter::{highlight_token_in_sentence, is_content_token};
use crate::tokenizer::{Token, Tokenizer};

#[derive(Debug, Clone)]
pub struct MiningCandidate {
    pub line: SubtitleLine,
    pub target_token: Token,
    pub sentence_highlighted: String,
}

/// Loads ignored words from `path` (one word per line, `#` comments and blank lines skipped).
/// Returns an empty set if the file does not exist.
pub fn load_ignored_words(path: &Path) -> Result<HashSet<String>> {
    if !path.exists() {
        return Ok(HashSet::new());
    }
    let content = std::fs::read_to_string(path)
        .with_context(|| format!("failed to read ignored words file {}", path.display()))?;
    let mut set = HashSet::new();
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        set.insert(trimmed.to_string());
    }
    Ok(set)
}

/// Returns `true` if `text` is non-empty and consists solely of hiragana, katakana, or `ー`.
pub fn is_kana_only(text: &str) -> bool {
    !text.is_empty()
        && text.chars().all(|c| {
            ('\u{3040}'..='\u{309F}').contains(&c)
                || ('\u{30A0}'..='\u{30FF}').contains(&c)
                || c == '\u{30FC}'
                || ('\u{FF65}'..='\u{FF9F}').contains(&c)
        })
}

fn is_token_known(
    token: &Token,
    known_words: &HashSet<String>,
    ignored_words: &HashSet<String>,
    derived_cfg: &DerivedFormsConfig,
) -> bool {
    let in_set = |set: &HashSet<String>| {
        set.contains(&token.lemma)
            || set.contains(&token.surface)
            || set.contains(&token.normalized_form)
    };
    in_set(known_words)
        || in_set(ignored_words)
        || is_derived_from_known(token, known_words, ignored_words, derived_cfg)
}

/// Selects mining candidates from `lines` using POS filtering, `i+1` rule,
/// known/ignored word sets, and episode-wide lemma deduplication.
pub fn select_candidates(
    lines: &[SubtitleLine],
    tokenizer: &dyn Tokenizer,
    known_words: &HashSet<String>,
    ignored_words: &HashSet<String>,
    filters: &FilterConfig,
) -> Result<Vec<MiningCandidate>> {
    select_candidates_with_seen(
        lines,
        tokenizer,
        known_words,
        ignored_words,
        &HashSet::new(),
        filters,
    )
}

/// Like [`select_candidates`], but also skips lemmas present in `previously_seen`
/// (e.g. words already selected in earlier episodes of a batch) while still
/// counting them as unknown for the `i+1` check.
pub fn select_candidates_with_seen(
    lines: &[SubtitleLine],
    tokenizer: &dyn Tokenizer,
    known_words: &HashSet<String>,
    ignored_words: &HashSet<String>,
    previously_seen: &HashSet<String>,
    filters: &FilterConfig,
) -> Result<Vec<MiningCandidate>> {
    let mut seen_lemmas: HashSet<String> = HashSet::new();
    let mut candidates = Vec::new();

    for line in lines {
        let char_len = line.text.chars().count();
        if char_len < filters.min_sentence_chars || char_len > filters.max_sentence_chars {
            continue;
        }

        let tokens = tokenizer.tokenize(&line.text)?;

        // Group unknown content tokens by lemma (preserving first occurrence order).
        let mut unique_unknowns: BTreeMap<String, Token> = BTreeMap::new();
        let mut ordered_lemmas: Vec<String> = Vec::new();

        for token in tokens {
            if !is_content_token(&token, filters.exclude_proper_nouns) {
                continue;
            }
            if is_token_known(&token, known_words, ignored_words, &filters.derived_forms) {
                continue;
            }
            if !unique_unknowns.contains_key(&token.lemma) {
                ordered_lemmas.push(token.lemma.clone());
                unique_unknowns.insert(token.lemma.clone(), token);
            }
        }

        if ordered_lemmas.is_empty() {
            continue;
        }
        if filters.only_i_plus_one && ordered_lemmas.len() != 1 {
            continue;
        }

        for lemma in ordered_lemmas {
            if seen_lemmas.contains(&lemma) || previously_seen.contains(&lemma) {
                continue;
            }
            if let Some(target_token) = unique_unknowns.remove(&lemma) {
                if filters.skip_kana_only
                    && (is_kana_only(&target_token.surface) || is_kana_only(&target_token.lemma))
                {
                    continue;
                }
                seen_lemmas.insert(lemma);
                let sentence_highlighted = highlight_token_in_sentence(&line.text, &target_token);
                candidates.push(MiningCandidate {
                    line: line.clone(),
                    target_token,
                    sentence_highlighted,
                });
            }
        }
    }

    Ok(candidates)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    struct MockTokenizer {
        map: HashMap<String, Vec<Token>>,
    }

    impl Tokenizer for MockTokenizer {
        fn tokenize(&self, text: &str) -> Result<Vec<Token>> {
            Ok(self.map.get(text).cloned().unwrap_or_default())
        }
    }

    fn tok(surface: &str, lemma: &str, pos0: &str) -> Token {
        Token {
            surface: surface.into(),
            lemma: lemma.into(),
            normalized_form: lemma.into(),
            reading_katakana: String::new(),
            reading_hiragana: String::new(),
            pos: vec![pos0.into()],
            char_start: 0,
            char_end: 0,
            byte_start: 0,
            byte_end: 0,
        }
    }

    fn line(idx: usize, text: &str) -> SubtitleLine {
        SubtitleLine {
            index: idx,
            start_ms: idx as u64 * 1000,
            end_ms: (idx as u64 + 1) * 1000,
            text: text.into(),
        }
    }

    #[test]
    fn enforces_i_plus_one_and_episode_deduplication() {
        let mut map = HashMap::new();
        // 0 unknowns -> skipped
        map.insert(" known ".into(), vec![tok("猫", "猫", "名詞")]);
        // 1 unknown (repeated twice) -> accepted
        map.insert(
            "犬と犬".into(),
            vec![
                tok("犬", "犬", "名詞"),
                tok("と", "と", "助詞"),
                tok("犬", "犬", "名詞"),
            ],
        );
        // 2 unknowns -> skipped when only_i_plus_one = true
        map.insert(
            "鳥と魚".into(),
            vec![
                tok("鳥", "鳥", "名詞"),
                tok("と", "と", "助詞"),
                tok("魚", "魚", "名詞"),
            ],
        );
        // Duplicate of 犬 later in episode -> deduplicated
        map.insert("犬が走る".into(), vec![tok("犬", "犬", "名詞")]);

        let tokenizer = MockTokenizer { map };
        let known: HashSet<String> = ["猫".into()].into_iter().collect();
        let ignored: HashSet<String> = HashSet::new();
        let filters = FilterConfig::default();

        let lines = vec![
            line(0, " known "),
            line(1, "犬と犬"),
            line(2, "鳥と魚"),
            line(3, "犬が走る"),
        ];

        let res = select_candidates(&lines, &tokenizer, &known, &ignored, &filters).unwrap();
        assert_eq!(res.len(), 1);
        assert_eq!(res[0].target_token.lemma, "犬");
    }

    #[test]
    fn respects_ignored_words_and_non_i_plus_one_mode() {
        let mut map = HashMap::new();
        map.insert(
            "鳥と魚".into(),
            vec![tok("鳥", "鳥", "名詞"), tok("魚", "魚", "名詞")],
        );
        let tokenizer = MockTokenizer { map };
        let known = HashSet::new();
        let ignored: HashSet<String> = ["鳥".into()].into_iter().collect();
        let mut filters = FilterConfig::default();
        filters.only_i_plus_one = true;

        let lines = vec![line(0, "鳥と魚")];
        let res = select_candidates(&lines, &tokenizer, &known, &ignored, &filters).unwrap();
        assert_eq!(res.len(), 1);
        assert_eq!(res[0].target_token.lemma, "魚");
    }

    #[test]
    fn skips_kana_only_words_when_enabled() {
        let mut map = HashMap::new();
        map.insert("やる～！".into(), vec![tok("やる", "やる", "動詞")]);
        map.insert("ただいま".into(), vec![tok("ただいま", "只今", "名詞")]);
        map.insert("カタカナ".into(), vec![tok("カタカナ", "カタカナ", "名詞")]);
        map.insert("文化祭！".into(), vec![tok("文化祭", "文化祭", "名詞")]);
        map.insert(
            "集められなかった".into(),
            vec![tok("集め", "集める", "動詞")],
        );

        let tokenizer = MockTokenizer { map };
        let known = HashSet::new();
        let ignored = HashSet::new();
        let lines = vec![
            line(0, "やる～！"),
            line(1, "ただいま"),
            line(2, "カタカナ"),
            line(3, "文化祭！"),
            line(4, "集められなかった"),
        ];

        let mut filters = FilterConfig::default();
        filters.skip_kana_only = true;
        let filtered = select_candidates(&lines, &tokenizer, &known, &ignored, &filters).unwrap();
        let lemmas: Vec<&str> = filtered
            .iter()
            .map(|c| c.target_token.lemma.as_str())
            .collect();
        assert_eq!(lemmas, vec!["文化祭", "集める"]);

        filters.skip_kana_only = false;
        let unfiltered = select_candidates(&lines, &tokenizer, &known, &ignored, &filters).unwrap();
        assert_eq!(unfiltered.len(), 5);
    }

    #[test]
    fn select_candidates_with_seen_skips_words_from_earlier_episodes() {
        let mut map = HashMap::new();
        map.insert("本を読む".into(), vec![tok("本", "本", "名詞")]);
        map.insert(
            "本と猫".into(),
            vec![tok("本", "本", "名詞"), tok("猫", "猫", "名詞")],
        );
        map.insert("犬が走る".into(), vec![tok("犬", "犬", "名詞")]);
        let tokenizer = MockTokenizer { map };

        let known = HashSet::new();
        let ignored = HashSet::new();
        let previously_seen = HashSet::from(["本".to_string()]);
        let filters = FilterConfig::default();

        let lines = vec![line(0, "本を読む"), line(1, "本と猫"), line(2, "犬が走る")];
        let cands = select_candidates_with_seen(
            &lines,
            &tokenizer,
            &known,
            &ignored,
            &previously_seen,
            &filters,
        )
        .unwrap();

        let lemmas: Vec<&str> = cands.iter().map(|c| c.target_token.lemma.as_str()).collect();
        assert_eq!(lemmas, vec!["犬"]);
    }

    #[test]
    fn derived_forms_filter_treats_derived_words_as_known_when_enabled() {
        let mut map = HashMap::new();
        map.insert("動き".into(), vec![tok("動き", "動き", "名詞")]);
        map.insert(
            "動きと犬".into(),
            vec![
                tok("動き", "動き", "名詞"),
                tok("と", "と", "助詞"),
                tok("犬", "犬", "名詞"),
            ],
        );
        let tokenizer = MockTokenizer { map };
        let known: HashSet<String> = ["動く".into()].into_iter().collect();
        let ignored: HashSet<String> = HashSet::new();
        let lines = vec![line(0, "動き"), line(1, "動きと犬")];

        let mut filters = FilterConfig::default();
        assert!(!filters.derived_forms.enabled);
        let off_cands = select_candidates(&lines, &tokenizer, &known, &ignored, &filters).unwrap();
        let off_lemmas: Vec<&str> = off_cands
            .iter()
            .map(|c| c.target_token.lemma.as_str())
            .collect();
        assert_eq!(off_lemmas, vec!["動き"]);

        filters.derived_forms.enabled = true;
        let on_cands = select_candidates(&lines, &tokenizer, &known, &ignored, &filters).unwrap();
        let on_lemmas: Vec<&str> = on_cands
            .iter()
            .map(|c| c.target_token.lemma.as_str())
            .collect();
        assert_eq!(on_lemmas, vec!["犬"]);
    }
}
