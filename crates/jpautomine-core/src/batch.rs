use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use anyhow::{Context, Result};
use regex::Regex;

const VIDEO_EXTS: &[&str] = &["mkv", "mp4", "webm"];
const SUB_EXTS: &[&str] = &["ass", "ssa", "srt", "vtt"];
const JP_SUFFIXES: &[&str] = &[".ja", ".jp", ".jpn", ".japanese"];

static BRACKET_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[[^\]]*\]").unwrap());
static PAREN_NOISE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\((?:1080p|720p|480p|2160p|4k|x264|x265|h264|h265|hevc|10bit|8bit|aac|flac|web|bd|bluray|\d{4})[^)]*\)").unwrap()
});
static TECH_NOISE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:1080p|720p|480p|2160p|1920x1080|1280x720|x264|x265|h\.?264|h\.?265|hevc|10bit|8bit|aac|flac)\b").unwrap()
});
static SXXEYY_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)S(\d{1,2})\s*E(\d{1,4})").unwrap());
static X_EP_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:^|[\s._\-])(\d{1,2})x(\d{1,4})(?:$|[\s._\-])").unwrap());
static JP_EP_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"第\s*(\d{1,4})\s*[話回幕]").unwrap());
static EP_PREFIX_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|[\s._\-])(?:EP|E|Episode)\s*\.?\s*(\d{1,4})(?:v\d)?(?:$|[\s._\-])")
        .unwrap()
});
static DASH_EP_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|[\s._])[-–—]\s*(\d{1,4})(?:v\d)?(?:$|[\s._\-])").unwrap());
static TRAILING_NUM_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|[\s._#])(\d{1,4})(?:v\d)?$").unwrap());

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EpisodeKey {
    pub season: Option<u32>,
    pub episode: u32,
}

impl EpisodeKey {
    pub fn matches(self, other: Self) -> bool {
        if self.episode != other.episode {
            return false;
        }
        match (self.season, other.season) {
            (Some(a), Some(b)) => a == b,
            _ => true,
        }
    }
}

pub fn extract_episode_key(stem: &str) -> Option<EpisodeKey> {
    let mut cleaned = stem.to_string();
    for sfx in JP_SUFFIXES {
        if let Some(stripped) = cleaned.strip_suffix(sfx) {
            cleaned = stripped.to_string();
            break;
        }
    }
    let cleaned = BRACKET_RE.replace_all(&cleaned, " ");
    let cleaned = PAREN_NOISE_RE.replace_all(&cleaned, " ");
    let cleaned = TECH_NOISE_RE.replace_all(&cleaned, " ");
    let cleaned = cleaned.trim();

    if let Some(c) = SXXEYY_RE.captures(cleaned) {
        return Some(EpisodeKey {
            season: c[1].parse().ok(),
            episode: c[2].parse().ok()?,
        });
    }
    if let Some(c) = X_EP_RE.captures(cleaned) {
        return Some(EpisodeKey {
            season: c[1].parse().ok(),
            episode: c[2].parse().ok()?,
        });
    }
    if let Some(c) = JP_EP_RE.captures(cleaned) {
        return Some(EpisodeKey {
            season: None,
            episode: c[1].parse().ok()?,
        });
    }
    if let Some(c) = EP_PREFIX_RE.captures(cleaned) {
        return Some(EpisodeKey {
            season: None,
            episode: c[1].parse().ok()?,
        });
    }
    if let Some(c) = DASH_EP_RE.captures(cleaned) {
        return Some(EpisodeKey {
            season: None,
            episode: c[1].parse().ok()?,
        });
    }
    if let Some(c) = TRAILING_NUM_RE.captures(cleaned) {
        let num: u32 = c[1].parse().ok()?;
        if !(1900..=2099).contains(&num) {
            return Some(EpisodeKey {
                season: None,
                episode: num,
            });
        }
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum NatPart {
    Text(String),
    Num(u64),
}

fn natural_sort_key(path: &Path) -> Vec<NatPart> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mut parts = Vec::new();
    let mut text_buf = String::new();
    let mut num_buf = String::new();

    for c in name.chars() {
        if c.is_ascii_digit() {
            if !text_buf.is_empty() {
                parts.push(NatPart::Text(std::mem::take(&mut text_buf)));
            }
            num_buf.push(c);
        } else {
            if !num_buf.is_empty() {
                let n = num_buf.parse::<u64>().unwrap_or(0);
                parts.push(NatPart::Num(n));
                num_buf.clear();
            }
            text_buf.push(c);
        }
    }
    if !text_buf.is_empty() {
        parts.push(NatPart::Text(text_buf));
    }
    if !num_buf.is_empty() {
        parts.push(NatPart::Num(num_buf.parse::<u64>().unwrap_or(0)));
    }
    parts
}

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

fn has_jp_suffix(sub: &Path) -> bool {
    let Some(stem) = sub.file_stem().and_then(|s| s.to_str()) else {
        return false;
    };
    let lower = stem.to_ascii_lowercase();
    JP_SUFFIXES.iter().any(|sfx| lower.ends_with(sfx))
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
        videos.sort_by_key(|p| natural_sort_key(p));
        subs.sort_by_key(|p| natural_sort_key(p));

        if videos.is_empty() {
            anyhow::bail!("no video files (.mkv, .mp4, .webm) found in {}", input.display());
        }

        let mut used_subs: HashSet<PathBuf> = HashSet::new();
        let mut paired: Vec<Option<PathBuf>> = vec![None; videos.len()];

        // Tier 1: exact stem or stem + Japanese suffix
        for (i, video) in videos.iter().enumerate() {
            if let Some(sub) = find_exact_match(video, &subs, &used_subs) {
                used_subs.insert(sub.clone());
                paired[i] = Some(sub);
            }
        }

        // Tier 2: episode number match
        for (i, video) in videos.iter().enumerate() {
            if paired[i].is_some() {
                continue;
            }
            if let Some(sub) = find_episode_match(video, &subs, &used_subs) {
                used_subs.insert(sub.clone());
                paired[i] = Some(sub);
            }
        }

        // Tier 3: 1-to-1 natural order fallback if counts match and no episode keys conflict
        let unmatched_videos: Vec<usize> = paired
            .iter()
            .enumerate()
            .filter_map(|(i, p)| if p.is_none() { Some(i) } else { None })
            .collect();
        let unused_subs: Vec<&PathBuf> = subs.iter().filter(|s| !used_subs.contains(*s)).collect();

        if !unmatched_videos.is_empty() && unmatched_videos.len() == unused_subs.len() {
            let no_conflict = unmatched_videos.iter().zip(unused_subs.iter()).all(|(&vi, &sub)| {
                let vk = videos[vi]
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .and_then(extract_episode_key);
                let sk = sub
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .and_then(extract_episode_key);
                match (vk, sk) {
                    (Some(a), Some(b)) => a.matches(b),
                    _ => true,
                }
            });
            if no_conflict {
                for (&vi, &sub) in unmatched_videos.iter().zip(unused_subs.iter()) {
                    paired[vi] = Some(sub.clone());
                }
            }
        }

        Ok(videos
            .into_iter()
            .zip(paired)
            .map(|(v, s)| (Some(v), s))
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
                let empty = HashSet::new();
                find_exact_match(input, &sibling_subs, &empty)
                    .or_else(|| find_episode_match(input, &sibling_subs, &empty))
            }
        };
        Ok(vec![(Some(input.to_path_buf()), sub)])
    }
}

