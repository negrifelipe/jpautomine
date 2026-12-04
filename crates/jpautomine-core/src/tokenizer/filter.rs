use super::Token;

const EXCLUDED_POS0: &[&str] = &["助詞", "助動詞", "補助記号", "記号", "感動詞", "空白"];

/// Returns `true` if `token` is a content word suitable for vocabulary mining.
pub fn is_content_token(token: &Token, exclude_proper_nouns: bool) -> bool {
    if token.lemma.trim().is_empty() {
        return false;
    }

    let pos0 = token.pos.first().map(|s| s.as_str()).unwrap_or("");
    if EXCLUDED_POS0.contains(&pos0) {
        return false;
    }

    if exclude_proper_nouns && token.pos.get(1).map(|s| s.as_str()) == Some("固有名詞") {
        return false;
    }

    token.surface.chars().any(is_japanese_char)
}

fn is_japanese_char(c: char) -> bool {
    ('\u{3040}'..='\u{309F}').contains(&c) // Hiragana
        || ('\u{30A0}'..='\u{30FF}').contains(&c) // Katakana
        || ('\u{4E00}'..='\u{9FFF}').contains(&c) // CJK Unified Ideographs
        || ('\u{3400}'..='\u{4DBF}').contains(&c) // CJK Extension A
}

/// Escapes HTML special characters (`&`, `<`, `>`, `"`, `'`).
pub fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}

/// Wraps the exact surface occurrence of `token` in `sentence` with `<b>...</b>`,
/// HTML-escaping all surrounding and target text.
pub fn highlight_token_in_sentence(sentence: &str, token: &Token) -> String {
    if token.byte_start < token.byte_end
        && token.byte_end <= sentence.len()
        && sentence.is_char_boundary(token.byte_start)
        && sentence.is_char_boundary(token.byte_end)
    {
        let before = &sentence[..token.byte_start];
        let target = &sentence[token.byte_start..token.byte_end];
        let after = &sentence[token.byte_end..];
        return format!(
            "{}<b>{}</b>{}",
            escape_html(before),
            escape_html(target),
            escape_html(after)
        );
    }

    if token.char_start < token.char_end {
        let mut char_indices = sentence.char_indices();
        let start_byte = char_indices.nth(token.char_start).map(|(i, _)| i);
        let end_byte = if token.char_end == sentence.chars().count() {
            Some(sentence.len())
        } else {
            sentence.char_indices().nth(token.char_end).map(|(i, _)| i)
        };
        if let (Some(sb), Some(eb)) = (start_byte, end_byte)
            && sb < eb
        {
            return format!(
                "{}<b>{}</b>{}",
                escape_html(&sentence[..sb]),
                escape_html(&sentence[sb..eb]),
                escape_html(&sentence[eb..])
            );
        }
    }

    if !token.surface.is_empty()
        && let Some(pos) = sentence.find(&token.surface)
    {
        let end = pos + token.surface.len();
        return format!(
            "{}<b>{}</b>{}",
            escape_html(&sentence[..pos]),
            escape_html(&sentence[pos..end]),
            escape_html(&sentence[end..])
        );
    }

    escape_html(sentence)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_token(surface: &str, pos: &[&str], byte_start: usize, byte_end: usize) -> Token {
        Token {
            surface: surface.into(),
            lemma: surface.into(),
            normalized_form: surface.into(),
            reading_katakana: String::new(),
            reading_hiragana: String::new(),
            pos: pos.iter().map(|s| s.to_string()).collect(),
            char_start: 0,
            char_end: 0,
            byte_start,
            byte_end,
        }
    }

    #[test]
    fn filters_particles_auxiliaries_symbols_and_proper_nouns() {
        assert!(!is_content_token(&make_token("は", &["助詞"], 0, 3), true));
        assert!(!is_content_token(&make_token("ます", &["助動詞"], 0, 6), true));
        assert!(!is_content_token(&make_token("。", &["補助記号"], 0, 3), true));
        assert!(!is_content_token(&make_token("ああ", &["感動詞"], 0, 6), true));
        assert!(!is_content_token(
            &make_token("田中", &["名詞", "固有名詞"], 0, 6),
            true
        ));
        assert!(is_content_token(
            &make_token("田中", &["名詞", "固有名詞"], 0, 6),
            false
        ));
        assert!(is_content_token(
            &make_token("食べる", &["動詞", "一般"], 0, 9),
            true
        ));
        assert!(!is_content_token(
            &make_token("OK", &["名詞", "普通名詞"], 0, 2),
            true
        ));
    }

    #[test]
    fn highlights_exact_byte_range_and_escapes_html() {
        let sentence = "今日<昨日>と今日";
        // Second "今日" starts after "今日<昨日>と"
        let prefix = "今日<昨日>と";
        let start = prefix.len();
        let end = start + "今日".len();
        let tok = make_token("今日", &["名詞"], start, end);
        assert_eq!(
            highlight_token_in_sentence(sentence, &tok),
            "今日&lt;昨日&gt;と<b>今日</b>"
        );
    }
}
