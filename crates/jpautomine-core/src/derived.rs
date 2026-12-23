use std::collections::HashSet;

use crate::config::DerivedFormsConfig;
use crate::tokenizer::Token;

fn push_unique(out: &mut Vec<String>, candidate: String, orig: &str) {
    if candidate.is_empty() || candidate == orig {
        return;
    }
    if !out.iter().any(|existing| existing == &candidate) {
        out.push(candidate);
    }
}

fn is_hiragana(c: char) -> bool {
    ('\u{3040}'..='\u{309F}').contains(&c)
}

fn push_verb_dict_forms_from_stem(stem: &str, out: &mut Vec<String>, orig: &str) {
    if stem.is_empty() {
        return;
    }
    let char_count = stem.chars().count();
    let Some(last) = stem.chars().last() else {
        return;
    };
    if char_count < 2 && !is_hiragana(last) {
        return;
    }

    // Godan i-row stem -> u-row dictionary form (requires non-empty prefix before final kana).
    let godan_u = match last {
        'い' => Some('う'),
        'き' => Some('く'),
        'ぎ' => Some('ぐ'),
        'し' => Some('す'),
        'ち' => Some('つ'),
        'に' => Some('ぬ'),
        'び' => Some('ぶ'),
        'み' => Some('む'),
        'り' => Some('る'),
        _ => None,
    };
    if let Some(u_kana) = godan_u {
        let prefix = &stem[..stem.len() - last.len_utf8()];
        if !prefix.is_empty() {
            push_unique(out, format!("{prefix}{u_kana}"), orig);
        }
    }

    // Ichidan stem -> stem + る (when stem ends in hiragana).
    if is_hiragana(last) {
        push_unique(out, format!("{stem}る"), orig);
    }
}

