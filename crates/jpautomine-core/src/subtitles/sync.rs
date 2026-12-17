use std::path::Path;

use alass_core::{NoProgressHandler, TimeDelta, TimePoint, TimeSpan, align, standard_scoring};
use anyhow::{Context, Result};
use tokio::process::Command;

use crate::config::SubtitleSyncMode;

use super::extract::extract_reference_subtitles;
use super::{SubtitleLine, parse_subtitle_file};

#[derive(Debug, Clone)]
pub struct SyncReport {
    pub reference: String,
    pub median_offset_ms: i64,
    pub min_offset_ms: i64,
    pub max_offset_ms: i64,
    pub split_count: usize,
}

/// Shifts every cue by `offset_ms`, clamping safely at `0 ms` while preserving duration.
pub fn apply_manual_offset(lines: &mut [SubtitleLine], offset_ms: i64) {
    if offset_ms == 0 {
        return;
    }
    for line in lines.iter_mut() {
        apply_offset_to_line(line, offset_ms);
    }
}

fn apply_offset_to_line(line: &mut SubtitleLine, offset_ms: i64) {
    let dur = line.end_ms.saturating_sub(line.start_ms);
    let start_i128 = (line.start_ms as i128) + (offset_ms as i128);
    let new_start = if start_i128 <= 0 {
        0u64
    } else {
        start_i128 as u64
    };
    let end_i128 = (line.end_ms as i128) + (offset_ms as i128);
    let new_end = if end_i128 <= 0 {
        new_start.saturating_add(dur)
    } else {
        (end_i128 as u64).max(new_start.saturating_add(dur.min(100)))
    };
    line.start_ms = new_start;
    line.end_ms = new_end;
}

fn to_alass_spans(spans_ms: &[(u64, u64)]) -> Vec<TimeSpan> {
    spans_ms
        .iter()
        .map(|&(start_ms, end_ms)| {
            let s = (start_ms / 10) as i64;
            let e = ((end_ms / 10) as i64).max(s + 1);
            TimeSpan::new(TimePoint::from(s), TimePoint::from(e))
        })
        .collect()
}

/// Aligns `lines` to `reference_spans` (millisecond `(start_ms, end_ms)` pairs) using `alass-core`.
pub fn align_lines_to_spans(
    lines: &mut [SubtitleLine],
    reference_spans: &[(u64, u64)],
    reference_label: impl Into<String>,
    split_penalty: f64,
    no_splits: bool,
) -> Option<SyncReport> {
    if lines.is_empty() || reference_spans.is_empty() {
        return None;
    }

    let ref_spans = to_alass_spans(reference_spans);
    let line_ms: Vec<(u64, u64)> = lines.iter().map(|l| (l.start_ms, l.end_ms)).collect();
    let list_spans = to_alass_spans(&line_ms);

    let effective_penalty = if no_splits {
        1000.0
    } else {
        split_penalty.clamp(0.1, 1000.0)
    };

    let (deltas, _score) = align(
        &ref_spans,
        &list_spans,
        effective_penalty,
        None,
        standard_scoring,
        NoProgressHandler,
    );

    if deltas.len() != lines.len() {
        return None;
    }

    let mut offsets_ms: Vec<i64> = Vec::with_capacity(deltas.len());
    let mut split_count = 1usize;
    let mut prev_delta: Option<TimeDelta> = None;

    for (line, delta) in lines.iter_mut().zip(deltas.into_iter()) {
        if let Some(prev) = prev_delta
            && prev != delta
        {
            split_count += 1;
        }
        prev_delta = Some(delta);

        let delta_ticks: i64 = delta.into();
        let offset_ms = delta_ticks.saturating_mul(10);
        apply_offset_to_line(line, offset_ms);
        offsets_ms.push(offset_ms);
    }

    let mut sorted = offsets_ms.clone();
    sorted.sort_unstable();
    let min_offset_ms = *sorted.first().unwrap_or(&0);
    let max_offset_ms = *sorted.last().unwrap_or(&0);
    let median_offset_ms = sorted[sorted.len() / 2];

    Some(SyncReport {
        reference: reference_label.into(),
        median_offset_ms,
        min_offset_ms,
        max_offset_ms,
        split_count,
    })
}

