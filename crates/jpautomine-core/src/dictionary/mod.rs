pub mod download;
pub mod frequency;
pub mod structured_content;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{Context, Result};
use hoshidicts::{Deinflector, LookupFrequencyOrder, LookupOptions, OwnedLookup, Query, Term};
use serde::{Deserialize, Serialize};

use crate::config::Config;
use crate::tokenizer::katakana_to_hiragana;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InstalledDictionary {
    pub title: String,
    pub dir_name: String,
    pub terms: u64,
    pub meta: u64,
    pub freq: u64,
    pub pitch: u64,
    pub kanji: u64,
    pub media: u64,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlossaryItem {
    pub dict_name: String,
    pub raw_glossary: String,
    pub definition_tags: String,
    pub term_tags: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrequencyInfo {
    pub dict_name: String,
    pub value: i32,
    pub display_value: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PitchInfo {
    pub dict_name: String,
    pub position: i32,
    pub pattern: String,
    pub nasal: Vec<i32>,
    pub devoice: Vec<i32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DictionaryEntry {
    pub expression: String,
    pub reading: String,
    pub score: i32,
    pub glossaries: Vec<GlossaryItem>,
    pub frequencies: Vec<FrequencyInfo>,
    pub pitches: Vec<PitchInfo>,
}

pub trait DictionaryLookup: Send + Sync {
    fn lookup(&self, lemma: &str, reading: Option<&str>) -> Result<Option<DictionaryEntry>>;
    fn has_frequency_dicts(&self) -> bool;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DictionaryCategory {
    Term,
    Frequency,
    Pitch,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct DictionaryManifest {
    dictionaries: Vec<InstalledDictionary>,
    #[serde(default)]
    term_order: Vec<String>,
    #[serde(default)]
    freq_order: Vec<String>,
    #[serde(default)]
    pitch_order: Vec<String>,
}

pub struct DictionaryManager {
    dicts_dir: PathBuf,
    manifest: DictionaryManifest,
}

impl DictionaryManager {
    pub fn open_default() -> Result<Self> {
        Self::open(Config::dicts_dir()?)
    }

    pub fn open(dicts_dir: PathBuf) -> Result<Self> {
        fs::create_dir_all(&dicts_dir).with_context(|| {
            format!(
                "failed to create dictionaries directory {}",
                dicts_dir.display()
            )
        })?;
        let manifest_path = dicts_dir.join("manifest.json");
        let manifest = if manifest_path.is_file() {
            let raw = fs::read_to_string(&manifest_path)?;
            serde_json::from_str(&raw).unwrap_or_default()
        } else {
            DictionaryManifest::default()
        };
        let mut mgr = Self {
            dicts_dir,
            manifest,
        };
        mgr.reconcile_orders();
        Ok(mgr)
    }

    fn reconcile_orders(&mut self) {
        let dicts = &self.manifest.dictionaries;
        let reconcile = |order: &mut Vec<String>, pred: fn(&InstalledDictionary) -> bool| {
            order.retain(|name| dicts.iter().any(|d| d.dir_name == *name && pred(d)));
            for d in dicts.iter().filter(|d| pred(d)) {
                if !order.iter().any(|n| n == &d.dir_name) {
                    order.push(d.dir_name.clone());
                }
            }
        };
        reconcile(&mut self.manifest.term_order, |d| d.terms > 0);
        reconcile(&mut self.manifest.freq_order, |d| d.freq > 0);
        reconcile(&mut self.manifest.pitch_order, |d| d.pitch > 0);
    }

    pub fn list_by_category(&self, cat: DictionaryCategory) -> Vec<&InstalledDictionary> {
        let order = match cat {
            DictionaryCategory::Term => &self.manifest.term_order,
            DictionaryCategory::Frequency => &self.manifest.freq_order,
            DictionaryCategory::Pitch => &self.manifest.pitch_order,
        };
        order
            .iter()
            .filter_map(|name| {
                self.manifest
                    .dictionaries
                    .iter()
                    .find(|d| d.dir_name == *name)
            })
            .collect()
    }

    pub fn move_in_category(
        &mut self,
        cat: DictionaryCategory,
        dir_name: &str,
        delta: isize,
    ) -> Result<()> {
        self.reconcile_orders();
        let order = match cat {
            DictionaryCategory::Term => &mut self.manifest.term_order,
            DictionaryCategory::Frequency => &mut self.manifest.freq_order,
            DictionaryCategory::Pitch => &mut self.manifest.pitch_order,
        };
        if let Some(pos) = order.iter().position(|n| n == dir_name) {
            let new_pos = (pos as isize + delta).clamp(0, order.len().saturating_sub(1) as isize) as usize;
            if new_pos != pos {
                let item = order.remove(pos);
                order.insert(new_pos, item);
                self.save_manifest()?;
            }
        }
        Ok(())
    }

    pub fn set_category_order(
        &mut self,
        cat: DictionaryCategory,
        ordered: Vec<String>,
    ) -> Result<()> {
        match cat {
            DictionaryCategory::Term => self.manifest.term_order = ordered,
            DictionaryCategory::Frequency => self.manifest.freq_order = ordered,
            DictionaryCategory::Pitch => self.manifest.pitch_order = ordered,
        }
        self.reconcile_orders();
        self.save_manifest()
    }

    pub fn set_enabled(&mut self, dir_name: &str, enabled: bool) -> Result<()> {
        if let Some(d) = self
            .manifest
            .dictionaries
            .iter_mut()
            .find(|d| d.dir_name == dir_name)
        {
            d.enabled = enabled;
            self.save_manifest()?;
        }
        Ok(())
    }

    pub fn remove(&mut self, dir_name: &str) -> Result<()> {
        self.manifest
            .dictionaries
            .retain(|d| d.dir_name != dir_name);
        self.reconcile_orders();
        let path = self.dicts_dir.join(dir_name);
        if path.is_dir() {
            let _ = fs::remove_dir_all(&path);
        }
        self.save_manifest()
    }

    pub fn dicts_dir(&self) -> &Path {
        &self.dicts_dir
    }

    pub fn list(&self) -> &[InstalledDictionary] {
        &self.manifest.dictionaries
    }

    pub fn import_zip(&mut self, zip_path: &Path, low_ram: bool) -> Result<InstalledDictionary> {
        if !zip_path.is_file() {
            anyhow::bail!("dictionary zip not found: {}", zip_path.display());
        }
        let imported = hoshidicts::import(zip_path, &self.dicts_dir, low_ram)
            .map_err(|e| anyhow::anyhow!("hoshidicts import failed for {}: {e}", zip_path.display()))?;

        let entry = InstalledDictionary {
            title: imported.title.clone(),
            dir_name: imported.title,
            terms: imported.terms,
            meta: imported.meta,
            freq: imported.freq,
            pitch: imported.pitch,
            kanji: imported.kanji,
            media: imported.media,
            enabled: true,
        };

        if let Some(existing) = self
            .manifest
            .dictionaries
            .iter_mut()
            .find(|d| d.dir_name == entry.dir_name)
        {
            *existing = entry.clone();
        } else {
            self.manifest.dictionaries.push(entry.clone());
        }

        self.reconcile_orders();
        self.save_manifest()?;
        Ok(entry)
    }

    fn save_manifest(&self) -> Result<()> {
        let path = self.dicts_dir.join("manifest.json");
        let json = serde_json::to_string_pretty(&self.manifest)?;
        fs::write(&path, json)
            .with_context(|| format!("failed to write {}", path.display()))?;
        Ok(())
    }

    pub fn load_engine(&self) -> Result<DictionaryEngine> {
        let mut query = Query::new();
        let mut has_freq = false;

        for dict in self
            .list_by_category(DictionaryCategory::Term)
            .into_iter()
            .filter(|d| d.enabled)
        {
            let path = self.dicts_dir.join(&dict.dir_name);
            if path.is_dir() {
                query
                    .add_term_dict(&path)
                    .map_err(|e| anyhow::anyhow!("failed to load term dict {}: {e}", dict.title))?;
            }
        }

        for dict in self
            .list_by_category(DictionaryCategory::Frequency)
            .into_iter()
            .filter(|d| d.enabled)
        {
            let path = self.dicts_dir.join(&dict.dir_name);
            if path.is_dir() {
                query
                    .add_freq_dict(&path)
                    .map_err(|e| anyhow::anyhow!("failed to load freq dict {}: {e}", dict.title))?;
                has_freq = true;
            }
        }

        for dict in self
            .list_by_category(DictionaryCategory::Pitch)
            .into_iter()
            .filter(|d| d.enabled)
        {
            let path = self.dicts_dir.join(&dict.dir_name);
            if path.is_dir() {
                query
                    .add_pitch_dict(&path)
                    .map_err(|e| anyhow::anyhow!("failed to load pitch dict {}: {e}", dict.title))?;
            }
        }

        let lookup = OwnedLookup::new(query, Deinflector::new());
        Ok(DictionaryEngine {
            lookup: Mutex::new(lookup),
            has_freq_dicts: has_freq,
        })
    }
}

pub struct DictionaryEngine {
    lookup: Mutex<OwnedLookup>,
    has_freq_dicts: bool,
}

impl DictionaryLookup for DictionaryEngine {
    fn lookup(&self, lemma: &str, reading: Option<&str>) -> Result<Option<DictionaryEntry>> {
        let guard = self
            .lookup
            .lock()
            .map_err(|_| anyhow::anyhow!("dictionary engine mutex poisoned"))?;

        let direct = guard
            .query()
            .run(lemma)
            .map_err(|e| anyhow::anyhow!("dictionary query failed for `{lemma}`: {e}"))?;

        if !direct.terms().is_empty() {
            return Ok(select_best_term(direct.terms(), lemma, reading).map(term_to_entry));
        }

        let options = LookupOptions {
            frequency_dictionary: None,
            frequency_order: LookupFrequencyOrder::Auto,
            primary_reading: reading,
        };
        let fallback = guard
            .run_with_options(lemma, 16, 16, &options)
            .map_err(|e| anyhow::anyhow!("dictionary lookup failed for `{lemma}`: {e}"))?;

        let best = fallback
            .results()
            .iter()
            .map(|r| r.term())
            .max_by_key(|t| term_match_rank(t, lemma, reading));
        Ok(best.map(term_to_entry))
    }

    fn has_frequency_dicts(&self) -> bool {
        self.has_freq_dicts
    }
}

fn term_match_rank(term: &Term, lemma: &str, reading: Option<&str>) -> (u8, u8, i32) {
    let expr_exact = u8::from(term.expression() == lemma);
    let reading_exact = match reading {
        Some(r) => {
            let r_hira = katakana_to_hiragana(r);
            let t_hira = katakana_to_hiragana(term.reading());
            u8::from(!r_hira.is_empty() && t_hira == r_hira)
        }
        None => 0,
    };
    (reading_exact, expr_exact, term.score())
}

fn select_best_term<'a>(terms: &'a [Term], lemma: &str, reading: Option<&str>) -> Option<&'a Term> {
    terms
        .iter()
        .max_by_key(|t| term_match_rank(t, lemma, reading))
}

fn term_to_entry(term: &Term) -> DictionaryEntry {
    let glossaries = term
        .glossaries()
        .iter()
        .map(|g| GlossaryItem {
            dict_name: g.dict_name().to_string(),
            raw_glossary: g.glossary().to_string(),
            definition_tags: g.definition_tags().to_string(),
            term_tags: g.term_tags().to_string(),
        })
        .collect();

    let frequencies = term
        .frequencies()
        .iter()
        .flat_map(|fe| {
            let dict_name = fe.dict_name().to_string();
            fe.frequencies().iter().map(move |f| FrequencyInfo {
                dict_name: dict_name.clone(),
                value: f.value(),
                display_value: f.display_value().to_string(),
            })
        })
        .collect();

    let pitches = term
        .pitches()
        .iter()
        .flat_map(|pe| {
            let dict_name = pe.dict_name().to_string();
            pe.pitches().iter().map(move |p| PitchInfo {
                dict_name: dict_name.clone(),
                position: p.position(),
                pattern: p.pattern().to_string(),
                nasal: p.nasal().to_vec(),
                devoice: p.devoice().to_vec(),
            })
        })
        .collect();

    DictionaryEntry {
        expression: term.expression().to_string(),
        reading: term.reading().to_string(),
        score: term.score(),
        glossaries,
        frequencies,
        pitches,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    #[test]
    fn imports_yomitan_zip_lists_and_queries_term_freq_and_pitch() {
        let dir = tempfile::tempdir().unwrap();
        let zip_path = dir.path().join("test_dict.zip");
        let dicts_dir = dir.path().join("dicts");

        {
            let file = fs::File::create(&zip_path).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            let opts = SimpleFileOptions::default();

            zip.start_file("index.json", opts).unwrap();
            zip.write_all(br#"{"title":"TestDict","format":3,"revision":"1"}"#)
                .unwrap();

            zip.start_file("term_bank_1.json", opts).unwrap();
            zip.write_all(
                r#"[["食べる","たべる","v1","v1",100,["to eat"],1,""]]"#.as_bytes(),
            )
            .unwrap();

            zip.start_file("term_meta_bank_1.json", opts).unwrap();
            zip.write_all(
                r#"[
                    ["食べる","freq",{"reading":"たべる","frequency":350}],
                    ["食べる","pitch",{"reading":"たべる","pitches":[{"position":2}]}]
                ]"#
                .as_bytes(),
            )
            .unwrap();

            zip.finish().unwrap();
        }

        let mut mgr = DictionaryManager::open(dicts_dir).unwrap();
        let imported = mgr.import_zip(&zip_path, false).unwrap();
        assert_eq!(imported.title, "TestDict");
        assert!(imported.terms > 0);
        assert_eq!(mgr.list().len(), 1);

        let engine = mgr.load_engine().unwrap();
        assert!(engine.has_frequency_dicts());
        let entry = engine.lookup("食べる", Some("たべる")).unwrap().unwrap();
        assert_eq!(entry.expression, "食べる");
        assert_eq!(entry.reading, "たべる");
        assert!(!entry.glossaries.is_empty());
        assert_eq!(entry.frequencies.first().map(|f| f.value), Some(350));
        assert_eq!(entry.pitches.first().map(|p| p.position), Some(2));
    }

    #[test]
    fn reorders_enables_and_removes_by_category() {
        let dir = tempfile::tempdir().unwrap();
        let mut mgr = DictionaryManager::open(dir.path().to_path_buf()).unwrap();
        mgr.manifest.dictionaries = vec![
            InstalledDictionary {
                title: "DictA".into(),
                dir_name: "DictA".into(),
                terms: 10,
                meta: 0,
                freq: 0,
                pitch: 0,
                kanji: 0,
                media: 0,
                enabled: true,
            },
            InstalledDictionary {
                title: "DictB".into(),
                dir_name: "DictB".into(),
                terms: 20,
                meta: 5,
                freq: 5,
                pitch: 0,
                kanji: 0,
                media: 0,
                enabled: true,
            },
        ];
        mgr.reconcile_orders();
        assert_eq!(mgr.list_by_category(DictionaryCategory::Term).len(), 2);
        assert_eq!(mgr.list_by_category(DictionaryCategory::Frequency).len(), 1);

        mgr.move_in_category(DictionaryCategory::Term, "DictB", -1)
            .unwrap();
        let terms: Vec<&str> = mgr
            .list_by_category(DictionaryCategory::Term)
            .iter()
            .map(|d| d.dir_name.as_str())
            .collect();
        assert_eq!(terms, vec!["DictB", "DictA"]);

        mgr.set_enabled("DictA", false).unwrap();
        assert!(!mgr.list().iter().find(|d| d.dir_name == "DictA").unwrap().enabled);

        mgr.remove("DictA").unwrap();
        assert_eq!(mgr.list().len(), 1);
    }
}
