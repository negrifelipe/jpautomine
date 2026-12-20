use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result};
use tokio::process::Command;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

use crate::config::{AudioFormat, MediaConfig};
use crate::events::{EventEmitter, MiningEvent};

#[derive(Debug, Clone)]
pub struct MediaJob {
    pub id: usize,
    pub word: String,
    pub start_ms: u64,
    pub end_ms: u64,
}

#[derive(Debug, Clone)]
pub struct MediaOutput {
    pub id: usize,
    pub audio_path: Option<PathBuf>,
    pub audio_filename: Option<String>,
    pub picture_path: Option<PathBuf>,
    pub picture_filename: Option<String>,
}

pub fn sanitize_filename_stem(s: &str) -> String {
    let mut out: String = s
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if out.len() > 64 {
        let boundary = out
            .char_indices()
            .take_while(|(idx, _)| *idx <= 64)
            .last()
            .map(|(idx, _)| idx)
            .unwrap_or(0);
        out.truncate(boundary);
    }
    let trimmed = out.trim_matches('_').to_string();
    if trimmed.is_empty() {
        "media".to_string()
    } else {
        trimmed
    }
}

pub fn sanitize_media_stem(s: &str) -> String {
    sanitize_filename_stem(&s.to_lowercase())
}

pub fn compute_audio_window(start_ms: u64, end_ms: u64, padding_ms: u64) -> (f64, f64) {
    let padded_start_ms = start_ms.saturating_sub(padding_ms);
    let padded_end_ms = end_ms.saturating_add(padding_ms);
    let duration_ms = padded_end_ms.saturating_sub(padded_start_ms).max(100);
    (padded_start_ms as f64 / 1000.0, duration_ms as f64 / 1000.0)
}

pub fn compute_screenshot_timestamp(start_ms: u64, end_ms: u64) -> f64 {
    let mid_ms = start_ms.saturating_add(end_ms) / 2;
    mid_ms as f64 / 1000.0
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioTrackInfo {
    pub stream_index: usize,
    pub language: Option<String>,
    pub title: Option<String>,
    pub codec_name: Option<String>,
    pub channels: Option<u32>,
    pub is_default: bool,
    pub is_commentary: bool,
}

impl AudioTrackInfo {
    pub fn display_label(&self) -> String {
        let mut meta = Vec::new();
        if let Some(lang) = &self.language {
            meta.push(lang.clone());
        }
        if let Some(codec) = &self.codec_name {
            if let Some(ch) = self.channels {
                meta.push(format!("{codec} {ch}ch"));
            } else {
                meta.push(codec.clone());
            }
        }
        if self.is_default {
            meta.push("default".to_string());
        }
        if self.is_commentary {
            meta.push("commentary".to_string());
        }

        let meta_str = if meta.is_empty() {
            String::new()
        } else {
            format!(" [{}]", meta.join(", "))
        };
        if let Some(title) = &self.title {
            format!("#{} — {}{}", self.stream_index, title, meta_str)
        } else {
            format!("#{}{}", self.stream_index, meta_str)
        }
    }
}

fn is_japanese_language(lang: &str) -> bool {
    matches!(
        lang.trim().to_ascii_lowercase().as_str(),
        "jpn" | "ja" | "japanese"
    )
}

fn is_japanese_title(title: &str) -> bool {
    let lower = title.trim().to_ascii_lowercase();
    lower.contains("japanese")
        || lower.contains("jpn")
        || title.contains("日本語")
        || lower == "jp"
        || lower.contains("(jp)")
        || lower.contains("[jp]")
}

pub fn parse_audio_tracks_json(raw: &str) -> Result<Vec<AudioTrackInfo>> {
    let val: serde_json::Value =
        serde_json::from_str(raw).context("failed to parse ffprobe audio streams JSON")?;
    let streams = val
        .get("streams")
        .and_then(|v| v.as_array())
        .map(|v| v.as_slice())
        .unwrap_or(&[]);

    let mut tracks = Vec::with_capacity(streams.len());
    for s in streams {
        let Some(index) = s.get("index").and_then(|v| v.as_u64()) else {
            continue;
        };
        let tags = s.get("tags");
        let language = tags
            .and_then(|t| t.get("language").or_else(|| t.get("LANGUAGE")))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let title = tags
            .and_then(|t| t.get("title").or_else(|| t.get("TITLE")))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);

        let disp = s.get("disposition");
        let is_default = disp
            .and_then(|d| d.get("default"))
            .and_then(|v| v.as_i64())
            .unwrap_or(0)
            != 0;
        let disp_comment = disp
            .and_then(|d| d.get("comment"))
            .and_then(|v| v.as_i64())
            .unwrap_or(0)
            != 0;
        let title_commentary = title
            .as_deref()
            .map(|t| t.to_ascii_lowercase().contains("commentary"))
            .unwrap_or(false);

        let codec_name = s
            .get("codec_name")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let channels = s
            .get("channels")
            .and_then(|v| v.as_u64())
            .map(|c| c as u32);

        tracks.push(AudioTrackInfo {
            stream_index: index as usize,
            language,
            title,
            codec_name,
            channels,
            is_default,
            is_commentary: disp_comment || title_commentary,
        });
    }
    Ok(tracks)
}

