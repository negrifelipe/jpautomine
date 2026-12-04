use anyhow::{Context, Result};

use super::{SubtitleLine, clean_subtitle_text, clean_subtitle_text_raw, is_non_spoken_line};

/// Parses an `.srt` subtitle string preserving internal newlines and `{...}` for filtering.
pub fn parse_srt_raw(input: &str) -> Result<Vec<SubtitleLine>> {
    let stripped = input.strip_prefix('\u{feff}').unwrap_or(input);
    let normalized = stripped.replace("\r\n", "\n").replace('\r', "\n");

    let mut lines = Vec::new();
    for block in normalized.split("\n\n") {
        let block_lines: Vec<&str> = block
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        if block_lines.is_empty() {
            continue;
        }

        let (timing_idx, timing_line) = if block_lines[0].contains("-->") {
            (0, block_lines[0])
        } else if block_lines.len() >= 2 && block_lines[1].contains("-->") {
            (1, block_lines[1])
        } else {
            continue;
        };

        let (start_ms, end_ms) = parse_srt_timing_line(timing_line)?;
        let raw_text = block_lines[timing_idx + 1..].join("\n");
        let text = clean_subtitle_text_raw(&raw_text);
        if text.is_empty() {
            continue;
        }

        lines.push(SubtitleLine {
            index: lines.len(),
            start_ms,
            end_ms,
            text,
        });
    }

    Ok(lines)
}

/// Parses an `.srt` subtitle string into normalized `SubtitleLine` entries.
pub fn parse_srt(input: &str) -> Result<Vec<SubtitleLine>> {
    let stripped = input.strip_prefix('\u{feff}').unwrap_or(input);
    let normalized = stripped.replace("\r\n", "\n").replace('\r', "\n");

    let mut lines = Vec::new();
    for block in normalized.split("\n\n") {
        let block_lines: Vec<&str> = block
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        if block_lines.is_empty() {
            continue;
        }

        let (timing_idx, timing_line) = if block_lines[0].contains("-->") {
            (0, block_lines[0])
        } else if block_lines.len() >= 2 && block_lines[1].contains("-->") {
            (1, block_lines[1])
        } else {
            continue;
        };

        let (start_ms, end_ms) = parse_srt_timing_line(timing_line)?;
        let raw_text = block_lines[timing_idx + 1..].join(" ");
        let text = clean_subtitle_text(&raw_text);
        if is_non_spoken_line(&text) {
            continue;
        }

        lines.push(SubtitleLine {
            index: lines.len(),
            start_ms,
            end_ms,
            text,
        });
    }

    Ok(lines)
}

fn parse_srt_timing_line(line: &str) -> Result<(u64, u64)> {
    let (start_raw, end_raw) = line
        .split_once("-->")
        .with_context(|| format!("invalid SRT timing line: {line}"))?;
    let start_ms = parse_srt_timestamp(start_raw.trim())?;
    let end_ms = parse_srt_timestamp(
        end_raw
            .split_whitespace()
            .next()
            .unwrap_or(end_raw)
            .trim(),
    )?;
    Ok((start_ms, end_ms))
}

fn parse_srt_timestamp(ts: &str) -> Result<u64> {
    let ts = ts.replace(',', ".");
    let (hms, ms_str) = ts
        .split_once('.')
        .with_context(|| format!("invalid SRT timestamp (missing ms): {ts}"))?;
    let parts: Vec<&str> = hms.split(':').collect();
    if parts.len() != 3 {
        anyhow::bail!("invalid SRT timestamp (expected HH:MM:SS): {ts}");
    }
    let hours: u64 = parts[0].parse().context("invalid SRT hours")?;
    let mins: u64 = parts[1].parse().context("invalid SRT minutes")?;
    let secs: u64 = parts[2].parse().context("invalid SRT seconds")?;
    let ms: u64 = ms_str.parse().context("invalid SRT milliseconds")?;
    Ok((hours * 3600 + mins * 60 + secs) * 1000 + ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_bom_crlf_and_ruby_tags() {
        let srt = "\u{feff}1\r\n00:00:01,500 --> 00:00:04,250\r\n<ruby>今日<rt>きょう</rt></ruby>は<i>いい天気</i>ですね。\r\n\r\n2\r\n00:00:05,000 --> 00:00:06,000\r\n♪ ♪ ♪\r\n\r\n3\r\n00:00:07,000 --> 00:00:09,000\r\n行こう！\r\n";
        let parsed = parse_srt(srt).unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].start_ms, 1500);
        assert_eq!(parsed[0].end_ms, 4250);
        assert_eq!(parsed[0].text, "今日はいい天気ですね。");
        assert_eq!(parsed[1].index, 1);
        assert_eq!(parsed[1].text, "行こう！");
    }
}