/// Pure-Rust adaptive energy VAD on 16-bit mono PCM samples.
/// Returns `(start_ms, end_ms)` speech activity spans.
pub fn detect_speech_spans_pcm_s16le(samples: &[i16], sample_rate: u32) -> Vec<(u64, u64)> {
    if samples.is_empty() || sample_rate == 0 {
        return Vec::new();
    }

    let frame_samples = ((sample_rate as usize) * 20 / 1000).max(1);
    let energies: Vec<f64> = samples
        .chunks(frame_samples)
        .map(|chunk| {
            let sum_sq: f64 = chunk.iter().map(|&s| (s as f64) * (s as f64)).sum();
            (sum_sq / chunk.len() as f64).sqrt()
        })
        .collect();

    if energies.is_empty() {
        return Vec::new();
    }

    let mut sorted = energies.clone();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let floor = sorted[(sorted.len() * 35) / 100];
    let peak = sorted[((sorted.len() * 95) / 100).min(sorted.len() - 1)];

    let on_thresh = (floor * 2.5).max(floor + (peak - floor) * 0.12).max(150.0);
    let off_thresh = on_thresh * 0.65;

    let hangover_frames = 10usize; // 200 ms
    let mut active = false;
    let mut hangover = 0usize;
    let mut raw_spans: Vec<(u64, u64)> = Vec::new();
    let mut cur_start: Option<usize> = None;

    for (idx, &rms) in energies.iter().enumerate() {
        if !active {
            if rms >= on_thresh {
                active = true;
                hangover = hangover_frames;
                cur_start = Some(idx);
            }
        } else if rms >= off_thresh {
            hangover = hangover_frames;
        } else if hangover > 0 {
            hangover -= 1;
        } else {
            active = false;
            if let Some(start_idx) = cur_start.take() {
                raw_spans.push(((start_idx as u64) * 20, (idx as u64) * 20));
            }
        }
    }
    if let Some(start_idx) = cur_start {
        raw_spans.push(((start_idx as u64) * 20, (energies.len() as u64) * 20));
    }

    // Merge short gaps (< 250 ms) and drop very short bursts (< 120 ms).
    let mut merged: Vec<(u64, u64)> = Vec::new();
    for (s, e) in raw_spans {
        if let Some(last) = merged.last_mut()
            && s.saturating_sub(last.1) < 250
        {
            last.1 = e;
            continue;
        }
        merged.push((s, e));
    }
    merged.into_iter().filter(|(s, e)| e.saturating_sub(*s) >= 120).collect()
}

/// Extracts 8 kHz voice-band mono PCM from `video_path` via FFmpeg and detects speech spans.
pub async fn extract_audio_vad_spans(
    video_path: &Path,
    audio_stream_override: Option<usize>,
) -> Result<Vec<(u64, u64)>> {
    let jp_audio_stream =
        crate::media::resolve_audio_stream(video_path, audio_stream_override).await;
    let mut cmd = Command::new("ffmpeg");
    crate::media::apply_no_window(&mut cmd);
    cmd.stdin(std::process::Stdio::null());
    cmd.args(["-v", "error", "-i"]).arg(video_path);
    if let Some(idx) = jp_audio_stream {
        cmd.args(["-map", &format!("0:{idx}")]);
    }
    let output = cmd
        .args([
            "-vn",
            "-ac",
            "1",
            "-ar",
            "8000",
            "-af",
            "highpass=f=200,lowpass=f=3400",
            "-f",
            "s16le",
            "pipe:1",
        ])
        .output()
        .await
        .context("failed to execute ffmpeg for audio VAD extraction")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        anyhow::bail!("ffmpeg audio extraction for sync failed: {stderr}");
    }

    let samples: Vec<i16> = output
        .stdout
        .chunks_exact(2)
        .map(|b| i16::from_le_bytes([b[0], b[1]]))
        .collect();
    Ok(detect_speech_spans_pcm_s16le(&samples, 8000))
}

/// Synchronizes `lines` using `alass-core` according to `mode`.
pub async fn sync_subtitles(
    lines: &mut [SubtitleLine],
    video_path: Option<&Path>,
    ref_sub_path: Option<&Path>,
    mode: SubtitleSyncMode,
    split_penalty: f64,
    no_splits: bool,
    audio_stream_override: Option<usize>,
) -> Result<Option<SyncReport>> {
    if mode == SubtitleSyncMode::Off || lines.is_empty() {
        return Ok(None);
    }

    if let Some(ref_path) = ref_sub_path {
        let ref_lines = parse_subtitle_file(ref_path)?;
        let spans: Vec<(u64, u64)> = ref_lines.iter().map(|l| (l.start_ms, l.end_ms)).collect();
        let label = ref_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("reference subtitle")
            .to_string();
        return Ok(align_lines_to_spans(
            lines,
            &spans,
            label,
            split_penalty,
            no_splits,
        ));
    }

    let Some(video) = video_path else {
        return Ok(None);
    };

    if matches!(mode, SubtitleSyncMode::Auto | SubtitleSyncMode::ReferenceSub)
        && let Some((label, ref_lines)) = extract_reference_subtitles(video).await?
    {
        let spans: Vec<(u64, u64)> = ref_lines.iter().map(|l| (l.start_ms, l.end_ms)).collect();
        if let Some(report) =
            align_lines_to_spans(lines, &spans, label, split_penalty, no_splits)
        {
            return Ok(Some(report));
        }
    }

    if matches!(mode, SubtitleSyncMode::Auto | SubtitleSyncMode::Audio) {
        let vad_spans = extract_audio_vad_spans(video, audio_stream_override).await?;
        return Ok(align_lines_to_spans(
            lines,
            &vad_spans,
            "audio track (VAD)",
            split_penalty,
            no_splits,
        ));
    }

    Ok(None)
}

