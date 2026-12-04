use std::sync::LazyLock;

use anyhow::{Context, Result};
use regex::Regex;

use super::{SubtitleLine, is_non_spoken_line};

static ASS_OVERRIDE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{[^}]*\}").unwrap());
static DRAWING_MODE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\\p[1-9]").unwrap());
static WS_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());

const NON_DIALOGUE_STYLES: &[&str] = &[
    "sign",
    "title",
    "op",
    "ed",
    "lyric",
    "song",
    "karaoke",
    "credit",
    "staff",
    "note",
    "eyecatch",
];

/// Parses an `.ass` / `.ssa` subtitle string preserving `\n` (from `\N`/`\n`) for filtering.
pub fn parse_ass_raw(input: &str) -> Result<Vec<SubtitleLine>> {
    parse_ass_internal(input, true)
}

/// Parses an `.ass` / `.ssa` subtitle string into cleaned `SubtitleLine` entries.
pub fn parse_ass(input: &str) -> Result<Vec<SubtitleLine>> {
    parse_ass_internal(input, false)
}

fn parse_ass_internal(input: &str, raw_mode: bool) -> Result<Vec<SubtitleLine>> {
    let stripped = input.strip_prefix('\u{feff}').unwrap_or(input);
    let mut in_events = false;
    let mut columns: Vec<String> = Vec::new();
    let mut raw_lines: Vec<SubtitleLine> = Vec::new();

    for line in stripped.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            in_events = trimmed.eq_ignore_ascii_case("[Events]");
            continue;
        }
        if !in_events || trimmed.is_empty() || trimmed.starts_with(';') {
            continue;
        }

        if let Some(fmt) = trimmed.strip_prefix("Format:") {
            columns = fmt
                .split(',')
                .map(|c| c.trim().to_ascii_lowercase())
                .collect();
            continue;
        }

        let Some(payload) = trimmed.strip_prefix("Dialogue:") else {
            continue;
        };

        if columns.is_empty() {
            // Standard ASS v4+ default column order.
            columns = vec![
                "layer", "start", "end", "style", "name", "marginl", "marginr", "marginv",
                "effect", "text",
            ]
            .into_iter()
            .map(String::from)
            .collect();
        }

        let parts: Vec<&str> = payload.splitn(columns.len(), ',').collect();
        if parts.len() < columns.len() {
            continue;
        }

        let col_idx = |name: &str| columns.iter().position(|c| c == name);
        let start_str = col_idx("start").map(|i| parts[i].trim()).unwrap_or("");
        let end_str = col_idx("end").map(|i| parts[i].trim()).unwrap_or("");
        let style = col_idx("style").map(|i| parts[i].trim()).unwrap_or("");
        let raw_text = col_idx("text").map(|i| parts[i]).unwrap_or("");

        if is_non_dialogue_style(style) {
            continue;
        }
        if DRAWING_MODE_RE.is_match(raw_text) {
            continue;
        }

        let start_ms = parse_ass_timestamp(start_str)?;
        let end_ms = parse_ass_timestamp(end_str)?;
        let cleaned = if raw_mode {
            clean_ass_text_raw(raw_text)
        } else {
            clean_ass_text(raw_text)
        };
        if raw_mode {
            if cleaned.is_empty() {
                continue;
            }
        } else if is_non_spoken_line(&cleaned) {
            continue;
        }

        raw_lines.push(SubtitleLine {
            index: 0,
            start_ms,
            end_ms,
            text: cleaned,
        });
    }

    raw_lines.sort_by_key(|l| (l.start_ms, l.end_ms));

    // Deduplicate consecutive identical lines and assign sequential indices.
    let mut result: Vec<SubtitleLine> = Vec::with_capacity(raw_lines.len());
    for mut line in raw_lines {
        if let Some(prev) = result.last()
            && prev.text == line.text
        {
            continue;
        }
        line.index = result.len();
        result.push(line);
    }

    Ok(result)
}

fn is_non_dialogue_style(style: &str) -> bool {
    let lower = style.to_ascii_lowercase();
    NON_DIALOGUE_STYLES.iter().any(|kw| lower.contains(kw))
}

fn clean_ass_text_raw(raw: &str) -> String {
    let no_tags = ASS_OVERRIDE_RE.replace_all(raw, "");
    no_tags
        .replace("\\N", "\n")
        .replace("\\n", "\n")
        .replace("\\h", " ")
        .trim()
        .to_owned()
}

fn clean_ass_text(raw: &str) -> String {
    let no_tags = ASS_OVERRIDE_RE.replace_all(raw, "");
    let replaced = no_tags
        .replace("\\N", " ")
        .replace("\\n", " ")
        .replace("\\h", " ");
    WS_RE.replace_all(replaced.trim(), " ").into_owned()
}

fn parse_ass_timestamp(ts: &str) -> Result<u64> {
    let (hms, cs_str) = ts
        .split_once('.')
        .with_context(|| format!("invalid ASS timestamp (missing centiseconds): {ts}"))?;
    let parts: Vec<&str> = hms.split(':').collect();
    if parts.len() != 3 {
        anyhow::bail!("invalid ASS timestamp (expected H:MM:SS): {ts}");
    }
    let hours: u64 = parts[0].parse().context("invalid ASS hours")?;
    let mins: u64 = parts[1].parse().context("invalid ASS minutes")?;
    let secs: u64 = parts[2].parse().context("invalid ASS seconds")?;
    let cs: u64 = cs_str.parse().context("invalid ASS centiseconds")?;
    Ok((hours * 3600 + mins * 60 + secs) * 1000 + cs * 10)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ass_cleans_tags_and_filters_signs_and_music() {
        let ass = r#"[Script Info]
Title: Test

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Comment: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,これはコメントです
Dialogue: 0,0:00:02.50,0:00:05.00,Sign,,0,0,0,,{\pos(320,100)}東京駅
Dialogue: 0,0:00:03.00,0:00:06.10,Default,,0,0,0,,{\fad(100,100)}{\pos(100,200)}おはよう、\N元気？
Dialogue: 0,0:00:07.00,0:00:08.00,Default,,0,0,0,,{\p1}m 0 0 l 100 0 100 100{\p0}
Dialogue: 0,0:00:09.00,0:00:10.00,Default,,0,0,0,,♪ ♪
Dialogue: 0,0:00:11.00,0:00:13.00,Default,,0,0,0,,そう、そうだね。
"#;
        let parsed = parse_ass(ass).unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].start_ms, 3000);
        assert_eq!(parsed[0].end_ms, 6100);
        assert_eq!(parsed[0].text, "おはよう、 元気？");
        assert_eq!(parsed[1].text, "そう、そうだね。");
    }
}