pub fn select_best_japanese_audio_track(tracks: &[AudioTrackInfo]) -> Option<usize> {
    tracks
        .iter()
        .filter(|t| {
            t.language.as_deref().is_some_and(is_japanese_language)
                || t.title.as_deref().is_some_and(is_japanese_title)
        })
        .min_by_key(|t| {
            let lang_matches = t.language.as_deref().is_some_and(is_japanese_language);
            (t.is_commentary, !lang_matches, !t.is_default, t.stream_index)
        })
        .map(|t| t.stream_index)
}

pub async fn probe_audio_tracks(video_path: &Path) -> Result<Vec<AudioTrackInfo>> {
    let mut cmd = Command::new("ffprobe");
    apply_no_window(&mut cmd);
    cmd.stdin(std::process::Stdio::null());
    cmd.args([
        "-v",
        "error",
        "-select_streams",
        "a",
        "-show_entries",
        "stream=index,codec_name,channels:stream_tags=language,title:disposition=default,comment",
        "-of",
        "json",
    ]);
    cmd.arg(video_path);

    let output = cmd
        .output()
        .await
        .context("failed to spawn ffprobe (is FFmpeg installed and on PATH?)")?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        anyhow::bail!("ffprobe failed: {stderr}");
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_audio_tracks_json(&stdout)
}

pub async fn resolve_japanese_audio_stream(video_path: &Path) -> Option<usize> {
    match probe_audio_tracks(video_path).await {
        Ok(tracks) => select_best_japanese_audio_track(&tracks),
        Err(_) => None,
    }
}

pub async fn resolve_audio_stream(
    video_path: &Path,
    override_index: Option<usize>,
) -> Option<usize> {
    if override_index.is_some() {
        return override_index;
    }
    resolve_japanese_audio_stream(video_path).await
}

pub fn build_audio_args_with_map(
    video_path: &Path,
    out_path: &Path,
    start_secs: f64,
    duration_secs: f64,
    cfg: &MediaConfig,
    audio_stream_index: Option<usize>,
) -> Vec<String> {
    let codec = match cfg.audio_format {
        AudioFormat::Opus => "libopus",
        AudioFormat::Mp3 => "libmp3lame",
    };
    let mut args = vec![
        "-y".into(),
        "-v".into(),
        "error".into(),
        "-ss".into(),
        format!("{start_secs:.3}"),
        "-t".into(),
        format!("{duration_secs:.3}"),
        "-i".into(),
        video_path.to_string_lossy().into_owned(),
    ];
    if let Some(idx) = audio_stream_index {
        args.push("-map".into());
        args.push(format!("0:{idx}"));
    }
    args.extend([
        "-vn".into(),
        "-ac".into(),
        "1".into(),
        "-c:a".into(),
        codec.into(),
        "-b:a".into(),
        cfg.audio_bitrate.clone(),
        out_path.to_string_lossy().into_owned(),
    ]);
    args
}

pub fn build_audio_args(
    video_path: &Path,
    out_path: &Path,
    start_secs: f64,
    duration_secs: f64,
    cfg: &MediaConfig,
) -> Vec<String> {
    build_audio_args_with_map(video_path, out_path, start_secs, duration_secs, cfg, None)
}

