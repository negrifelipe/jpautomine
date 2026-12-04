use std::collections::HashMap;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use regex::Regex;
use serde::Deserialize;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

use crate::config::{AudioConfig, AudioSourceConfig, AudioSourceKind};
use crate::events::{EventEmitter, MiningEvent};

/// MD5 hash of JapanesePod101's silent/missing placeholder MP3.
pub const JPOD101_SILENT_MD5: &str = "7e2c2f954ef6051373ba916f000168dc";

static JISHO_SOURCE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?is)<audio\b[^>]*>.*?<source[^>]+src="([^"]+)""#).unwrap());

#[derive(Debug, Clone)]
pub struct FetchedAudio {
    pub bytes: Vec<u8>,
    pub extension: String,
    pub source_name: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct YomitanAudioSourceList {
    #[serde(default)]
    audio_sources: Vec<YomitanAudioSourceItem>,
}

#[derive(Debug, Deserialize)]
struct YomitanAudioSourceItem {
    #[serde(default)]
    url: String,
}

#[derive(Debug, Deserialize)]
struct WikimediaSearchResponse {
    query: Option<WikimediaSearchQuery>,
}

#[derive(Debug, Deserialize)]
struct WikimediaSearchQuery {
    #[serde(default)]
    search: Vec<WikimediaSearchHit>,
}

#[derive(Debug, Deserialize)]
struct WikimediaSearchHit {
    title: String,
}

#[derive(Debug, Deserialize)]
struct WikimediaImagesResponse {
    query: Option<WikimediaPagesQuery>,
}

#[derive(Debug, Deserialize)]
struct WikimediaPagesQuery {
    #[serde(default)]
    pages: HashMap<String, WikimediaPage>,
}

#[derive(Debug, Deserialize)]
struct WikimediaPage {
    #[serde(default)]
    images: Vec<WikimediaImageTitle>,
    #[serde(default)]
    imageinfo: Vec<WikimediaImageInfo>,
}

#[derive(Debug, Deserialize)]
struct WikimediaImageTitle {
    title: String,
}

#[derive(Debug, Deserialize)]
struct WikimediaImageInfo {
    url: Option<String>,
}

/// Percent-encodes a UTF-8 string for URL query/path segments (RFC 3986 unreserved).
pub fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 3);
    for byte in input.as_bytes() {
        match *byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char);
            }
            b => {
                out.push('%');
                out.push_str(&format!("{b:02X}"));
            }
        }
    }
    out
}

/// Expands `{term}`, `{expression}`, and `{reading}` placeholders in a custom audio URL.
pub fn expand_url_template(template: &str, expression: &str, reading: &str) -> String {
    let enc_expr = percent_encode(expression);
    let enc_read = percent_encode(reading);
    template
        .replace("{term}", &enc_expr)
        .replace("{expression}", &enc_expr)
        .replace("{reading}", &enc_read)
}

/// Detects the audio file extension from magic bytes, Content-Type, or URL path.
pub fn detect_audio_extension(content_type: Option<&str>, url: &str, bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"ID3")
        || (bytes.len() >= 2 && bytes[0] == 0xFF && (bytes[1] & 0xE0) == 0xE0)
    {
        return "mp3";
    }
    if bytes.starts_with(b"OggS") {
        return "ogg";
    }
    if bytes.starts_with(b"RIFF") {
        return "wav";
    }
    if bytes.starts_with(b"fLaC") {
        return "flac";
    }
    if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
        return "m4a";
    }

    if let Some(ct) = content_type {
        let lower = ct.to_ascii_lowercase();
        if lower.contains("ogg") || lower.contains("vorbis") || lower.contains("opus") {
            return "ogg";
        }
        if lower.contains("wav") {
            return "wav";
        }
        if lower.contains("flac") {
            return "flac";
        }
        if lower.contains("mp4") || lower.contains("m4a") || lower.contains("aac") {
            return "m4a";
        }
        if lower.contains("mpeg") || lower.contains("mp3") {
            return "mp3";
        }
    }

    let path = url.split('?').next().unwrap_or(url).to_ascii_lowercase();
    for ext in ["ogg", "oga", "opus", "wav", "flac", "m4a", "mp3"] {
        if path.ends_with(&format!(".{ext}")) {
            return if ext == "oga" { "ogg" } else { ext };
        }
    }

    "mp3"
}