fn collect_suffix_candidates(
    word: &str,
    cfg: &DerivedFormsConfig,
    out: &mut Vec<String>,
    orig: &str,
) {
    if cfg.verb_stem_nouns && word.chars().count() >= 2 {
        push_verb_dict_forms_from_stem(word, out, orig);
    }

    if cfg.potential_passive {
        // Godan potential endings: える→う, etc.
        for (suffix, repl) in [
            ("える", "う"),
            ("ける", "く"),
            ("げる", "ぐ"),
            ("せる", "す"),
            ("てる", "つ"),
            ("ねる", "ぬ"),
            ("べる", "ぶ"),
            ("める", "む"),
            ("れる", "る"),
        ] {
            if let Some(stem) = word.strip_suffix(suffix)
                && !stem.is_empty()
            {
                push_unique(out, format!("{stem}{repl}"), orig);
            }
        }

        // Ichidan potential / passive: られる→る, れる→る
        for suffix in ["られる", "れる"] {
            if let Some(stem) = word.strip_suffix(suffix)
                && !stem.is_empty()
            {
                push_unique(out, format!("{stem}る"), orig);
            }
        }

        // Godan passive endings: われる→う, かれる→く, etc.
        for (suffix, repl) in [
            ("われる", "う"),
            ("かれる", "く"),
            ("がれる", "ぐ"),
            ("される", "す"),
            ("たれる", "つ"),
            ("なれる", "ぬ"),
            ("ばれる", "ぶ"),
            ("まれる", "む"),
            ("られる", "る"),
        ] {
            if let Some(stem) = word.strip_suffix(suffix)
                && !stem.is_empty()
            {
                push_unique(out, format!("{stem}{repl}"), orig);
            }
        }
    }

    if cfg.adverbial_forms {
        if let Some(stem) = word.strip_suffix('く')
            && !stem.is_empty()
        {
            push_unique(out, format!("{stem}い"), orig);
        }
        if let Some(stem) = word.strip_suffix('に')
            && !stem.is_empty()
        {
            push_unique(out, stem.to_string(), orig);
        }
        if let Some(stem) = word.strip_suffix("くて")
            && !stem.is_empty()
        {
            push_unique(out, format!("{stem}い"), orig);
        }
        if let Some(stem) = word.strip_suffix("って")
            && !stem.is_empty()
        {
            for repl in ["う", "つ", "る"] {
                push_unique(out, format!("{stem}{repl}"), orig);
            }
        }
        if let Some(stem) = word.strip_suffix("いて")
            && !stem.is_empty()
        {
            push_unique(out, format!("{stem}く"), orig);
        }
        if let Some(stem) = word.strip_suffix("いで")
            && !stem.is_empty()
        {
            push_unique(out, format!("{stem}ぐ"), orig);
        }
        if let Some(stem) = word.strip_suffix("して")
            && !stem.is_empty()
        {
            push_unique(out, format!("{stem}す"), orig);
        }
        if let Some(stem) = word.strip_suffix("んで")
            && !stem.is_empty()
        {
            for repl in ["む", "ぶ", "ぬ"] {
                push_unique(out, format!("{stem}{repl}"), orig);
            }
        }
        if let Some(stem) = word.strip_suffix('て')
            && !stem.is_empty()
        {
            push_unique(out, format!("{stem}る"), orig);
        }
    }

    if cfg.verb_adj_variants {
        if let Some(stem) = word.strip_suffix("せる")
            && !stem.is_empty()
        {
            push_unique(out, format!("{stem}す"), orig);
        }
        if let Some(stem) = word.strip_suffix('す')
            && !stem.is_empty()
        {
            push_unique(out, format!("{stem}せる"), orig);
        }
        if let Some(stem) = word.strip_suffix('い')
            && stem.chars().count() >= 2
        {
            push_unique(out, stem.to_string(), orig);
        }
        if word.chars().count() >= 2
            && (word.ends_with('か') || word.ends_with('さ') || word.ends_with('き'))
        {
            push_unique(out, format!("{word}い"), orig);
        }
    }

    if cfg.appearance_impression {
        for suffix in ["っぽい", "そうだ", "そう", "げ"] {
            if let Some(stem) = word.strip_suffix(suffix)
                && !stem.is_empty()
            {
                push_unique(out, stem.to_string(), orig);
                push_unique(out, format!("{stem}い"), orig);
                push_verb_dict_forms_from_stem(stem, out, orig);
            }
        }
    }

    if cfg.adjective_nouns {
        for suffix in ['さ', 'み'] {
            if let Some(stem) = word.strip_suffix(suffix)
                && !stem.is_empty()
            {
                push_unique(out, format!("{stem}い"), orig);
                push_unique(out, stem.to_string(), orig);
            }
        }
    }

    if cfg.degree {
        for suffix in ["め", "目"] {
            if let Some(stem) = word.strip_suffix(suffix)
                && !stem.is_empty()
            {
                push_unique(out, stem.to_string(), orig);
                push_unique(out, format!("{stem}い"), orig);
            }
        }
        for suffix in ["すぎる", "過ぎる", "すぎ", "過ぎ"] {
            if let Some(stem) = word.strip_suffix(suffix)
                && !stem.is_empty()
            {
                push_unique(out, stem.to_string(), orig);
                push_unique(out, format!("{stem}い"), orig);
                push_verb_dict_forms_from_stem(stem, out, orig);
            }
        }
    }

    if cfg.feelings_tendencies {
        for suffix in ["がる", "がり"] {
            if let Some(stem) = word.strip_suffix(suffix)
                && !stem.is_empty()
            {
                push_unique(out, format!("{stem}い"), orig);
                push_unique(out, stem.to_string(), orig);
            }
        }
    }

    if cfg.tendency {
        for suffix in ["がち", "勝ち", "気味", "ぎみ"] {
            if let Some(stem) = word.strip_suffix(suffix)
                && !stem.is_empty()
            {
                push_unique(out, stem.to_string(), orig);
                push_verb_dict_forms_from_stem(stem, out, orig);
            }
        }
    }
}

/// Returns possible base/dictionary form candidates derived from `word`
/// according to the enabled categories in `cfg`.
pub fn derived_base_candidates(word: &str, cfg: &DerivedFormsConfig) -> Vec<String> {
    if !cfg.enabled || word.is_empty() {
        return Vec::new();
    }

    let mut out = Vec::new();

    if cfg.honorific_prefixes {
        for prefix in ['お', 'ご', '御'] {
            if let Some(rest) = word.strip_prefix(prefix)
                && !rest.is_empty()
            {
                push_unique(&mut out, rest.to_string(), word);
                collect_suffix_candidates(rest, cfg, &mut out, word);
            }
        }
    }

    if cfg.intensifying_ma {
        for prefix in ["真っ", "まっ", "真ん"] {
            if let Some(rest) = word.strip_prefix(prefix)
                && !rest.is_empty()
            {
                push_unique(&mut out, rest.to_string(), word);
                push_unique(&mut out, format!("{rest}い"), word);
            }
        }
    }

    collect_suffix_candidates(word, cfg, &mut out, word);
    out
}

