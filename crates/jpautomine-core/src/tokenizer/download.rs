use std::fs::{self, File};
use std::io::{self, Seek, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use tempfile::NamedTempFile;
use zip::ZipArchive;

use crate::config::Config;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SudachiDictVariant {
    Small,
    #[default]
    Core,
    Full,
}

impl SudachiDictVariant {
    pub fn filename(self) -> &'static str {
        match self {
            SudachiDictVariant::Small => "system_small.dic",
            SudachiDictVariant::Core => "system_core.dic",
            SudachiDictVariant::Full => "system_full.dic",
        }
    }

    pub fn url(self) -> &'static str {
        match self {
            SudachiDictVariant::Small => {
                "http://sudachi.s3-website-ap-northeast-1.amazonaws.com/sudachidict/v1/sudachi-dictionary-latest-small.zip"
            }
            SudachiDictVariant::Core => {
                "http://sudachi.s3-website-ap-northeast-1.amazonaws.com/sudachidict/v1/sudachi-dictionary-latest-core.zip"
            }
            SudachiDictVariant::Full => {
                "http://sudachi.s3-website-ap-northeast-1.amazonaws.com/sudachidict/v1/sudachi-dictionary-latest-full.zip"
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DownloadProgress {
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
}

pub fn default_sudachi_dir() -> Result<PathBuf> {
    Ok(Config::data_dir()?.join("sudachi"))
}

pub async fn download_sudachi_dict<F>(
    variant: SudachiDictVariant,
    on_progress: F,
) -> Result<PathBuf>
where
    F: FnMut(DownloadProgress),
{
    let dest_dir = default_sudachi_dir()?;
    download_sudachi_dict_from_url(variant.url(), &dest_dir, variant.filename(), on_progress).await
}

pub async fn download_sudachi_dict_from_url<F>(
    url: &str,
    dest_dir: &Path,
    expected_filename: &str,
    mut on_progress: F,
) -> Result<PathBuf>
where
    F: FnMut(DownloadProgress),
{
    fs::create_dir_all(dest_dir)
        .with_context(|| format!("failed to create Sudachi directory {}", dest_dir.display()))?;

    let mut resp = reqwest::Client::new()
        .get(url)
        .send()
        .await
        .with_context(|| format!("failed to download Sudachi dictionary from {url}"))?
        .error_for_status()
        .with_context(|| format!("HTTP error downloading Sudachi dictionary from {url}"))?;

    let total_bytes = resp.content_length();
    let mut zip_temp = NamedTempFile::new_in(dest_dir)
        .context("failed to create temporary file for Sudachi zip")?;
    let mut downloaded_bytes = 0u64;

    while let Some(chunk) = resp
        .chunk()
        .await
        .context("failed while streaming Sudachi dictionary zip")?
    {
        zip_temp
            .write_all(&chunk)
            .context("failed to write Sudachi zip chunk")?;
        downloaded_bytes += chunk.len() as u64;
        on_progress(DownloadProgress {
            downloaded_bytes,
            total_bytes,
        });
    }

    zip_temp.flush()?;
    zip_temp.rewind()?;

    let mut archive =
        ZipArchive::new(zip_temp.as_file()).context("failed to open downloaded Sudachi zip")?;

    let entry_index = find_dic_entry(&mut archive, expected_filename)?;
    let mut entry = archive.by_index(entry_index)?;

    let final_path = dest_dir.join(expected_filename);
    let part_path = dest_dir.join(format!("{expected_filename}.part"));
    {
        let mut out_file = File::create(&part_path)
            .with_context(|| format!("failed to create {}", part_path.display()))?;
        io::copy(&mut entry, &mut out_file)
            .context("failed to extract Sudachi .dic from zip")?;
        out_file.flush()?;
    }

    fs::rename(&part_path, &final_path).with_context(|| {
        format!(
            "failed to move extracted dictionary to {}",
            final_path.display()
        )
    })?;

    Ok(final_path)
}

fn find_dic_entry<R: io::Read + io::Seek>(
    archive: &mut ZipArchive<R>,
    expected_filename: &str,
) -> Result<usize> {
    let mut fallback = None;
    for i in 0..archive.len() {
        let file = archive.by_index(i)?;
        if file.is_dir() {
            continue;
        }
        let name = file.name();
        if name.ends_with(expected_filename) {
            return Ok(i);
        }
        if fallback.is_none() && name.ends_with(".dic") {
            fallback = Some(i);
        }
    }
    fallback.with_context(|| {
        format!("no `.dic` file (expected `{expected_filename}`) found inside Sudachi archive")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use zip::write::SimpleFileOptions;

    #[tokio::test]
    async fn streams_and_extracts_sudachi_dic_from_zip() {
        let mut zip_buf = io::Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut zip_buf);
            let opts = SimpleFileOptions::default();
            zip.start_file("sudachi-dictionary-test-core/system_core.dic", opts)
                .unwrap();
            zip.write_all(b"SUDACHI_FAKE_DIC_DATA").unwrap();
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
        let url = format!("http://{addr}/sudachi-dictionary-latest-core.zip");
        let mut progress_updates = Vec::new();

        let out_path =
            download_sudachi_dict_from_url(&url, dir.path(), "system_core.dic", |p| {
                progress_updates.push(p);
            })
            .await
            .unwrap();

        assert_eq!(out_path, dir.path().join("system_core.dic"));
        assert_eq!(fs::read(&out_path).unwrap(), b"SUDACHI_FAKE_DIC_DATA");
        assert!(!progress_updates.is_empty());
        assert_eq!(
            progress_updates.last().unwrap().downloaded_bytes,
            zip_bytes.len() as u64
        );
    }
}