/// Returns `true` if the payload looks like a non-empty binary audio file rather than HTML/JSON.
pub fn is_valid_audio_payload(content_type: Option<&str>, bytes: &[u8]) -> bool {
    if bytes.len() < 128 {
        return false;
    }
    if let Some(ct) = content_type {
        let lower = ct.to_ascii_lowercase();
        if lower.contains("text/html")
            || lower.contains("application/json")
            || lower.contains("text/plain")
        {
            return false;
        }
    }
    let trimmed = bytes
        .iter()
        .copied()
        .skip_while(|b| b.is_ascii_whitespace())
        .take(16)
        .collect::<Vec<u8>>();
    if trimmed.starts_with(b"<!")
        || trimmed.starts_with(b"<html")
        || trimmed.starts_with(b"<HTML")
        || trimmed.starts_with(b"{")
        || trimmed.starts_with(b"[")
    {
        return false;
    }
    true
}

async fn download_audio_url(
    client: &reqwest::Client,
    url: &str,
    source_name: &str,
) -> Option<FetchedAudio> {
    let resp = client.get(url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let bytes = resp.bytes().await.ok()?.to_vec();
    if !is_valid_audio_payload(content_type.as_deref(), &bytes) {
        return None;
    }
    let ext = detect_audio_extension(content_type.as_deref(), url, &bytes);
    Some(FetchedAudio {
        bytes,
        extension: ext.to_string(),
        source_name: source_name.to_string(),
    })
}

async fn fetch_jpod101(
    client: &reqwest::Client,
    expression: &str,
    reading: &str,
    source_name: &str,
) -> Option<FetchedAudio> {
    let kana = if reading.is_empty() { expression } else { reading };
    let mut url = format!(
        "https://assets.languagepod101.com/dictionary/japanese/audiomp3.php?kana={}",
        percent_encode(kana)
    );
    if !expression.is_empty() && expression != kana {
        url.push_str("&kanji=");
        url.push_str(&percent_encode(expression));
    }
    let fetched = download_audio_url(client, &url, source_name).await?;
    if md5_hex(&fetched.bytes) == JPOD101_SILENT_MD5 {
        return None;
    }
    Some(fetched)
}

async fn fetch_jisho(
    client: &reqwest::Client,
    expression: &str,
    reading: &str,
    source_name: &str,
) -> Option<FetchedAudio> {
    let mut queries = Vec::new();
    if !expression.is_empty() {
        queries.push(expression);
    }
    if !reading.is_empty() && reading != expression {
        queries.push(reading);
    }

    for q in queries {
        let search_url = format!("https://jisho.org/search/{}", percent_encode(q));
        let Ok(resp) = client.get(&search_url).send().await else {
            continue;
        };
        if !resp.status().is_success() {
            continue;
        }
        let Ok(html) = resp.text().await else {
            continue;
        };
        for caps in JISHO_SOURCE_RE.captures_iter(&html) {
            let raw_src = &caps[1];
            let audio_url = if raw_src.starts_with("//") {
                format!("https:{raw_src}")
            } else if raw_src.starts_with("http") {
                raw_src.to_string()
            } else {
                continue;
            };
            if let Some(fetched) = download_audio_url(client, &audio_url, source_name).await {
                return Some(fetched);
            }
        }
    }
    None
}

async fn resolve_wikimedia_file_url(
    client: &reqwest::Client,
    api_base: &str,
    file_title: &str,
) -> Option<String> {
    let url = format!(
        "{api_base}?action=query&titles={}&prop=imageinfo&iiprop=url&format=json",
        percent_encode(file_title)
    );
    let resp = client.get(&url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let parsed: WikimediaImagesResponse = resp.json().await.ok()?;
    let pages = parsed.query?.pages;
    pages
        .into_values()
        .flat_map(|p| p.imageinfo)
        .find_map(|info| info.url)
}

fn is_audio_filename(title: &str) -> bool {
    let lower = title.to_ascii_lowercase();
    lower.ends_with(".ogg")
        || lower.ends_with(".oga")
        || lower.ends_with(".mp3")
        || lower.ends_with(".wav")
}

async fn fetch_lingua_libre(
    client: &reqwest::Client,
    expression: &str,
    reading: &str,
    source_name: &str,
) -> Option<FetchedAudio> {
    let term = if expression.is_empty() { reading } else { expression };
    let search_url = format!(
        "https://commons.wikimedia.org/w/api.php?action=query&list=search&srnamespace=6&srsearch=LL-Q5287%20{}&srlimit=5&format=json",
        percent_encode(term)
    );
    let resp = client.get(&search_url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let parsed: WikimediaSearchResponse = resp.json().await.ok()?;
    let hits = parsed.query?.search;
    for hit in hits {
        if !is_audio_filename(&hit.title) {
            continue;
        }
        if let Some(file_url) =
            resolve_wikimedia_file_url(client, "https://commons.wikimedia.org/w/api.php", &hit.title)
                .await
            && let Some(fetched) = download_audio_url(client, &file_url, source_name).await
        {
            return Some(fetched);
        }
    }
    None
}

async fn fetch_wiktionary(
    client: &reqwest::Client,
    expression: &str,
    reading: &str,
    source_name: &str,
) -> Option<FetchedAudio> {
    let term = if expression.is_empty() { reading } else { expression };
    let api_url = format!(
        "https://en.wiktionary.org/w/api.php?action=query&titles={}&prop=images&format=json",
        percent_encode(term)
    );
    let resp = client.get(&api_url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let parsed: WikimediaImagesResponse = resp.json().await.ok()?;
    let pages = parsed.query?.pages;
    for page in pages.into_values() {
        for img in page.images {
            if !img.title.starts_with("File:Ja-") || !is_audio_filename(&img.title) {
                continue;
            }
            if let Some(file_url) =
                resolve_wikimedia_file_url(client, "https://en.wiktionary.org/w/api.php", &img.title)
                    .await
                && let Some(fetched) = download_audio_url(client, &file_url, source_name).await
            {
                return Some(fetched);
            }
        }
    }
    None
}

async fn fetch_custom(
    client: &reqwest::Client,
    template: &str,
    expression: &str,
    reading: &str,
    source_name: &str,
) -> Option<FetchedAudio> {
    let url = expand_url_template(template, expression, reading);
    download_audio_url(client, &url, source_name).await
}

async fn fetch_custom_json(
    client: &reqwest::Client,
    template: &str,
    expression: &str,
    reading: &str,
    source_name: &str,
) -> Option<FetchedAudio> {
    let url = expand_url_template(template, expression, reading);
    let resp = client.get(&url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let list: YomitanAudioSourceList = resp.json().await.ok()?;
    for item in list.audio_sources {
        if item.url.trim().is_empty() {
            continue;
        }
        if let Some(fetched) = download_audio_url(client, &item.url, source_name).await {
            return Some(fetched);
        }
    }
    None
}

/// Convenience helper for CLI/UI "Test Audio Lookup" using `AudioConfig` timeout & sources.
pub async fn test_expression_audio(
    audio_cfg: &AudioConfig,
    expression: &str,
    reading: &str,
) -> anyhow::Result<Option<FetchedAudio>> {
    let client = reqwest::Client::builder()
        .user_agent("jpautomine/0.1")
        .timeout(Duration::from_secs(audio_cfg.timeout_secs.max(1)))
        .build()?;
    Ok(fetch_expression_audio(&client, &audio_cfg.sources, expression, reading).await)
}

/// Queries enabled `sources` in priority order and returns the first valid audio clip.
pub async fn fetch_expression_audio(
    client: &reqwest::Client,
    sources: &[AudioSourceConfig],
    expression: &str,
    reading: &str,
) -> Option<FetchedAudio> {
    for source in sources.iter().filter(|s| s.enabled) {
        let fetched = match source.kind {
            AudioSourceKind::Jpod101 => {
                fetch_jpod101(client, expression, reading, &source.name).await
            }
            AudioSourceKind::Jisho => fetch_jisho(client, expression, reading, &source.name).await,
            AudioSourceKind::LinguaLibre => {
                fetch_lingua_libre(client, expression, reading, &source.name).await
            }
            AudioSourceKind::Wiktionary => {
                fetch_wiktionary(client, expression, reading, &source.name).await
            }
            AudioSourceKind::Custom => {
                if let Some(url) = &source.url {
                    fetch_custom(client, url, expression, reading, &source.name).await
                } else {
                    None
                }
            }
            AudioSourceKind::CustomJson => {
                if let Some(url) = &source.url {
                    fetch_custom_json(client, url, expression, reading, &source.name).await
                } else {
                    None
                }
            }
        };
        if fetched.is_some() {
            return fetched;
        }
    }
    None
}

/// Fetches expression audio for a batch of `(job_id, expression, reading)` tuples,
/// deduplicating identical `(expression, reading)` pairs and bounding concurrency.
pub async fn fetch_expression_audio_batch(
    jobs: &[(usize, String, String)],
    audio_cfg: &AudioConfig,
    emitter: &EventEmitter,
) -> Vec<(usize, Option<FetchedAudio>)> {
    if jobs.is_empty() || !audio_cfg.enabled || !audio_cfg.sources.iter().any(|s| s.enabled) {
        return jobs.iter().map(|(id, _, _)| (*id, None)).collect();
    }

    let client = match reqwest::Client::builder()
        .user_agent("jpautomine/0.1")
        .timeout(Duration::from_secs(audio_cfg.timeout_secs.max(1)))
        .build()
    {
        Ok(c) => c,
        Err(_) => return jobs.iter().map(|(id, _, _)| (*id, None)).collect(),
    };

    let mut unique_keys: Vec<(String, String)> = Vec::new();
    let mut key_index: HashMap<(String, String), usize> = HashMap::new();
    let mut job_to_unique: Vec<(usize, usize, String)> = Vec::with_capacity(jobs.len());

    for (id, expr, read) in jobs {
        let key = (expr.clone(), read.clone());
        let u_idx = if let Some(&existing) = key_index.get(&key) {
            existing
        } else {
            let idx = unique_keys.len();
            unique_keys.push(key.clone());
            key_index.insert(key, idx);
            idx
        };
        job_to_unique.push((*id, u_idx, expr.clone()));
    }

    let sem = Arc::new(Semaphore::new(audio_cfg.concurrency.max(1)));
    let sources = Arc::new(audio_cfg.sources.clone());
    let mut set = JoinSet::new();

    for (u_idx, (expr, read)) in unique_keys.iter().cloned().enumerate() {
        let sem = Arc::clone(&sem);
        let client = client.clone();
        let sources = Arc::clone(&sources);
        set.spawn(async move {
            let _permit = sem.acquire().await.ok();
            let res = fetch_expression_audio(&client, &sources, &expr, &read).await;
            (u_idx, expr, res)
        });
    }

    let total = unique_keys.len();
    let mut unique_results: Vec<Option<FetchedAudio>> = vec![None; total];
    let mut completed = 0usize;

    while let Some(joined) = set.join_next().await {
        if let Ok((u_idx, word, res)) = joined {
            completed += 1;
            let found_source = res.as_ref().map(|a| a.source_name.clone());
            unique_results[u_idx] = res;
            emitter
                .emit(MiningEvent::ExpressionAudioProgress {
                    current: completed,
                    total,
                    word,
                    found_source,
                })
                .await;
        }
    }

    job_to_unique
        .into_iter()
        .map(|(id, u_idx, _)| (id, unique_results.get(u_idx).cloned().flatten()))
        .collect()
}

/// Computes the lowercase hex RFC 1321 MD5 digest of `data`.
pub fn md5_hex(data: &[u8]) -> String {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    const K: [u32; 64] = [
        0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613,
        0xfd469501, 0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193,
        0xa679438e, 0x49b40821, 0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d,
        0x02441453, 0xd8a1e681, 0xe7d3fbc8, 0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed,
        0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a, 0xfffa3942, 0x8771f681, 0x6d9d6122,
        0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70, 0x289b7ec6, 0xeaa127fa,
        0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665, 0xf4292244,
        0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
        0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb,
        0xeb86d391,
    ];

    let mut msg = data.to_vec();
    let bit_len = (data.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_le_bytes());

    let (mut a0, mut b0, mut c0, mut d0) =
        (0x67452301u32, 0xefcdab89u32, 0x98badcfeu32, 0x10325476u32);

    for chunk in msg.chunks_exact(64) {
        let mut m = [0u32; 16];
        for (i, word) in m.iter_mut().enumerate() {
            *word = u32::from_le_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }

        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i {
                0..=15 => ((b & c) | ((!b) & d), i),
                16..=31 => ((d & b) | ((!d) & c), (5 * i + 1) % 16),
                32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | (!d)), (7 * i) % 16),
            };
            let temp = d;
            d = c;
            c = b;
            let sum = a.wrapping_add(f).wrapping_add(K[i]).wrapping_add(m[g]);
            b = b.wrapping_add(sum.rotate_left(S[i]));
            a = temp;
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }

    let mut out = String::with_capacity(32);
    for word in [a0, b0, c0, d0] {
        for byte in word.to_le_bytes() {
            out.push_str(&format!("{byte:02x}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn md5_matches_rfc1321_vectors() {
        assert_eq!(md5_hex(b""), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(md5_hex(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
    }

    #[test]
    fn detects_audio_extensions_and_expands_templates() {
        let mut mp3 = b"ID3".to_vec();
        mp3.resize(200, 0);
        assert_eq!(detect_audio_extension(None, "http://x/a", &mp3), "mp3");

        let mut ogg = b"OggS".to_vec();
        ogg.resize(200, 0);
        assert_eq!(detect_audio_extension(None, "http://x/a", &ogg), "ogg");

        let expanded = expand_url_template(
            "http://localhost:5050/?term={term}&reading={reading}",
            "猫",
            "ねこ",
        );
        assert_eq!(
            expanded,
            "http://localhost:5050/?term=%E7%8C%AB&reading=%E3%81%AD%E3%81%93"
        );
    }

    #[tokio::test]
    async fn custom_and_custom_json_fetch_and_fallback() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        tokio::spawn(async move {
            for _ in 0..4 {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let path = req
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .unwrap_or("/");

                    if path.starts_with("/json") {
                        let body = format!(
                            r#"{{"type":"audioSourceList","audioSources":[{{"name":"Dead","url":"http://{addr}/missing"}},{{"name":"Good","url":"http://{addr}/good.ogg"}}]}}"#
                        );
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = socket.write_all(resp.as_bytes()).await;
                    } else if path == "/good.ogg" {
                        let mut audio = b"OggS".to_vec();
                        audio.resize(256, 1);
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: audio/ogg\r\nContent-Length: {}\r\n\r\n",
                            audio.len()
                        );
                        let _ = socket.write_all(header.as_bytes()).await;
                        let _ = socket.write_all(&audio).await;
                    } else if path.starts_with("/direct") {
                        let mut audio = b"ID3".to_vec();
                        audio.resize(256, 2);
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: audio/mpeg\r\nContent-Length: {}\r\n\r\n",
                            audio.len()
                        );
                        let _ = socket.write_all(header.as_bytes()).await;
                        let _ = socket.write_all(&audio).await;
                    } else {
                        let _ = socket
                            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")
                            .await;
                    }
                });
            }
        });

        let client = reqwest::Client::new();
        let json_sources = vec![AudioSourceConfig {
            name: "Local JSON".into(),
            kind: AudioSourceKind::CustomJson,
            url: Some(format!("http://{addr}/json?term={{term}}&reading={{reading}}")),
            enabled: true,
        }];
        let fetched = fetch_expression_audio(&client, &json_sources, "猫", "ねこ")
            .await
            .expect("custom-json should fall back to /good.ogg");
        assert_eq!(fetched.extension, "ogg");
        assert_eq!(fetched.source_name, "Local JSON");
        assert_eq!(fetched.bytes.len(), 256);

        let direct_sources = vec![AudioSourceConfig {
            name: "Direct".into(),
            kind: AudioSourceKind::Custom,
            url: Some(format!("http://{addr}/direct?w={{expression}}")),
            enabled: true,
        }];
        let direct = fetch_expression_audio(&client, &direct_sources, "猫", "ねこ")
            .await
            .expect("custom direct should return mp3");
        assert_eq!(direct.extension, "mp3");
    }
}
