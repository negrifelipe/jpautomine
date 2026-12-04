pub mod download;
pub mod filter;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Result;
use sudachi::analysis::Mode;
use sudachi::analysis::Tokenize;
use sudachi::analysis::stateless_tokenizer::StatelessTokenizer;
use sudachi::config::Config as SudachiConfig;
use sudachi::dic::dictionary::JapaneseDictionary;

use crate::config::Config;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub surface: String,
    pub lemma: String,
    pub normalized_form: String,
    pub reading_katakana: String,
    pub reading_hiragana: String,
    pub pos: Vec<String>,
    pub char_start: usize,
    pub char_end: usize,
    pub byte_start: usize,
    pub byte_end: usize,
}

/// Converts katakana characters (`ァ`..=`ヶ`) to hiragana (`ぁ`..=`ゖ`).
pub fn katakana_to_hiragana(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '\u{30A1}'..='\u{30F6}' => char::from_u32(c as u32 - 0x60).unwrap_or(c),
            other => other,
        })
        .collect()
}

pub trait Tokenizer: Send + Sync {
    fn tokenize(&self, text: &str) -> Result<Vec<Token>>;
}

pub struct SudachiTokenizer {
    inner: StatelessTokenizer<Arc<JapaneseDictionary>>,
}

impl SudachiTokenizer {
    pub fn from_dict_path(path: &Path) -> Result<Self> {
        if !path.is_file() {
            anyhow::bail!("Sudachi dictionary file not found at {}", path.display());
        }
        let cfg = SudachiConfig::new_embedded()
            .map_err(|e| anyhow::anyhow!("failed to load embedded Sudachi config: {e}"))?
            .with_system_dic(path.to_path_buf());
        let dict = JapaneseDictionary::from_cfg(&cfg).map_err(|e| {
            let msg = e.to_string();
            if msg.contains("V0") {
                anyhow::anyhow!(
                    "failed to load Sudachi dictionary {}: {msg} (legacy V0 Sudachi dictionary detected; re-download the V1 dictionary with: jpautomine dict download-sudachi)",
                    path.display()
                )
            } else {
                anyhow::anyhow!("failed to load Sudachi dictionary {}: {msg}", path.display())
            }
        })?;
        Ok(Self {
            inner: StatelessTokenizer::new(Arc::new(dict)),
        })
    }

    pub fn from_config(config: &Config) -> Result<Self> {
        let path = resolve_sudachi_dict_path(config)?;
        Self::from_dict_path(&path)
    }
}

impl Tokenizer for SudachiTokenizer {
    fn tokenize(&self, text: &str) -> Result<Vec<Token>> {
        let morphemes = self
            .inner
            .tokenize(text, Mode::C, false)
            .map_err(|e| anyhow::anyhow!("Sudachi tokenization failed: {e}"))?;

        let mut tokens = Vec::with_capacity(morphemes.len());
        for m in morphemes.iter() {
            let reading_katakana = m.reading_form().to_string();
            let reading_hiragana = katakana_to_hiragana(&reading_katakana);
            tokens.push(Token {
                surface: m.surface().to_string(),
                lemma: m.dictionary_form().to_string(),
                normalized_form: m.normalized_form().to_string(),
                reading_katakana,
                reading_hiragana,
                pos: m.part_of_speech().to_vec(),
                char_start: m.begin_c(),
                char_end: m.end_c(),
                byte_start: m.begin(),
                byte_end: m.end(),
            });
        }
        Ok(tokens)
    }
}

pub fn resolve_sudachi_dict_path(config: &Config) -> Result<PathBuf> {
    if let Some(p) = &config.tokenizer.sudachi_dict_path {
        if p.is_file() {
            return Ok(p.clone());
        }
        anyhow::bail!(
            "configured Sudachi dictionary not found at {}",
            p.display()
        );
    }

    if let Some(env_path) = std::env::var_os("SUDACHI_DICT_PATH") {
        let p = PathBuf::from(env_path);
        if p.is_file() {
            return Ok(p);
        }
    }

    let sudachi_dir = Config::data_dir()?.join("sudachi");
    for candidate in [
        "system_core.dic",
        "system_full.dic",
        "system_small.dic",
        "system.dic",
    ] {
        let p = sudachi_dir.join(candidate);
        if p.is_file() {
            return Ok(p);
        }
    }

    anyhow::bail!(
        "Sudachi system dictionary not found. Place `system_core.dic` in {} or set `tokenizer.sudachi_dict_path` in config.toml",
        sudachi_dir.display()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_katakana_to_hiragana() {
        assert_eq!(katakana_to_hiragana("カタカナ"), "かたかな");
        assert_eq!(katakana_to_hiragana("東京トウキョウ"), "東京とうきょう");
        assert_eq!(katakana_to_hiragana("コーヒー"), "こーひー");
    }

    #[test]
    fn missing_dict_returns_clear_error() {
        let mut cfg = Config::default();
        cfg.tokenizer.sudachi_dict_path = Some(PathBuf::from("/nonexistent/system_core.dic"));
        let err = SudachiTokenizer::from_config(&cfg).err().unwrap();
        assert!(err.to_string().contains("not found"));
    }
}
