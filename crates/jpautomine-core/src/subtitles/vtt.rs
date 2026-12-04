use anyhow::{Context, Result};

use super::{SubtitleLine, clean_subtitle_text, clean_subtitle_text_raw, is_non_spoken_line};

/// Parses a WebVTT (`.vtt`) subtitle string preserving internal newlines and `{...}` for filtering.
pub fn parse_vtt_raw(input: &str) -> Result<Vec<SubtitleLine>> {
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

        let first = block_lines[0];
        if first.starts_with("WEBVTT")
            || first.starts_with("NOTE")
            || first.starts_with("STYLE")
            || first.starts_with("REGION")
        {
            continue;
        }

        let (timing_idx, timing_line) = if block_lines[0].contains("-->") {
            (0, block_lines[0])
        } else if block_lines.len() >= 2 && block_lines[1].contains("-->") {
            (1, block_lines[1])
        } else {
            continue;
        };

        let (start_ms, end_ms) = parse_vtt_timing_line(timing_line)?;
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

/// Parses a WebVTT (`.vtt`) subtitle string into normalized `SubtitleLine` entries.
pub fn parse_vtt(input: &str) -> Result<Vec<SubtitleLine>> {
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

        let first = block_lines[0];
        if first.starts_with("WEBVTT")
            || first.starts_with("NOTE")
            || first.starts_with("STYLE")
            || first.starts_with("REGION")
        {
            continue;
        }

        let (timing_idx, timing_line) = if block_lines[0].contains("-->") {
            (0, block_lines[0])
        } else if block_lines.len() >= 2 && block_lines[1].contains("-->") {
            (1, block_lines[1])
        } else {
            continue;
        };

        let (start_ms, end_ms) = parse_vtt_timing_line(timing_line)?;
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

fn parse_vtt_timing_line(line: &str) -> Result<(u64, u64)> {
    let (start_raw, end_raw) = line
        .split_once("-->")
        .with_context(|| format!("invalid VTT timing line: {line}"))?;
    let start_ms = parse_vtt_timestamp(start_raw.trim())?;
    let end_ms = parse_vtt_timestamp(
        end_raw
            .split_whitespace()
            .next()
            .unwrap_or(end_raw)
            .trim(),
    )?;
    Ok((start_ms, end_ms))
}

fn parse_vtt_timestamp(ts: &str) -> Result<u64> {
    let (hms, ms_str) = ts
        .split_once('.')
        .with_context(|| format!("invalid VTT timestamp (missing ms): {ts}"))?;
    let parts: Vec<&str> = hms.split(':').collect();
    let (hours, mins, secs) = match parts.len() {
        2 => (
            0u64,
            parts[0].parse::<u64>().context("invalid VTT minutes")?,
            parts[1].parse::<u64>().context("invalid VTT seconds")?,
        ),
        3 => (
            parts[0].parse::<u64>().context("invalid VTT hours")?,
            parts[1].parse::<u64>().context("invalid VTT minutes")?,
            parts[2].parse::<u64>().context("invalid VTT seconds")?,
        ),
        _ => anyhow::bail!("invalid VTT timestamp: {ts}"),
    };
    let ms: u64 = ms_str.parse().context("invalid VTT milliseconds")?;
    Ok((hours * 3600 + mins * 60 + secs) * 1000 + ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_vtt_with_notes_styles_and_short_timestamps() {
        let vtt = "WEBVTT\n\nSTYLE\n::cue { color: white; }\n\nNOTE comment block\n\ncue-1\n01:02.500 --> 01:05.000 align:start\n<c>学校</c>に行く。\n\n00:02:00.100 --> 00:02:03.200\n<ruby>本<rt>ほん</rt></ruby>を読む。\n";
        let parsed = parse_vtt(vtt).unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].start_ms, 62_500);
        assert_eq!(parsed[0].end_ms, 65_000);
        assert_eq!(parsed[0].text, "学校に行く。");
        assert_eq!(parsed[1].start_ms, 120_100);
        assert_eq!(parsed[1].text, "本を読む。");
    }
}
