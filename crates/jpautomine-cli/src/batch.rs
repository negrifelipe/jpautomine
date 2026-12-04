use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

const VIDEO_EXTS: &[&str] = &["mkv", "mp4", "webm"];
const SUB_EXTS: &[&str] = &["ass", "ssa", "srt", "vtt"];
const JP_SUFFIXES: &[&str] = &[".ja", ".jp", ".jpn", ".japanese"];

pub fn is_video_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .is_some_and(|ext| VIDEO_EXTS.contains(&ext.as_str()))
}

pub fn is_subtitle_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .is_some_and(|ext| SUB_EXTS.contains(&ext.as_str()))
}

fn sub_ext_rank(path: &Path) -> u8 {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("ass" | "ssa") => 3,
        Some("srt") => 2,
        Some("vtt") => 1,
        _ => 0,
    }
}

/// Discovers `(video_path, subtitle_path)` mining jobs from `input`.
pub fn discover_mining_jobs(
    input: &Path,
    explicit_sub: Option<&Path>,
) -> Result<Vec<(Option<PathBuf>, Option<PathBuf>)>> {
    if !input.exists() {
        anyhow::bail!("input path does not exist: {}", input.display());
    }

    if input.is_dir() {
        if explicit_sub.is_some() {
            anyhow::bail!("--sub cannot be used when <path> is a directory");
        }
        let mut videos = Vec::new();
        let mut subs = Vec::new();
        for entry in std::fs::read_dir(input)
            .with_context(|| format!("failed to read directory {}", input.display()))?
        {
            let path = entry?.path();
            if !path.is_file() {
                continue;
            }
            if is_video_file(&path) {
                videos.push(path);
            } else if is_subtitle_file(&path) {
                subs.push(path);
            }
        }
        videos.sort();
        if videos.is_empty() {
            anyhow::bail!("no video files (.mkv, .mp4, .webm) found in {}", input.display());
        }
        Ok(videos
            .into_iter()
            .map(|v| {
                let matched_sub = find_matching_subtitle(&v, &subs);
                (Some(v), matched_sub)
            })
            .collect())
    } else if is_subtitle_file(input) {
        Ok(vec![(None, Some(input.to_path_buf()))])
    } else {
        let sub = match explicit_sub {
            Some(s) => Some(s.to_path_buf()),
            None => {
                let parent = input.parent().unwrap_or_else(|| Path::new("."));
                let sibling_subs: Vec<PathBuf> = std::fs::read_dir(parent)
                    .into_iter()
                    .flatten()
                    .filter_map(|e| e.ok().map(|e| e.path()))
                    .filter(|p| p.is_file() && is_subtitle_file(p))
                    .collect();
                find_matching_subtitle(input, &sibling_subs)
            }
        };
        Ok(vec![(Some(input.to_path_buf()), sub)])
    }
}

fn find_matching_subtitle(video: &Path, subs: &[PathBuf]) -> Option<PathBuf> {
    let video_stem = video.file_stem()?.to_str()?;

    subs.iter()
        .filter_map(|sub| {
            let sub_stem = sub.file_stem()?.to_str()?;
            let lang_rank = if sub_stem == video_stem {
                1u8
            } else if JP_SUFFIXES.iter().any(|sfx| {
                sub_stem
                    .strip_prefix(video_stem)
                    .is_some_and(|rest| rest.eq_ignore_ascii_case(sfx))
            }) {
                2u8
            } else {
                return None;
            };
            Some(((lang_rank, sub_ext_rank(sub)), sub.clone()))
        })
        .max_by_key(|(rank, _)| *rank)
        .map(|(_, path)| path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairs_directory_videos_with_subtitles_and_prefers_ja_ass() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path();

        std::fs::write(p.join("ep01.mkv"), b"").unwrap();
        std::fs::write(p.join("ep01.srt"), b"").unwrap();
        std::fs::write(p.join("ep01.ja.ass"), b"").unwrap();

        std::fs::write(p.join("ep02.mp4"), b"").unwrap();
        std::fs::write(p.join("ep02.vtt"), b"").unwrap();

        std::fs::write(p.join("ep03.webm"), b"").unwrap();

        let jobs = discover_mining_jobs(p, None).unwrap();
        assert_eq!(jobs.len(), 3);

        assert_eq!(jobs[0].0.as_deref(), Some(p.join("ep01.mkv").as_path()));
        assert_eq!(jobs[0].1.as_deref(), Some(p.join("ep01.ja.ass").as_path()));

        assert_eq!(jobs[1].0.as_deref(), Some(p.join("ep02.mp4").as_path()));
        assert_eq!(jobs[1].1.as_deref(), Some(p.join("ep02.vtt").as_path()));

        assert_eq!(jobs[2].0.as_deref(), Some(p.join("ep03.webm").as_path()));
        assert_eq!(jobs[2].1, None);
    }
}