pub fn build_screenshot_args(
    video_path: &Path,
    out_path: &Path,
    timestamp_secs: f64,
    cfg: &MediaConfig,
) -> Vec<String> {
    vec![
        "-y".into(),
        "-v".into(),
        "error".into(),
        "-ss".into(),
        format!("{timestamp_secs:.3}"),
        "-i".into(),
        video_path.to_string_lossy().into_owned(),
        "-frames:v".into(),
        "1".into(),
        "-vf".into(),
        format!("scale=-2:{}", cfg.screenshot_height),
        "-c:v".into(),
        "libwebp".into(),
        "-quality".into(),
        cfg.screenshot_quality.to_string(),
        out_path.to_string_lossy().into_owned(),
    ]
}

pub async fn extract_media_batch(
    video_path: &Path,
    source_stem: &str,
    jobs: &[MediaJob],
    media_cfg: &MediaConfig,
    temp_dir: &Path,
    events: &EventEmitter,
    audio_stream_override: Option<usize>,
) -> Result<Vec<MediaOutput>> {
    if jobs.is_empty() || (!media_cfg.extract_audio && !media_cfg.extract_picture) {
        return Ok(jobs
            .iter()
            .map(|j| MediaOutput {
                id: j.id,
                audio_path: None,
                audio_filename: None,
                picture_path: None,
                picture_filename: None,
            })
            .collect());
    }

    let jp_audio_stream = if media_cfg.extract_audio {
        resolve_audio_stream(video_path, audio_stream_override).await
    } else {
        None
    };

    let total = jobs.len();
    let sem = Arc::new(Semaphore::new(media_cfg.concurrency.max(1)));
    let stem = sanitize_media_stem(source_stem);
    let mut set = JoinSet::new();

    for job in jobs.iter().cloned() {
        let sem = Arc::clone(&sem);
        let video = video_path.to_path_buf();
        let cfg = media_cfg.clone();
        let out_dir = temp_dir.to_path_buf();
        let stem = stem.clone();

        set.spawn(async move {
            let _permit = sem.acquire().await.context("semaphore closed")?;

            let mut audio_path = None;
            let mut audio_filename = None;
            if cfg.extract_audio {
                let fname = format!("{stem}_{:04}.{}", job.id, cfg.audio_format.extension())
                    .to_lowercase();
                let path = out_dir.join(&fname);
                let (ss, dur) = compute_audio_window(job.start_ms, job.end_ms, cfg.audio_padding_ms);
                let args = build_audio_args_with_map(&video, &path, ss, dur, &cfg, jp_audio_stream);
                run_ffmpeg(&args).await?;
                audio_path = Some(path);
                audio_filename = Some(fname);
            }

            let mut picture_path = None;
            let mut picture_filename = None;
            if cfg.extract_picture {
                let fname = format!("{stem}_{:04}.webp", job.id).to_lowercase();
                let path = out_dir.join(&fname);
                let ts = compute_screenshot_timestamp(job.start_ms, job.end_ms);
                let args = build_screenshot_args(&video, &path, ts, &cfg);
                run_ffmpeg(&args).await?;
                picture_path = Some(path);
                picture_filename = Some(fname);
            }

            Ok::<(String, MediaOutput), anyhow::Error>((
                job.word,
                MediaOutput {
                    id: job.id,
                    audio_path,
                    audio_filename,
                    picture_path,
                    picture_filename,
                },
            ))
        });
    }

    let mut outputs = Vec::with_capacity(total);
    let mut completed = 0usize;
    while let Some(joined) = set.join_next().await {
        let (word, output) = joined.context("media worker task panicked")??;
        completed += 1;
        events
            .emit(MiningEvent::MediaProgress {
                current: completed,
                total,
                word,
            })
            .await;
        outputs.push(output);
    }

    outputs.sort_by_key(|o| o.id);
    Ok(outputs)
}

pub fn apply_no_window(cmd: &mut Command) {
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}

pub fn apply_no_window_std(cmd: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}

async fn run_ffmpeg(args: &[String]) -> Result<()> {
    let mut cmd = Command::new("ffmpeg");
    cmd.args(args).stdin(std::process::Stdio::null());
    apply_no_window(&mut cmd);
    let output = cmd
        .output()
        .await
        .context("failed to execute ffmpeg")?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        anyhow::bail!("ffmpeg failed: {stderr}");
    }
    Ok(())
}

