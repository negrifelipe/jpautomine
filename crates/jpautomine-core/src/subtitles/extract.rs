use std::path::Path;

use anyhow::{Context, Result};
use serde::Deserialize;
use tokio::process::Command;

use super::{SubtitleFormat, SubtitleLine};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubtitleTrackInfo {
    pub stream_index: usize,
    pub codec_name: String,
    pub language: Option<String>,
    pub title: Option<String>,
    pub is_forced: bool,
}

#[derive(Debug, Deserialize)]
struct FfprobeOutput {
    #[serde(default)]
    streams: Vec<FfprobeStream>,
}

#[derive(Debug, Deserialize)]
struct FfprobeStream {
    index: usize,
    #[serde(default)]
    codec_name: String,
    #[serde(default)]
    tags: Option<FfprobeTags>,
    #[serde(default)]
    disposition: Option<FfprobeDisposition>,
}

#[derive(Debug, Deserialize)]
struct FfprobeTags {
    language: Option<String>,
    title: Option<String>,
}

#[derive(Debug, Deserialize)]
struct FfprobeDisposition {
    #[serde(default)]
    forced: i32,
}

pub fn parse_ffprobe_json(json_str: &str) -> Result<Vec<SubtitleTrackInfo>> {
    let parsed: FfprobeOutput =
        serde_json::from_str(json_str).context("failed to parse ffprobe JSON output")?;
    Ok(parsed
        .streams
        .into_iter()
        .map(|s| {
            let (language, title) = match s.tags {
                Some(t) => (t.language, t.title),
                None => (None, None),
            };
            let is_forced = s.disposition.is_some_and(|d| d.forced != 0);
            SubtitleTrackInfo {
                stream_index: s.index,
                codec_name: s.codec_name.to_ascii_lowercase(),
                language,
                title,
                is_forced,
            }
        })
        .collect())
}

fn codec_to_format(codec: &str) -> Option<(SubtitleFormat, &'static str)> {
    match codec {
        "ass" | "ssa" => Some((SubtitleFormat::Ass, "ass")),
        "subrip" | "srt" | "mov_text" | "text" => Some((SubtitleFormat::Srt, "srt")),
        "webvtt" => Some((SubtitleFormat::Vtt, "webvtt")),
        _ => None,
    }
}

fn codec_rank(codec: &str) -> u8 {
    match codec {
        "ass" | "ssa" => 3,
        "subrip" | "srt" => 2,
        "webvtt" => 1,
        _ => 0,
    }
}

fn is_japanese_lang(lang: &str) -> bool {
    matches!(
        lang.trim().to_ascii_lowercase().as_str(),
        "jpn" | "ja" | "jp" | "japanese"
    )
}

fn is_japanese_title(title: &str) -> bool {
    let lower = title.to_ascii_lowercase();
    lower.contains("japanese") || lower.contains("jpn") || title.contains("日本語")
}

fn is_sign_or_song_title(title: &str) -> bool {
    let lower = title.to_ascii_lowercase();
    lower.contains("sign")
        || lower.contains("song")
        || lower.contains("lyric")
        || lower.contains("karaoke")
        || lower.contains("forced")
}

/// Selects the best Japanese text subtitle track from probed streams.
pub fn select_best_japanese_track(tracks: &[SubtitleTrackInfo]) -> Result<&SubtitleTrackInfo> {
    if tracks.is_empty() {
        anyhow::bail!("no subtitle tracks found in video");
    }

    let text_tracks: Vec<&SubtitleTrackInfo> = tracks
        .iter()
        .filter(|t| codec_to_format(&t.codec_name).is_some())
        .collect();

    if text_tracks.is_empty() {
        anyhow::bail!(
            "only bitmap subtitle tracks (e.g. PGS/VobSub) were found; please provide an external .ass/.srt/.vtt file"
        );
    }

    let jp_tracks: Vec<&SubtitleTrackInfo> = text_tracks
        .iter()
        .copied()
        .filter(|t| {
            t.language.as_deref().is_some_and(is_japanese_lang)
                || t.title.as_deref().is_some_and(is_japanese_title)
        })
        .collect();

    let candidates = if !jp_tracks.is_empty() {
        jp_tracks
    } else {
        let any_tagged = text_tracks.iter().any(|t| t.language.is_some());
        if any_tagged {
            anyhow::bail!("no Japanese subtitle track found in video");
        }
        text_tracks
    };

    candidates
        .into_iter()
        .max_by_key(|t| {
            let not_forced = !t.is_forced;
            let not_signs = !t.title.as_deref().is_some_and(is_sign_or_song_title);
            (not_forced, not_signs, codec_rank(&t.codec_name))
        })
        .context("failed to select subtitle track")
}

/// Selects the best dialogue text subtitle track of any language to use as a sync reference.
pub fn select_best_reference_track(tracks: &[SubtitleTrackInfo]) -> Option<&SubtitleTrackInfo> {
    tracks
        .iter()
        .filter(|t| codec_to_format(&t.codec_name).is_some())
        .max_by_key(|t| {
            let not_forced = !t.is_forced;
            let not_signs = !t.title.as_deref().is_some_and(is_sign_or_song_title);
            let is_en_or_jp = t.language.as_deref().is_some_and(|l| {
                let lower = l.trim().to_ascii_lowercase();
                matches!(lower.as_str(), "eng" | "en" | "english") || is_japanese_lang(&lower)
            });
            (not_forced, not_signs, is_en_or_jp, codec_rank(&t.codec_name))
        })
}

