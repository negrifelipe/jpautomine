use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use directories::BaseDirs;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum UiTheme {
    #[default]
    Dark,
    Light,
}

/// Top-level configuration for `jpautomine`.
///
/// Passed by reference into the core pipeline so `jpautomine-core` never
/// depends on disk I/O directly.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    pub anki: AnkiConfig,
    pub filters: FilterConfig,
    pub tokenizer: TokenizerConfig,
    pub media: MediaConfig,
    pub audio: AudioConfig,
    pub glossary: GlossaryConfig,
    pub subtitles: SubtitleFilterConfig,
    /// Whether the first-run GUI onboarding wizard has been completed.
    #[serde(default)]
    pub onboarding_completed: bool,
    /// Preferred GUI color theme (`dark` or `light`).
    #[serde(default)]
    pub theme: UiTheme,
    /// Maps **Anki Note Type field name -> `CardData` key or Yomitan `{marker}` template**.
    pub field_mapping: BTreeMap<String, String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            anki: AnkiConfig::default(),
            filters: FilterConfig::default(),
            tokenizer: TokenizerConfig::default(),
            media: MediaConfig::default(),
            audio: AudioConfig::default(),
            glossary: GlossaryConfig::default(),
            subtitles: SubtitleFilterConfig::default(),
            onboarding_completed: false,
            theme: UiTheme::default(),
            field_mapping: default_field_mapping(),
        }
    }
}

fn default_field_mapping() -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    map.insert("Expression".into(), "expression".into());
    map.insert("Reading".into(), "reading".into());
    map.insert("Sentence".into(), "sentence_highlighted".into());
    map.insert("MainDefinition".into(), "glossary_first".into());
    map.insert("Glossary".into(), "glossary_all".into());
    map.insert("PitchPosition".into(), "pitch_accent".into());
    map.insert("FreqSort".into(), "frequency_rank".into());
    map.insert("SentenceAudio".into(), "sentence_audio".into());
    map.insert("Picture".into(), "picture".into());
    map.insert("MiscInfo".into(), "source_filename".into());
    map
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AnkiConfig {
    pub url: String,
    pub target_deck: String,
    pub known_decks: Vec<String>,
    pub known_word_fields: Vec<String>,
    pub note_type: String,
    pub tags: Vec<String>,
    pub allow_duplicate: bool,
    /// When `true`, excludes Anki `New` cards (`-is:new`) from known vocabulary.
    #[serde(default)]
    pub ignore_new_cards: bool,
}

impl Default for AnkiConfig {
    fn default() -> Self {
        Self {
            url: "http://127.0.0.1:8765".into(),
            target_deck: "Japanese::Mining".into(),
            known_decks: vec!["Japanese".into()],
            known_word_fields: vec![
                "Expression".into(),
                "Word".into(),
                "Vocab".into(),
                "Front".into(),
            ],
            note_type: "Lapis".into(),
            tags: vec!["jpautomine".into()],
            allow_duplicate: false,
            ignore_new_cards: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct DerivedFormsConfig {
    /// When `true`, derived forms of known/ignored words are also treated as known.
    pub enabled: bool,
    pub verb_stem_nouns: bool,
    pub honorific_prefixes: bool,
    pub potential_passive: bool,
    pub adverbial_forms: bool,
    pub verb_adj_variants: bool,
    pub appearance_impression: bool,
    pub adjective_nouns: bool,
    pub degree: bool,
    pub feelings_tendencies: bool,
    pub tendency: bool,
    pub intensifying_ma: bool,
}

impl Default for DerivedFormsConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            verb_stem_nouns: true,
            honorific_prefixes: true,
            potential_passive: true,
            adverbial_forms: true,
            verb_adj_variants: true,
            appearance_impression: true,
            adjective_nouns: true,
            degree: true,
            feelings_tendencies: true,
            tendency: true,
            intensifying_ma: true,
        }
    }
}

