use std::sync::LazyLock;

use anyhow::{Context, Result};
use regex::Regex;

use crate::config::SubtitleFilterConfig;

use super::{SubtitleLine, is_non_spoken_line};

pub const CONTINUATION_ARROWS: &[char] =
    &['➨', '➡', '➔', '➜', '➝', '➞', '➟', '➠', '➤', '➥', '→'];
pub const MUSIC_SYMBOLS: &[char] = &['♪', '♫', '♬', '♩', '♭', '♯', '🎵', '🎶'];
pub const DIALOGUE_BRACKETS: &[char] =
    &['《', '》', '〈', '〉', '≪', '≫', '＞', '＜', '「', '」', '『', '』'];

static PAREN_ASCII_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\([^()]*\)").unwrap());
static PAREN_FULL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"（[^（）]*）").unwrap());
static BRACKET_ASCII_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[[^\[\]]*\]").unwrap());
static BRACKET_FULL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"［[^［］]*］").unwrap());
static CURLY_ASCII_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{[^{}]*\}").unwrap());
static CURLY_FULL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"｛[^｛｝]*｝").unwrap());

pub fn validate_custom_regexes(patterns: &[String]) -> Result<Vec<Regex>> {
    let mut compiled = Vec::new();
    for pat in patterns {
        let trimmed = pat.trim();
        if trimmed.is_empty() {
            continue;
        }
        let re = Regex::new(trimmed)
            .with_context(|| format!("invalid custom subtitle regex '{trimmed}'"))?;
        compiled.push(re);
    }
    Ok(compiled)
}

fn strip_paired(mut text: String, re_a: &Regex, re_b: &Regex) -> String {
    for _ in 0..3 {
        let next = re_a.replace_all(&text, "");
        let next = re_b.replace_all(&next, "").into_owned();
        if next == text {
            break;
        }
        text = next;
    }
    text
}

fn is_japanese_or_cjk(c: char) -> bool {
    ('\u{3040}'..='\u{309F}').contains(&c)
        || ('\u{30A0}'..='\u{30FF}').contains(&c)
        || ('\u{4E00}'..='\u{9FFF}').contains(&c)
        || ('\u{3400}'..='\u{4DBF}').contains(&c)
        || ('\u{FF00}'..='\u{FFEF}').contains(&c)
}

fn is_all_uppercase_ascii_line(line: &str) -> bool {
    let mut upper = 0usize;
    let mut lower = 0usize;
    for c in line.chars() {
        if is_japanese_or_cjk(c) {
            return false;
        }
        if c.is_ascii_uppercase() {
            upper += 1;
        } else if c.is_ascii_lowercase() {
            lower += 1;
        }
    }
    upper >= 2 && lower == 0
}

fn normalize_horizontal_ws(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut prev_space = false;
    for c in line.trim().chars() {
        if c == ' ' || c == '\t' || c == '\u{3000}' {
            if !prev_space && !out.is_empty() {
                out.push(' ');
            }
            prev_space = true;
        } else {
            prev_space = false;
            out.push(c);
        }
    }
    out.trim().to_string()
}

fn ends_with_continuation_arrow(text: &str) -> bool {
    text.trim_end()
        .chars()
        .last()
        .is_some_and(|c| CONTINUATION_ARROWS.contains(&c))
}

fn strip_trailing_continuation_arrows(text: &str) -> String {
    text.trim_end()
        .trim_end_matches(|c: char| CONTINUATION_ARROWS.contains(&c) || c.is_whitespace())
        .to_string()
}

fn merge_continuation_cues(
    lines: Vec<SubtitleLine>,
    max_gap_ms: u64,
) -> Vec<SubtitleLine> {
    let mut merged: Vec<SubtitleLine> = Vec::with_capacity(lines.len());
    let mut iter = lines.into_iter().peekable();

    while let Some(mut cur) = iter.next() {
        while ends_with_continuation_arrow(&cur.text) {
            let Some(next) = iter.peek() else {
                break;
            };
            if next.start_ms.saturating_sub(cur.end_ms) > max_gap_ms {
                break;
            }
            let next = iter.next().unwrap();
            let prefix = strip_trailing_continuation_arrows(&cur.text);
            if prefix.is_empty() {
                cur.text = next.text;
            } else if next.text.trim().is_empty() {
                cur.text = prefix;
            } else {
                cur.text = format!("{prefix}\n{}", next.text);
            }
            cur.end_ms = cur.end_ms.max(next.end_ms);
        }
        merged.push(cur);
    }

    merged
}