/// Formats `SubtitleLine` entries into standard `.srt` text.
pub fn format_srt(lines: &[SubtitleLine]) -> String {
    let mut out = String::new();
    for (idx, line) in lines.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        out.push_str(&format!(
            "{}\n{} --> {}\n{}\n",
            idx + 1,
            format_srt_timestamp(line.start_ms),
            format_srt_timestamp(line.end_ms),
            line.text
        ));
    }
    out
}

fn format_srt_timestamp(ms: u64) -> String {
    let total_secs = ms / 1000;
    let rem_ms = ms % 1000;
    let h = total_secs / 3600;
    let m = (total_secs % 3600) / 60;
    let s = total_secs % 60;
    format!("{h:02}:{m:02}:{s:02},{rem_ms:03}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_line(index: usize, start_ms: u64, end_ms: u64, text: &str) -> SubtitleLine {
        SubtitleLine {
            index,
            start_ms,
            end_ms,
            text: text.to_string(),
        }
    }

    #[test]
    fn manual_offset_shifts_and_clamps_safely() {
        let mut lines = vec![
            make_line(0, 500, 2500, "a"),
            make_line(1, 5000, 7000, "b"),
        ];
        apply_manual_offset(&mut lines, -1000);
        assert_eq!(lines[0].start_ms, 0);
        assert_eq!(lines[0].end_ms, 1500);
        assert_eq!(lines[1].start_ms, 4000);
        assert_eq!(lines[1].end_ms, 6000);
    }

    #[test]
    fn alass_aligns_constant_offset() {
        let ref_spans = vec![
            (1000, 3000),
            (4500, 7000),
            (9000, 11500),
            (14000, 16500),
        ];
        let mut lines: Vec<SubtitleLine> = ref_spans
            .iter()
            .enumerate()
            .map(|(i, &(s, e))| make_line(i, s + 3500, e + 3500, "line"))
            .collect();

        let report = align_lines_to_spans(&mut lines, &ref_spans, "test", 7.0, false).unwrap();
        assert!((report.median_offset_ms - (-3500)).abs() <= 20);
        assert!((lines[0].start_ms as i64 - 1000).abs() <= 20);
    }

    #[test]
    fn alass_aligns_split_offset_commercial_break() {
        let ref_spans = vec![
            (2000, 4000),
            (5000, 7000),
            (8000, 10000),
            (20000, 22000),
            (23000, 25000),
            (26000, 28000),
        ];
        let mut lines = vec![
            make_line(0, 3000, 5000, "a"),
            make_line(1, 6000, 8000, "b"),
            make_line(2, 9000, 11000, "c"),
            make_line(3, 26000, 28000, "d"),
            make_line(4, 29000, 31000, "e"),
            make_line(5, 32000, 34000, "f"),
        ];

        let report = align_lines_to_spans(&mut lines, &ref_spans, "test", 7.0, false).unwrap();
        assert!(report.split_count >= 2);
        assert!((lines[0].start_ms as i64 - 2000).abs() <= 20);
        assert!((lines[3].start_ms as i64 - 20000).abs() <= 20);

        let mut no_split_lines = vec![
            make_line(0, 3000, 5000, "a"),
            make_line(1, 6000, 8000, "b"),
            make_line(2, 9000, 11000, "c"),
            make_line(3, 26000, 28000, "d"),
        ];
        let no_split_report =
            align_lines_to_spans(&mut no_split_lines, &ref_spans, "test", 7.0, true).unwrap();
        assert_eq!(no_split_report.split_count, 1);
    }

    #[test]
    fn vad_detects_synthetic_speech_regions_and_aligns() {
        // 10 seconds at 8000 Hz: speech at 1.0..3.0s and 5.0..7.0s
        let sample_rate = 8000u32;
        let mut samples = vec![0i16; (sample_rate * 10) as usize];
        for (start_s, end_s) in [(1, 3), (5, 7)] {
            for i in (start_s * sample_rate as usize)..(end_s * sample_rate as usize) {
                samples[i] = if i % 2 == 0 { 4000 } else { -4000 };
            }
        }

        let spans = detect_speech_spans_pcm_s16le(&samples, sample_rate);
        assert_eq!(spans.len(), 2);
        assert!((spans[0].0 as i64 - 1000).abs() <= 40);
        assert!((spans[1].0 as i64 - 5000).abs() <= 40);
    }
}