impl DerivedFormsConfig {
    pub fn enable_all_categories(&mut self) {
        self.verb_stem_nouns = true;
        self.honorific_prefixes = true;
        self.potential_passive = true;
        self.adverbial_forms = true;
        self.verb_adj_variants = true;
        self.appearance_impression = true;
        self.adjective_nouns = true;
        self.degree = true;
        self.feelings_tendencies = true;
        self.tendency = true;
        self.intensifying_ma = true;
    }

    pub fn disable_all_categories(&mut self) {
        self.verb_stem_nouns = false;
        self.honorific_prefixes = false;
        self.potential_passive = false;
        self.adverbial_forms = false;
        self.verb_adj_variants = false;
        self.appearance_impression = false;
        self.adjective_nouns = false;
        self.degree = false;
        self.feelings_tendencies = false;
        self.tendency = false;
        self.intensifying_ma = false;
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct FilterConfig {
    pub only_i_plus_one: bool,
    pub exclude_proper_nouns: bool,
    pub skip_kana_only: bool,
    pub max_frequency_rank: Option<u32>,
    pub frequency_dictionary: Option<String>,
    pub min_sentence_chars: usize,
    pub max_sentence_chars: usize,
    pub ignored_words_path: Option<PathBuf>,
    pub derived_forms: DerivedFormsConfig,
}

impl Default for FilterConfig {
    fn default() -> Self {
        Self {
            only_i_plus_one: true,
            exclude_proper_nouns: true,
            skip_kana_only: false,
            max_frequency_rank: Some(20_000),
            frequency_dictionary: None,
            min_sentence_chars: 2,
            max_sentence_chars: 120,
            ignored_words_path: None,
            derived_forms: DerivedFormsConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct TokenizerConfig {
    pub sudachi_dict_path: Option<PathBuf>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct GlossaryConfig {
    /// When `true`, joins multiple definitions in a dictionary with ` | ` instead of `<ul><li>...</li></ul>`.
    pub compact_glossaries: bool,
    /// When `true`, omits repeated dictionary tags on consecutive entries from the same dictionary.
    pub compact_tags: bool,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum AudioFormat {
    #[default]
    Opus,
    Mp3,
}

impl AudioFormat {
    pub fn extension(self) -> &'static str {
        match self {
            AudioFormat::Opus => "opus",
            AudioFormat::Mp3 => "mp3",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct MediaConfig {
    pub audio_format: AudioFormat,
    pub audio_bitrate: String,
    pub audio_padding_ms: u64,
    pub screenshot_height: u32,
    pub screenshot_quality: u8,
    pub concurrency: usize,
    pub extract_audio: bool,
    pub extract_picture: bool,
}

impl Default for MediaConfig {
    fn default() -> Self {
        Self {
            audio_format: AudioFormat::Opus,
            audio_bitrate: "64k".into(),
            audio_padding_ms: 300,
            screenshot_height: 480,
            screenshot_quality: 80,
            concurrency: 4,
            extract_audio: true,
            extract_picture: true,
        }
    }
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum AudioSourceKind {
    Jpod101,
    Jisho,
    LinguaLibre,
    Wiktionary,
    Custom,
    CustomJson,
}

impl AudioSourceKind {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Jpod101 => "JapanesePod101",
            Self::Jisho => "Jisho",
            Self::LinguaLibre => "Lingua Libre",
            Self::Wiktionary => "Wiktionary",
            Self::Custom => "Custom URL (Audio)",
            Self::CustomJson => "Custom URL (Yomitan JSON)",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Jpod101 => "jpod101",
            Self::Jisho => "jisho",
            Self::LinguaLibre => "lingua-libre",
            Self::Wiktionary => "wiktionary",
            Self::Custom => "custom",
            Self::CustomJson => "custom-json",
        }
    }

    pub fn requires_url(self) -> bool {
        matches!(self, Self::Custom | Self::CustomJson)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AudioSourceConfig {
    pub name: String,
    pub kind: AudioSourceKind,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

impl AudioSourceConfig {
    pub fn recommended() -> Vec<Self> {
        vec![
            Self {
                name: "JapanesePod101".into(),
                kind: AudioSourceKind::Jpod101,
                url: None,
                enabled: true,
            },
            Self {
                name: "Jisho".into(),
                kind: AudioSourceKind::Jisho,
                url: None,
                enabled: true,
            },
            Self {
                name: "Lingua Libre".into(),
                kind: AudioSourceKind::LinguaLibre,
                url: None,
                enabled: true,
            },
            Self {
                name: "Wiktionary".into(),
                kind: AudioSourceKind::Wiktionary,
                url: None,
                enabled: true,
            },
        ]
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct AudioConfig {
    pub enabled: bool,
    pub concurrency: usize,
    pub timeout_secs: u64,
    pub sources: Vec<AudioSourceConfig>,
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            concurrency: 4,
            timeout_secs: 10,
            sources: AudioSourceConfig::recommended(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum SubtitleSyncMode {
    #[default]
    Off,
    Auto,
    ReferenceSub,
    Audio,
}

impl SubtitleSyncMode {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Auto => "Auto (Embedded Sub -> Audio VAD)",
            Self::ReferenceSub => "Embedded Reference Sub",
            Self::Audio => "Audio Track (VAD)",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SubtitleFilterConfig {
    pub remove_parentheses: bool,
    pub merge_multiline: bool,
    pub remove_square_brackets: bool,
    pub remove_dialogue_brackets: bool,
    pub remove_music_symbols: bool,
    pub skip_music_lines: bool,
    pub remove_curly_braces: bool,
    pub remove_all_uppercase: bool,
    pub merge_continuation_cues: bool,
    pub merge_continuation_max_gap_ms: u64,
    pub remove_continuation_symbols: bool,
    pub custom_regex: Vec<String>,
    pub sync_mode: SubtitleSyncMode,
    pub sync_split_penalty: f64,
    pub sync_no_splits: bool,
}

impl Default for SubtitleFilterConfig {
    fn default() -> Self {
        Self {
            remove_parentheses: true,
            merge_multiline: true,
            remove_square_brackets: true,
            remove_dialogue_brackets: true,
            remove_music_symbols: true,
            skip_music_lines: false,
            remove_curly_braces: true,
            remove_all_uppercase: true,
            merge_continuation_cues: true,
            merge_continuation_max_gap_ms: 2000,
            remove_continuation_symbols: true,
            custom_regex: Vec::new(),
            sync_mode: SubtitleSyncMode::Off,
            sync_split_penalty: 7.0,
            sync_no_splits: false,
        }
    }
}

impl Config {
    /// Returns the configuration directory (`~/.config/jpautomine` on Unix,
    /// `AppData\Roaming\jpautomine` on Windows, or `JPAUTOMINE_CONFIG_DIR` if set).
    pub fn config_dir() -> Result<PathBuf> {
        if let Some(override_dir) = std::env::var_os("JPAUTOMINE_CONFIG_DIR") {
            return Ok(PathBuf::from(override_dir));
        }
        #[cfg(unix)]
        {
            if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
                return Ok(PathBuf::from(xdg).join("jpautomine"));
            }
            let base = BaseDirs::new().context("could not determine user home directory")?;
            return Ok(base.home_dir().join(".config").join("jpautomine"));
        }
        #[cfg(not(unix))]
        {
            let base = BaseDirs::new().context("could not determine user config directory")?;
            Ok(base.config_dir().join("jpautomine"))
        }
    }

    /// Returns the data directory (`~/.local/share/jpautomine` on Unix,
    /// `AppData\Local\jpautomine` on Windows, or `JPAUTOMINE_DATA_DIR` if set).
    pub fn data_dir() -> Result<PathBuf> {
        if let Some(override_dir) = std::env::var_os("JPAUTOMINE_DATA_DIR") {
            return Ok(PathBuf::from(override_dir));
        }
        #[cfg(unix)]
        {
            if let Some(xdg) = std::env::var_os("XDG_DATA_HOME") {
                return Ok(PathBuf::from(xdg).join("jpautomine"));
            }
            let base = BaseDirs::new().context("could not determine user home directory")?;
            return Ok(base.home_dir().join(".local").join("share").join("jpautomine"));
        }
        #[cfg(not(unix))]
        {
            let base = BaseDirs::new().context("could not determine user data directory")?;
            Ok(base.data_local_dir().join("jpautomine"))
        }
    }

    pub fn default_path() -> Result<PathBuf> {
        Ok(Self::config_dir()?.join("config.toml"))
    }

    pub fn dicts_dir() -> Result<PathBuf> {
        Ok(Self::data_dir()?.join("dicts"))
    }

    pub fn ignored_words_path(&self) -> Result<PathBuf> {
        match &self.filters.ignored_words_path {
            Some(p) => Ok(p.clone()),
            None => Ok(Self::config_dir()?.join("ignored.txt")),
        }
    }

    /// Loads `config.toml` from the default location, creating it with defaults if missing.
    pub fn load_default() -> Result<Self> {
        let path = Self::default_path()?;
        Self::load_or_create(&path)
    }

    /// Saves this `Config` to the default `config.toml` location.
    pub fn save_default(&self) -> Result<()> {
        let path = Self::default_path()?;
        self.save_to(&path)
    }

    /// Loads a `Config` from `path`, or writes and returns `Config::default()` if `path` does not exist.
    pub fn load_or_create(path: &Path) -> Result<Self> {
        if !path.exists() {
            let cfg = Self::default();
            cfg.save_to(path)?;
            return Ok(cfg);
        }
        Self::load_from(path)
    }

    pub fn load_from(path: &Path) -> Result<Self> {
        let raw = fs::read_to_string(path)
            .with_context(|| format!("failed to read config at {}", path.display()))?;
        let cfg: Self = toml::from_str(&raw)
            .with_context(|| format!("failed to parse TOML config at {}", path.display()))?;
        Ok(cfg)
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).with_context(|| {
                format!("failed to create config directory {}", parent.display())
            })?;
        }
        let serialized =
            toml::to_string_pretty(self).context("failed to serialize config to TOML")?;
        fs::write(path, serialized)
            .with_context(|| format!("failed to write config to {}", path.display()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_or_create_generates_default_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("config.toml");
        assert!(!path.exists());

        let cfg = Config::load_or_create(&path).unwrap();
        assert!(path.exists());
        assert_eq!(cfg, Config::default());

        let reloaded = Config::load_from(&path).unwrap();
        assert_eq!(reloaded, cfg);
    }

    #[test]
    fn partial_toml_uses_defaults_for_missing_fields() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(
            &path,
            r#"
[anki]
target_deck = "Anime::Subs"

[filters]
only_i_plus_one = false
"#,
        )
        .unwrap();

        let cfg = Config::load_from(&path).unwrap();
        assert_eq!(cfg.anki.target_deck, "Anime::Subs");
        assert_eq!(cfg.anki.url, "http://127.0.0.1:8765");
        assert!(!cfg.filters.only_i_plus_one);
        assert_eq!(cfg.filters.max_frequency_rank, Some(20_000));
        assert!(!cfg.filters.derived_forms.enabled);
        assert!(cfg.filters.derived_forms.verb_stem_nouns);
        assert_eq!(cfg.media.audio_format, AudioFormat::Opus);
    }

    #[test]
    fn derived_forms_toml_overrides_work() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(
            &path,
            r#"
[filters.derived_forms]
enabled = true
verb_stem_nouns = false
intensifying_ma = true
"#,
        )
        .unwrap();

        let cfg = Config::load_from(&path).unwrap();
        assert!(cfg.filters.derived_forms.enabled);
        assert!(!cfg.filters.derived_forms.verb_stem_nouns);
        assert!(cfg.filters.derived_forms.honorific_prefixes);
        assert!(cfg.filters.derived_forms.intensifying_ma);
    }
}