/// Extracts the exact card sentence audio clip (`.opus`/`.mp3`) for interactive UI preview.
pub async fn extract_preview_card_audio(
    video_path: &Path,
    start_ms: u64,
    end_ms: u64,
    cfg: &MediaConfig,
    out_path: &Path,
    audio_stream_override: Option<usize>,
) -> Result<()> {
    let jp_audio_stream = resolve_audio_stream(video_path, audio_stream_override).await;
    let (start_secs, dur_secs) = compute_audio_window(start_ms, end_ms, cfg.audio_padding_ms);
    let args = build_audio_args_with_map(
        video_path,
        out_path,
        start_secs,
        dur_secs,
        cfg,
        jp_audio_stream,
    );
    run_ffmpeg(&args).await
}

/// Extracts a single-sentence WAV clip for interactive UI preview.
pub async fn extract_preview_audio_wav(
    video_path: &Path,
    start_ms: u64,
    end_ms: u64,
    padding_ms: u64,
    out_path: &Path,
    audio_stream_override: Option<usize>,
) -> Result<()> {
    let jp_audio_stream = resolve_audio_stream(video_path, audio_stream_override).await;
    let (start_secs, dur_secs) = compute_audio_window(start_ms, end_ms, padding_ms);
    let mut args = vec![
        "-y".into(),
        "-v".into(),
        "error".into(),
        "-ss".into(),
        format!("{start_secs:.3}"),
        "-t".into(),
        format!("{dur_secs:.3}"),
        "-i".into(),
        video_path.to_string_lossy().into_owned(),
    ];
    if let Some(idx) = jp_audio_stream {
        args.push("-map".into());
        args.push(format!("0:{idx}"));
    }
    args.extend([
        "-vn".into(),
        "-ac".into(),
        "1".into(),
        "-f".into(),
        "wav".into(),
        out_path.to_string_lossy().into_owned(),
    ]);
    run_ffmpeg(&args).await
}