/// Returns `true` if any derived base form candidate for `token` is present in
/// `known_words` or `ignored_words`.
pub fn is_derived_from_known(
    token: &Token,
    known_words: &HashSet<String>,
    ignored_words: &HashSet<String>,
    cfg: &DerivedFormsConfig,
) -> bool {
    if !cfg.enabled {
        return false;
    }

    let matches_any = |word: &str| {
        derived_base_candidates(word, cfg)
            .into_iter()
            .any(|cand| known_words.contains(&cand) || ignored_words.contains(&cand))
    };

    if matches_any(&token.lemma) {
        return true;
    }
    if token.normalized_form != token.lemma && matches_any(&token.normalized_form) {
        return true;
    }
    if token.surface != token.lemma
        && token.surface != token.normalized_form
        && matches_any(&token.surface)
    {
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enabled_cfg() -> DerivedFormsConfig {
        DerivedFormsConfig {
            enabled: true,
            ..Default::default()
        }
    }

    #[test]
    fn returns_empty_when_master_disabled() {
        let cfg = DerivedFormsConfig::default();
        assert!(!cfg.enabled);
        assert!(derived_base_candidates("動き", &cfg).is_empty());
        assert!(derived_base_candidates("お茶", &cfg).is_empty());
    }

    #[test]
    fn covers_all_derived_form_categories() {
        let cfg = enabled_cfg();

        // 1. Verb stem nouns
        assert!(derived_base_candidates("動き", &cfg).contains(&"動く".to_string()));
        // 1-char stem guard
        assert!(derived_base_candidates("見", &cfg).is_empty());

        // 2. お～ / ご～ prefixes
        assert!(derived_base_candidates("お茶", &cfg).contains(&"茶".to_string()));
        assert!(derived_base_candidates("ご飯", &cfg).contains(&"飯".to_string()));
        // Prefix + suffix chaining
        assert!(derived_base_candidates("お願い", &cfg).contains(&"願う".to_string()));

        // 3. Potential / passive forms
        assert!(derived_base_candidates("読める", &cfg).contains(&"読む".to_string()));
        assert!(derived_base_candidates("食べられる", &cfg).contains(&"食べる".to_string()));

        // 4. Adverbial forms
        assert!(derived_base_candidates("詳しく", &cfg).contains(&"詳しい".to_string()));
        assert!(derived_base_candidates("静かに", &cfg).contains(&"静か".to_string()));
        assert!(derived_base_candidates("改めて", &cfg).contains(&"改める".to_string()));

        // 5. Verb and adjective variants
        assert!(derived_base_candidates("済ます", &cfg).contains(&"済ませる".to_string()));
        assert!(derived_base_candidates("済ませる", &cfg).contains(&"済ます".to_string()));

        // 6. Appearance & impression
        assert!(derived_base_candidates("怪しげ", &cfg).contains(&"怪しい".to_string()));
        assert!(derived_base_candidates("子供っぽい", &cfg).contains(&"子供".to_string()));

        // 7. Adjective nouns
        assert!(derived_base_candidates("強さ", &cfg).contains(&"強い".to_string()));
        assert!(derived_base_candidates("深み", &cfg).contains(&"深い".to_string()));

        // 8. Degree
        assert!(derived_base_candidates("多め", &cfg).contains(&"多い".to_string()));
        assert!(derived_base_candidates("食べすぎる", &cfg).contains(&"食べる".to_string()));

        // 9. Feelings & tendencies
        assert!(derived_base_candidates("怖がる", &cfg).contains(&"怖い".to_string()));

        // 10. Tendency
        assert!(derived_base_candidates("遅れがち", &cfg).contains(&"遅れる".to_string()));
        assert!(derived_base_candidates("風邪気味", &cfg).contains(&"風邪".to_string()));

        // 11. Intensifying 真っ～
        assert!(derived_base_candidates("真っ白", &cfg).contains(&"白い".to_string()));
        // Negative test: bare 真 must NOT be stripped
        assert!(!derived_base_candidates("真実", &cfg).contains(&"実".to_string()));
    }

    #[test]
    fn respects_individual_category_toggles() {
        let mut cfg = enabled_cfg();
        cfg.verb_stem_nouns = false;
        assert!(!derived_base_candidates("動き", &cfg).contains(&"動く".to_string()));

        cfg.honorific_prefixes = false;
        assert!(!derived_base_candidates("お茶", &cfg).contains(&"茶".to_string()));
    }
}