fn find_exact_match(
    video: &Path,
    subs: &[PathBuf],
    used: &HashSet<PathBuf>,
) -> Option<PathBuf> {
    let video_stem = video.file_stem()?.to_str()?;

    subs.iter()
        .filter(|sub| !used.contains(*sub))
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

fn find_episode_match(
    video: &Path,
    subs: &[PathBuf],
    used: &HashSet<PathBuf>,
) -> Option<PathBuf> {
    let video_key = extract_episode_key(video.file_stem()?.to_str()?)?;

    subs.iter()
        .filter(|sub| !used.contains(*sub))
        .filter_map(|sub| {
            let sub_key = extract_episode_key(sub.file_stem()?.to_str()?)?;
            if !video_key.matches(sub_key) {
                return None;
            }
            let jp_rank = u8::from(has_jp_suffix(sub));
            Some(((jp_rank, sub_ext_rank(sub)), sub.clone()))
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

    #[test]
    fn pairs_differently_named_files_by_episode_and_natural_sort() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path();

        std::fs::write(p.join("[SubsPlease] Frieren - 10 (1080p) [1234ABCD].mkv"), b"").unwrap();
        std::fs::write(p.join("[SubsPlease] Frieren - 2 (1080p) [DEADBEEF].mkv"), b"").unwrap();
        std::fs::write(p.join("Sousou no Frieren S01E02.ja.srt"), b"").unwrap();
        std::fs::write(p.join("葬送のフリーレン 第10話.ass"), b"").unwrap();

        let jobs = discover_mining_jobs(p, None).unwrap();
        assert_eq!(jobs.len(), 2);

        // Natural sort: episode 2 comes before episode 10
        assert!(jobs[0].0.as_ref().unwrap().ends_with("[SubsPlease] Frieren - 2 (1080p) [DEADBEEF].mkv"));
        assert!(jobs[0].1.as_ref().unwrap().ends_with("Sousou no Frieren S01E02.ja.srt"));

        assert!(jobs[1].0.as_ref().unwrap().ends_with("[SubsPlease] Frieren - 10 (1080p) [1234ABCD].mkv"));
        assert!(jobs[1].1.as_ref().unwrap().ends_with("葬送のフリーレン 第10話.ass"));
    }

    #[test]
    fn season_mismatch_does_not_pair() {
        assert!(!EpisodeKey { season: Some(1), episode: 1 }.matches(EpisodeKey { season: Some(2), episode: 1 }));
        assert!(EpisodeKey { season: Some(1), episode: 1 }.matches(EpisodeKey { season: None, episode: 1 }));
    }

    #[test]
    fn single_video_auto_pairs_differently_named_sibling_sub() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path();
        let video = p.join("Show - 05 (1080p).mkv");
        let sub = p.join("DifferentTitle_S01E05.ass");
        std::fs::write(&video, b"").unwrap();
        std::fs::write(&sub, b"").unwrap();

        let jobs = discover_mining_jobs(&video, None).unwrap();
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].1.as_deref(), Some(sub.as_path()));
    }
}