/// Extracts a single midpoint screenshot frame (`.png` or `.webp`) for interactive UI preview.
pub async fn extract_preview_screenshot(
    video_path: &Path,
    start_ms: u64,
    end_ms: u64,
    height: u32,
    out_path: &Path,
) -> Result<()> {
    let ts = compute_screenshot_timestamp(start_ms, end_ms);
    let args = vec![
        "-y".into(),
        "-v".into(),
        "error".into(),
        "-ss".into(),
        format!("{ts:.3}"),
        "-i".into(),
        video_path.to_string_lossy().into_owned(),
        "-frames:v".into(),
        "1".into(),
        "-vf".into(),
        format!("scale=-2:{}", height.max(120)),
        out_path.to_string_lossy().into_owned(),
    ];
    run_ffmpeg(&args).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamp_and_filename_helpers_work() {
        assert_eq!(sanitize_filename_stem("Ep 01: [Subs].mkv"), "Ep_01___Subs__mkv");
        assert_eq!(sanitize_media_stem("Ep 01: [Subs].mkv"), "ep_01___subs__mkv");
        let (ss, dur) = compute_audio_window(100, 1100, 300);
        assert!((ss - 0.0).abs() < 1e-6);
        assert!((dur - 1.4).abs() < 1e-6);
        assert!((compute_screenshot_timestamp(1000, 3000) - 2.0).abs() < 1e-6);
    }

    #[tokio::test]
    async fn extracts_opus_and_webp_from_synthetic_video() {
        let dir = tempfile::tempdir().unwrap();
        let video_path = dir.path().join("synthetic.mp4");

        let status = tokio::process::Command::new("ffmpeg")
            .args([
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=1:size=320x240:rate=24",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=1",
                "-c:v",
                "libx264",
                "-c:a",
                "aac",
                "-shortest",
            ])
            .arg(&video_path)
            .status()
            .await
            .unwrap();
        assert!(status.success(), "synthetic video generation failed");

        let jobs = vec![
            MediaJob {
                id: 0,
                word: "猫".into(),
                start_ms: 100,
                end_ms: 600,
            },
            MediaJob {
                id: 1,
                word: "犬".into(),
                start_ms: 300,
                end_ms: 900,
            },
        ];

        let cfg = MediaConfig::default();
        let outputs = extract_media_batch(
            &video_path,
            "Ep01_Test",
            &jobs,
            &cfg,
            dir.path(),
            &EventEmitter::default(),
            None,
        )
        .await
        .unwrap();

        assert_eq!(outputs.len(), 2);
        for out in &outputs {
            assert!(out.audio_path.as_ref().unwrap().is_file());
            assert!(out.picture_path.as_ref().unwrap().is_file());
            let audio_name = out.audio_filename.as_ref().unwrap();
            let picture_name = out.picture_filename.as_ref().unwrap();
            assert_eq!(audio_name, &audio_name.to_lowercase());
            assert_eq!(picture_name, &picture_name.to_lowercase());
            assert!(audio_name.starts_with("ep01_test_"));
            assert!(picture_name.starts_with("ep01_test_"));
        }
    }

    #[tokio::test]
    async fn extracts_preview_wav_and_png_from_synthetic_video() {
        let ffmpeg_ok = std::process::Command::new("ffmpeg")
            .arg("-version")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        if !ffmpeg_ok {
            return;
        }

        let dir = tempfile::tempdir().unwrap();
        let video_path = dir.path().join("sample.mkv");
        let status = std::process::Command::new("ffmpeg")
            .args([
                "-y", "-v", "error", "-f", "lavfi", "-i", "color=c=blue:s=320x240:d=2",
                "-f", "lavfi", "-i", "sine=frequency=440:duration=2", "-shortest",
            ])
            .arg(&video_path)
            .status()
            .unwrap();
        assert!(status.success());

        let wav_path = dir.path().join("preview.wav");
        extract_preview_audio_wav(&video_path, 200, 1200, 100, &wav_path, None)
            .await
            .unwrap();
        let wav_bytes = std::fs::read(&wav_path).unwrap();
        assert!(wav_bytes.starts_with(b"RIFF"));

        let png_path = dir.path().join("preview.png");
        extract_preview_screenshot(&video_path, 200, 1200, 240, &png_path)
            .await
            .unwrap();
        let png_bytes = std::fs::read(&png_path).unwrap();
        assert!(png_bytes.starts_with(b"\x89PNG"));
    }

    #[test]
    fn selects_japanese_audio_over_english_default_and_commentary() {
        let json = r#"{
            "streams": [
                { "index": 1, "tags": { "language": "eng", "title": "English" }, "disposition": { "default": 1, "comment": 0 } },
                { "index": 2, "tags": { "language": "jpn", "title": "Japanese Commentary" }, "disposition": { "default": 0, "comment": 1 } },
                { "index": 3, "tags": { "language": "jpn", "title": "Japanese" }, "disposition": { "default": 0, "comment": 0 } }
            ]
        }"#;
        let tracks = parse_audio_tracks_json(json).unwrap();
        assert_eq!(select_best_japanese_audio_track(&tracks), Some(3));

        let no_jpn = r#"{
            "streams": [
                { "index": 1, "tags": { "language": "eng" }, "disposition": { "default": 1 } }
            ]
        }"#;
        let tracks_no_jpn = parse_audio_tracks_json(no_jpn).unwrap();
        assert_eq!(select_best_japanese_audio_track(&tracks_no_jpn), None);
    }

    #[test]
    fn selects_japanese_audio_by_title_when_language_mistagged_eng() {
        let json = r#"{
            "streams": [
                { "index": 1, "codec_name": "aac", "channels": 2, "tags": { "language": "eng", "title": "English (HIDIVE, AAC2.0)" }, "disposition": { "default": 1, "comment": 0 } },
                { "index": 2, "codec_name": "aac", "channels": 2, "tags": { "language": "eng", "title": "Japanese (HIDIVE, AAC2.0)" }, "disposition": { "default": 0, "comment": 0 } }
            ]
        }"#;
        let tracks = parse_audio_tracks_json(json).unwrap();
        assert_eq!(select_best_japanese_audio_track(&tracks), Some(2));
        assert_eq!(
            tracks[1].display_label(),
            "#2 — Japanese (HIDIVE, AAC2.0) [eng, aac 2ch]"
        );
    }
}