pub fn apply_subtitle_filters(
    lines: Vec<SubtitleLine>,
    cfg: &SubtitleFilterConfig,
) -> Result<Vec<SubtitleLine>> {
    let custom_regexes = validate_custom_regexes(&cfg.custom_regex)?;

    let cues = if cfg.merge_continuation_cues {
        merge_continuation_cues(lines, cfg.merge_continuation_max_gap_ms)
    } else {
        lines
    };

    let mut out = Vec::with_capacity(cues.len());
    for mut cue in cues {
        if cfg.skip_music_lines && cue.text.chars().any(|c| MUSIC_SYMBOLS.contains(&c)) {
            continue;
        }

        let mut text = cue.text;
        if cfg.remove_parentheses {
            text = strip_paired(text, &PAREN_ASCII_RE, &PAREN_FULL_RE);
        }
        if cfg.remove_square_brackets {
            text = strip_paired(text, &BRACKET_ASCII_RE, &BRACKET_FULL_RE);
        }
        if cfg.remove_curly_braces {
            text = strip_paired(text, &CURLY_ASCII_RE, &CURLY_FULL_RE);
        }
        if cfg.remove_dialogue_brackets {
            text.retain(|c| !DIALOGUE_BRACKETS.contains(&c));
        }
        if cfg.remove_music_symbols {
            text.retain(|c| !MUSIC_SYMBOLS.contains(&c));
        }
        if cfg.remove_continuation_symbols {
            text.retain(|c| !CONTINUATION_ARROWS.contains(&c));
        }
        if cfg.remove_all_uppercase {
            let kept: Vec<&str> = text
                .split('\n')
                .filter(|line| !is_all_uppercase_ascii_line(line))
                .collect();
            text = kept.join("\n");
        }
        for re in &custom_regexes {
            text = re.replace_all(&text, "").into_owned();
        }

        let sub_lines: Vec<String> = text
            .split('\n')
            .map(normalize_horizontal_ws)
            .filter(|l| !l.is_empty())
            .collect();

        let final_text = if cfg.merge_multiline {
            let mut joined = String::new();
            for part in sub_lines {
                if joined.is_empty() {
                    joined = part;
                } else {
                    let prev_jp = joined.chars().last().is_some_and(is_japanese_or_cjk);
                    let next_jp = part.chars().next().is_some_and(is_japanese_or_cjk);
                    if !prev_jp && !next_jp {
                        joined.push(' ');
                    }
                    joined.push_str(&part);
                }
            }
            joined
        } else {
            sub_lines.join("\n")
        };

        if is_non_spoken_line(&final_text) {
            continue;
        }

        cue.index = out.len();
        cue.text = final_text;
        out.push(cue);
    }

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::subtitles::{SubtitleFormat, parse_subtitle_str_with_config};

    #[test]
    fn merges_kurumi_continuation_cues_and_cleans_brackets() {
        let srt = "\
13
00:02:28,015 --> 00:02:33,520
《あの頃　ニュースは
１００年に一度の大不況だとか➨

14
00:02:33,520 --> 00:02:39,359
世界的金融危機だとか
そんな話題ばかりで…。

15
00:02:39,359 --> 00:02:42,362
中学生だった私には➨

16
00:02:42,362 --> 00:02:47,701
意味が分からなかったし
興味もなかった》
";
        let cfg = SubtitleFilterConfig::default();
        let parsed = parse_subtitle_str_with_config(srt, SubtitleFormat::Srt, &cfg).unwrap();
        assert_eq!(parsed.len(), 2);

        assert_eq!(parsed[0].start_ms, 148_015);
        assert_eq!(parsed[0].end_ms, 159_359);
        assert_eq!(
            parsed[0].text,
            "あの頃 ニュースは１００年に一度の大不況だとか世界的金融危機だとかそんな話題ばかりで…。"
        );

        assert_eq!(parsed[1].start_ms, 159_359);
        assert_eq!(parsed[1].end_ms, 167_701);
        assert_eq!(
            parsed[1].text,
            "中学生だった私には意味が分からなかったし興味もなかった"
        );
    }

    #[test]
    fn applies_individual_cleaning_rules_and_preserves_mixed_jp_ascii() {
        let srt = "\
1
00:00:01,000 --> 00:00:03,000
（くるみ）おはよう[拍手]{note}

2
00:00:04,000 --> 00:00:06,000
OPENING THEME
FX戦士くるみちゃん

3
00:00:07,000 --> 00:00:09,000
♪ 歌うよ ♪
";
        let cfg = SubtitleFilterConfig::default();
        let parsed = parse_subtitle_str_with_config(srt, SubtitleFormat::Srt, &cfg).unwrap();
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0].text, "おはよう");
        assert_eq!(parsed[1].text, "FX戦士くるみちゃん");
        assert_eq!(parsed[2].text, "歌うよ");

        let mut skip_music_cfg = cfg.clone();
        skip_music_cfg.skip_music_lines = true;
        let parsed_skip =
            parse_subtitle_str_with_config(srt, SubtitleFormat::Srt, &skip_music_cfg).unwrap();
        assert_eq!(parsed_skip.len(), 2);
    }

    #[test]
    fn supports_multiline_preserve_gap_cutoff_and_custom_regex() {
        let srt = "\
1
00:00:01,000 --> 00:00:02,000
一行目➨

2
00:00:10,000 --> 00:00:12,000
二行目
三行目
";
        let mut cfg = SubtitleFilterConfig::default();
        cfg.merge_multiline = false;
        cfg.merge_continuation_max_gap_ms = 2000;
        cfg.custom_regex = vec![r"三行目".to_string()];

        let parsed = parse_subtitle_str_with_config(srt, SubtitleFormat::Srt, &cfg).unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].text, "一行目");
        assert_eq!(parsed[1].text, "二行目");

        let mut bad_cfg = cfg.clone();
        bad_cfg.custom_regex = vec!["[unclosed".to_string()];
        assert!(parse_subtitle_str_with_config(srt, SubtitleFormat::Srt, &bad_cfg).is_err());
    }
}
