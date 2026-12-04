pub mod ass;
pub mod extract;
pub mod filter;
pub mod srt;
pub mod sync;
pub mod vtt;

use std::path::Path;
use std::sync::LazyLock;
use anyhow::{Context, Result};
use regex::Regex;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubtitleFormat {
    Srt,
    Vtt,
    Ass,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubtitleLine {
    pub index: usize,
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

static RT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<rt\b[^>]*>.*?</rt>").unwrap());
static HTML_TAG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").unwrap());
static ASS_TAG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{[^}]*\}").unwrap());
static WS_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());

/// Normalizes subtitle text by removing furigana `<rt>` blocks, HTML tags,
/// ASS override tags, and collapsing whitespace.
pub(crate) fn clean_subtitle_text(raw: &str) -> String {
    let no_rt = RT_RE.replace_all(raw, "");
    let no_html = HTML_TAG_RE.replace_all(&no_rt, "");
    let no_ass = ASS_TAG_RE.replace_all(&no_html, "");
    let replaced = no_ass.replace(['\r', '\n'], " ");
    WS_RE.replace_all(replaced.trim(), " ").into_owned()
}

/// Strips `<rt>` furigana and HTML tags while preserving internal `\n` and `{...}`
/// so `SubtitleFilterConfig` can apply user-configured rules.
pub(crate) fn clean_subtitle_text_raw(raw: &str) -> String {
    let no_rt = RT_RE.replace_all(raw, "");
    let no_html = HTML_TAG_RE.replace_all(&no_rt, "");
    no_html.replace("\r\n", "\n").replace('\r', "\n").trim().to_owned()
}

/// Returns `true` if a cleaned subtitle line is empty or consists solely of
/// non-spoken symbols (e.g. music notes `♪`, `♫`, punctuation, whitespace).
pub(crate) fn is_non_spoken_line(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return true;
    }
    let has_spoken_char = trimmed.chars().any(|c| {
        c.is_alphanumeric()
            || ('\u{3040}'..='\u{309F}').contains(&c) // Hiragana
            || ('\u{30A0}'..='\u{30FF}').contains(&c) // Katakana
            || ('\u{4E00}'..='\u{9FFF}').contains(&c) // CJK Unified Ideographs
            || ('\u{3400}'..='\u{4DBF}').contains(&c) // CJK Ext A
    });
    !has_spoken_char
}

/// Parses subtitle content according to `format`.
pub fn parse_subtitle_str(content: &str, format: SubtitleFormat) -> Result<Vec<SubtitleLine>> {
    match format {
        SubtitleFormat::Srt => srt::parse_srt(content),
        SubtitleFormat::Vtt => vtt::parse_vtt(content),
        SubtitleFormat::Ass => ass::parse_ass(content),
    }
}

/// Detects subtitle format from file extension and parses the file.
pub fn parse_subtitle_file(path: &Path) -> Result<Vec<SubtitleLine>> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let format = match ext.as_str() {
        "srt" => SubtitleFormat::Srt,
        "vtt" => SubtitleFormat::Vtt,
        "ass" | "ssa" => SubtitleFormat::Ass,
        other => anyhow::bail!("unsupported subtitle extension: .{other}"),
    };
    let content = std::fs::read_to_string(path)
        .with_context(|| format!("failed to read subtitle file {}", path.display()))?;
    parse_subtitle_str(&content, format)
}

/// Parses subtitle content and applies `SubtitleFilterConfig` cleaning & cue merging.
pub fn parse_subtitle_str_with_config(
    content: &str,
    format: SubtitleFormat,
    cfg: &crate::config::SubtitleFilterConfig,
) -> Result<Vec<SubtitleLine>> {
    let raw_lines = match format {
        SubtitleFormat::Srt => srt::parse_srt_raw(content)?,
        SubtitleFormat::Vtt => vtt::parse_vtt_raw(content)?,
        SubtitleFormat::Ass => ass::parse_ass_raw(content)?,
    };
    filter::apply_subtitle_filters(raw_lines, cfg)
}

/// Detects subtitle format from file extension, parses it, and applies `SubtitleFilterConfig`.
pub fn parse_subtitle_file_with_config(
    path: &Path,
    cfg: &crate::config::SubtitleFilterConfig,
) -> Result<Vec<SubtitleLine>> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let format = match ext.as_str() {
        "srt" => SubtitleFormat::Srt,
        "vtt" => SubtitleFormat::Vtt,
        "ass" | "ssa" => SubtitleFormat::Ass,
        other => anyhow::bail!("unsupported subtitle extension: .{other}"),
    };
    let content = std::fs::read_to_string(path)
        .with_context(|| format!("failed to read subtitle file {}", path.display()))?;
    parse_subtitle_str_with_config(&content, format, cfg)
}
