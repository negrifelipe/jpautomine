use std::io::Write;

use anyhow::{Context, Result};
use tempfile::NamedTempFile;

use super::{DictionaryManager, InstalledDictionary};
pub use crate::tokenizer::download::DownloadProgress;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecommendedDict {
    JmDict,
    JmneDict,
    Jiten,
    Bccwj,
    Accent,
}

impl RecommendedDict {
    pub const ALL: &'static [RecommendedDict] = &[
        Self::JmDict,
        Self::JmneDict,
        Self::Jiten,
        Self::Bccwj,
        Self::Accent,
    ];

    pub fn display_name(self) -> &'static str {
        match self {
            Self::JmDict => "JMdict",
            Self::JmneDict => "JMnedict",
            Self::Jiten => "Jiten",
            Self::Bccwj => "BCCWJ",
            Self::Accent => "アクセント辞典",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::JmDict => "Japanese-English general dictionary (yomidevs/jmdict-yomitan)",
            Self::JmneDict => "Japanese proper names & places (yomidevs/jmdict-yomitan)",
            Self::Jiten => "Media-based frequency rankings (jiten.moe)",
            Self::Bccwj => "Balanced Corpus of Contemporary Written Japanese frequency",
            Self::Accent => "Kanjium Japanese pitch accent dictionary",
        }
    }

    pub fn url(self) -> &'static str {
        match self {
            Self::JmDict => {
                "https://github.com/yomidevs/jmdict-yomitan/releases/latest/download/JMdict_english.zip"
            }
            Self::JmneDict => {
                "https://github.com/yomidevs/jmdict-yomitan/releases/latest/download/JMnedict.zip"
            }
            Self::Jiten => "https://api.jiten.moe/api/frequency-list/download?downloadType=yomitan",
            Self::Bccwj => {
                "https://github.com/Kuuuube/yomitan-dictionaries/releases/download/yomitan-permalink/BCCWJ_SUW_LUW_combined.zip"
            }
            Self::Accent => {
                "https://github.com/toasted-nutbread/yomichan-pitch-accent-dictionary/releases/download/1.0.0/kanjium_pitch_accents.zip"
            }
        }
    }
}

pub async fn download_and_import_recommended<F>(
    mgr: &mut DictionaryManager,
    dict: RecommendedDict,
    low_ram: bool,
    on_progress: F,
) -> Result<InstalledDictionary>
where
    F: FnMut(DownloadProgress),
{
    download_and_import_zip_from_url(mgr, dict.url(), low_ram, on_progress).await
}

pub async fn download_and_import_zip_from_url<F>(
    mgr: &mut DictionaryManager,
    url: &str,
    low_ram: bool,
    mut on_progress: F,
) -> Result<InstalledDictionary>
where
    F: FnMut(DownloadProgress),
{
    let client = reqwest::Client::builder()
        .user_agent("jpautomine/0.1")
        .build()
        .context("failed to build HTTP client")?;

    let mut resp = client
        .get(url)
        .send()
        .await
        .with_context(|| format!("failed to download dictionary from {url}"))?
        .error_for_status()
        .with_context(|| format!("HTTP error downloading dictionary from {url}"))?;

    let total_bytes = resp.content_length();
    let mut zip_temp = NamedTempFile::new_in(mgr.dicts_dir())
        .context("failed to create temporary file for dictionary zip")?;
    let mut downloaded_bytes = 0u64;

    while let Some(chunk) = resp
        .chunk()
        .await
        .context("failed while streaming dictionary zip")?
    {
        zip_temp
            .write_all(&chunk)
            .context("failed to write dictionary zip chunk")?;
        downloaded_bytes += chunk.len() as u64;
        on_progress(DownloadProgress {
            downloaded_bytes,
            total_bytes,
        });
    }

    zip_temp.flush()?;
    // Close the open file handle before passing the path to C++ hoshidicts::import.
    let temp_path = zip_temp.into_temp_path();
    mgr.import_zip(&temp_path, low_ram)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dictionary::DictionaryLookup;
    use std::io::Cursor;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use zip::write::SimpleFileOptions;

    #[tokio::test]
    async fn downloads_and_imports_yomitan_zip_from_url() {
        let mut zip_buf = Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut zip_buf);
            let opts = SimpleFileOptions::default();

            zip.start_file("index.json", opts).unwrap();
            zip.write_all(br#"{"title":"RemoteDict","format":3,"revision":"1"}"#)
                .unwrap();

            zip.start_file("term_bank_1.json", opts).unwrap();
            zip.write_all(r#"[["犬","いぬ","n","n",100,["dog"],1,""]]"#.as_bytes())
                .unwrap();

            zip.finish().unwrap();
        }
        let zip_bytes = zip_buf.into_inner();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let payload = zip_bytes.clone();
        tokio::spawn(async move {
            if let Ok((mut socket, _)) = listener.accept().await {
                let mut req_buf = [0u8; 1024];
                let _ = socket.read(&mut req_buf).await;
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    payload.len()
                );
                let _ = socket.write_all(header.as_bytes()).await;
                let _ = socket.write_all(&payload).await;
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let mut mgr = DictionaryManager::open(dir.path().to_path_buf()).unwrap();
        let url = format!("http://{addr}/RemoteDict.zip");
        let mut updates = Vec::new();

        let installed = download_and_import_zip_from_url(&mut mgr, &url, false, |p| {
            updates.push(p);
        })
        .await
        .unwrap();

        assert_eq!(installed.title, "RemoteDict");
        assert!(!updates.is_empty());
        assert_eq!(mgr.list().len(), 1);

        let engine = mgr.load_engine().unwrap();
        let entry = engine.lookup("犬", Some("いぬ")).unwrap().unwrap();
        assert_eq!(entry.expression, "犬");
    }
}