/// Probes `video_path` and extracts the best dialogue text track as a sync reference.
pub async fn extract_reference_subtitles(
    video_path: &Path,
) -> Result<Option<(String, Vec<SubtitleLine>)>> {
    let tracks = match probe_subtitle_tracks(video_path).await {
        Ok(t) => t,
        Err(_) => return Ok(None),
    };
    let Some(track) = select_best_reference_track(&tracks) else {
        return Ok(None);
    };
    let Some((format, ffmpeg_fmt)) = codec_to_format(&track.codec_name) else {
        return Ok(None);
    };

    let temp_dir = tempfile::tempdir().context("failed to create temp dir for reference sub")?;
    let out_path = temp_dir.path().join(format!("ref.{ffmpeg_fmt}"));
    let map_arg = format!("0:{}", track.stream_index);

    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-y", "-v", "error", "-i"])
        .arg(video_path)
        .args(["-map", &map_arg, "-f", ffmpeg_fmt])
        .arg(&out_path)
        .stdin(std::process::Stdio::null());
    crate::media::apply_no_window(&mut cmd);
    let output = cmd
        .output()
        .await
        .context("failed to execute ffmpeg for reference subtitle extraction")?;

    if !output.status.success() {
        return Ok(None);
    }

    let content = std::fs::read_to_string(&out_path)
        .context("failed to read extracted reference subtitle file")?;
    let lines = super::parse_subtitle_str(&content, format)?;
    let lang = track.language.as_deref().unwrap_or("und");
    let label = format!("embedded track #{} ({lang})", track.stream_index);
    Ok(Some((label, lines)))
}

/// Probes embedded subtitle streams in `video_path` using `ffprobe`.
pub async fn probe_subtitle_tracks(video_path: &Path) -> Result<Vec<SubtitleTrackInfo>> {
    let mut cmd = Command::new("ffprobe");
    cmd.args([
        "-v",
        "quiet",
        "-print_format",
        "json",
        "-show_streams",
        "-select_streams",
        "s",
    ])
    .arg(video_path)
    .stdin(std::process::Stdio::null());
    crate::media::apply_no_window(&mut cmd);
    let output = cmd
        .output()
        .await
        .context("failed to execute ffprobe (is ffmpeg/ffprobe installed on PATH?)")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        anyhow::bail!("ffprobe failed on {}: {}", video_path.display(), stderr);
    }

    let json_str = String::from_utf8_lossy(&output.stdout);
    parse_ffprobe_json(&json_str)
}

/// Extracts and parses the best embedded Japanese subtitle track from `video_path`.
pub async fn extract_embedded_subtitles(video_path: &Path) -> Result<Vec<SubtitleLine>> {
    extract_embedded_subtitles_with_config(
        video_path,
        &crate::config::SubtitleFilterConfig::default(),
    )
    .await
}

pub async fn extract_embedded_subtitles_with_config(
    video_path: &Path,
    cfg: &crate::config::SubtitleFilterConfig,
) -> Result<Vec<SubtitleLine>> {
    let tracks = probe_subtitle_tracks(video_path).await?;
    let track = select_best_japanese_track(&tracks)?;
    let (format, ffmpeg_fmt) = codec_to_format(&track.codec_name)
        .context("selected track has unsupported subtitle codec")?;

    let temp_dir = tempfile::tempdir().context("failed to create temp dir for subtitle extraction")?;
    let out_path = temp_dir.path().join(format!("extracted.{ffmpeg_fmt}"));
    let map_arg = format!("0:{}", track.stream_index);

    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-y", "-v", "error", "-i"])
        .arg(video_path)
        .args(["-map", &map_arg, "-f", ffmpeg_fmt])
        .arg(&out_path)
        .stdin(std::process::Stdio::null());
    crate::media::apply_no_window(&mut cmd);
    let output = cmd
        .output()
        .await
        .context("failed to execute ffmpeg for subtitle extraction")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        anyhow::bail!("ffmpeg subtitle extraction failed: {stderr}");
    }

    let content = std::fs::read_to_string(&out_path)
        .context("failed to read extracted temporary subtitle file")?;
    super::parse_subtitle_str_with_config(&content, format, cfg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_japanese_ass_over_english_and_forced() {
        let json = r#"{
            "streams": [
                {"index": 2, "codec_name": "subrip", "tags": {"language": "eng"}, "disposition": {"forced": 0}},
                {"index": 3, "codec_name": "ass", "tags": {"language": "jpn", "title": "Signs"}, "disposition": {"forced": 1}},
                {"index": 4, "codec_name": "ass", "tags": {"language": "jpn", "title": "Dialogue"}, "disposition": {"forced": 0}}
            ]
        }"#;
        let tracks = parse_ffprobe_json(json).unwrap();
        let best = select_best_japanese_track(&tracks).unwrap();
        assert_eq!(best.stream_index, 4);
    }

    #[test]
    fn errors_when_only_bitmap_tracks_exist() {
        let tracks = vec![SubtitleTrackInfo {
            stream_index: 2,
            codec_name: "hdmv_pgs_subtitle".into(),
            language: Some("jpn".into()),
            title: None,
            is_forced: false,
        }];
        let err = select_best_japanese_track(&tracks).unwrap_err();
        assert!(err.to_string().contains("bitmap"));
    }

    #[test]
    fn falls_back_to_untagged_text_track() {
        let tracks = vec![SubtitleTrackInfo {
            stream_index: 1,
            codec_name: "subrip".into(),
            language: None,
            title: None,
            is_forced: false,
        }];
        let best = select_best_japanese_track(&tracks).unwrap();
        assert_eq!(best.stream_index, 1);
    }
}
