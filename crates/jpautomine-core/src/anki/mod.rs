use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;

use anyhow::{Context, Result};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use regex::Regex;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::card::is_valid_field_mapping_value;

static HTML_TAG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").unwrap());
static FURIGANA_BRACKET_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[[^\]]*\]").unwrap());

#[derive(Debug, Clone)]
pub struct AnkiClient {
    http: reqwest::Client,
    url: String,
}

#[derive(Debug, Serialize)]
struct AnkiRequest<'a> {
    action: &'a str,
    version: u32,
    params: Value,
}

#[derive(Debug, Deserialize)]
struct AnkiResponse<T> {
    result: Option<T>,
    error: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AnkiNoteInfo {
    #[serde(rename = "noteId")]
    pub note_id: i64,
    #[serde(rename = "modelName")]
    pub model_name: String,
    pub fields: BTreeMap<String, AnkiFieldValue>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AnkiFieldValue {
    pub value: String,
    pub order: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct AnkiNoteOptions {
    #[serde(rename = "allowDuplicate")]
    pub allow_duplicate: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct AnkiNotePayload {
    #[serde(rename = "deckName")]
    pub deck_name: String,
    #[serde(rename = "modelName")]
    pub model_name: String,
    pub fields: BTreeMap<String, String>,
    pub options: AnkiNoteOptions,
    pub tags: Vec<String>,
}

impl AnkiClient {
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            http: reqwest::Client::new(),
            url: url.into(),
        }
    }

    pub async fn invoke<T: DeserializeOwned>(&self, action: &str, params: Value) -> Result<T> {
        let req = AnkiRequest {
            action,
            version: 6,
            params,
        };
        let resp = self
            .http
            .post(&self.url)
            .json(&req)
            .send()
            .await
            .with_context(|| {
                format!(
                    "failed to connect to AnkiConnect at {} (is Anki running with AnkiConnect?)",
                    self.url
                )
            })?;

        let status = resp.status();
        let body: AnkiResponse<T> = resp
            .json()
            .await
            .with_context(|| format!("invalid JSON response from AnkiConnect ({status})"))?;

        if let Some(err) = body.error {
            anyhow::bail!("AnkiConnect error for `{action}`: {err}");
        }

        body.result
            .with_context(|| format!("AnkiConnect `{action}` returned null result"))
    }

    pub async fn version(&self) -> Result<u32> {
        self.invoke("version", json!({})).await
    }

    pub async fn deck_names(&self) -> Result<Vec<String>> {
        self.invoke("deckNames", json!({})).await
    }

    pub async fn model_names(&self) -> Result<Vec<String>> {
        self.invoke("modelNames", json!({})).await
    }

    pub async fn model_field_names(&self, model_name: &str) -> Result<Vec<String>> {
        self.invoke("modelFieldNames", json!({ "modelName": model_name }))
            .await
    }

    pub async fn find_notes(&self, query: &str) -> Result<Vec<i64>> {
        self.invoke("findNotes", json!({ "query": query })).await
    }

    pub async fn notes_info(&self, note_ids: &[i64]) -> Result<Vec<AnkiNoteInfo>> {
        if note_ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut all = Vec::with_capacity(note_ids.len());
        for chunk in note_ids.chunks(500) {
            let mut batch: Vec<AnkiNoteInfo> =
                self.invoke("notesInfo", json!({ "notes": chunk })).await?;
            all.append(&mut batch);
        }
        Ok(all)
    }

    /// Collects all known words from `decks` by inspecting `candidate_fields`
    /// (falling back to the first field by `order` if none match).
    pub async fn collect_known_words(
        &self,
        decks: &[String],
        candidate_fields: &[String],
    ) -> Result<HashSet<String>> {
        self.collect_known_words_with_options(decks, candidate_fields, false)
            .await
    }

    pub async fn collect_known_words_with_options(
        &self,
        decks: &[String],
        candidate_fields: &[String],
        ignore_new_cards: bool,
    ) -> Result<HashSet<String>> {
        let mut known = HashSet::new();
        for deck in decks {
            let escaped = deck.replace('"', "\\\"");
            let query = if ignore_new_cards {
                format!("deck:\"{escaped}\" -is:new")
            } else {
                format!("deck:\"{escaped}\"")
            };
            let ids = self.find_notes(&query).await?;
            let notes = self.notes_info(&ids).await?;
            for note in notes {
                if let Some(word) = extract_primary_word(&note, candidate_fields) {
                    known.insert(word);
                }
            }
        }
        Ok(known)
    }

    pub async fn validate_deck_exists(&self, deck_name: &str) -> Result<()> {
        let decks = self.deck_names().await?;
        if !decks.iter().any(|d| d == deck_name) {
            anyhow::bail!(
                "target deck '{deck_name}' was not found in Anki. Available decks: {decks:?}. Update `target_deck` in config.toml or pass `--deck \"<name>\"`."
            );
        }
        Ok(())
    }

    pub async fn validate_field_mapping(
        &self,
        note_type: &str,
        mapping: &BTreeMap<String, String>,
    ) -> Result<()> {
        let model_fields = self.model_field_names(note_type).await?;
        let mut invalid_anki = Vec::new();
        let mut invalid_keys = Vec::new();

        for (anki_field, card_key) in mapping {
            let trimmed = card_key.trim();
            if trimmed.is_empty() {
                continue;
            }
            if !model_fields.iter().any(|f| f == anki_field) {
                invalid_anki.push(anki_field.clone());
            }
            if !is_valid_field_mapping_value(trimmed) {
                invalid_keys.push(format!("{anki_field} -> {trimmed}"));
            }
        }

        if !invalid_anki.is_empty() || !invalid_keys.is_empty() {
            anyhow::bail!(
                "invalid [field_mapping] for Note Type `{note_type}`: unknown Anki fields={invalid_anki:?}, unknown CardData keys={invalid_keys:?}. Available Anki fields: {model_fields:?}"
            );
        }
        Ok(())
    }

    pub async fn store_media_file(&self, filename: &str, bytes: &[u8]) -> Result<String> {
        let filename = filename.to_lowercase();
        let data = BASE64.encode(bytes);
        self.invoke(
            "storeMediaFile",
            json!({
                "filename": filename,
                "data": data,
            }),
        )
        .await
    }

    pub async fn add_notes(&self, notes: &[AnkiNotePayload]) -> Result<Vec<Option<i64>>> {
        if notes.is_empty() {
            return Ok(Vec::new());
        }
        self.invoke("addNotes", json!({ "notes": notes })).await
    }
}

fn extract_primary_word(note: &AnkiNoteInfo, candidate_fields: &[String]) -> Option<String> {
    for field_name in candidate_fields {
        if let Some(fv) = note.fields.get(field_name) {
            let cleaned = clean_anki_field_word(&fv.value);
            if !cleaned.is_empty() {
                return Some(cleaned);
            }
        }
    }

    note.fields
        .values()
        .min_by_key(|fv| fv.order)
        .map(|fv| clean_anki_field_word(&fv.value))
        .filter(|s| !s.is_empty())
}

pub(crate) fn clean_anki_field_word(raw: &str) -> String {
    let no_html = HTML_TAG_RE.replace_all(raw, "");
    let no_furi = FURIGANA_BRACKET_RE.replace_all(&no_html, "");
    no_furi.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn spawn_mock_anki<F>(handler: F) -> String
    where
        F: Fn(&str, &Value) -> Value + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = vec![0u8; 65536];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                if n == 0 {
                    continue;
                }
                let req_str = String::from_utf8_lossy(&buf[..n]);
                let body_str = req_str.split("\r\n\r\n").nth(1).unwrap_or("{}");
                let req_json: Value = serde_json::from_str(body_str).unwrap_or(json!({}));
                let action = req_json["action"].as_str().unwrap_or("");
                let params = &req_json["params"];
                let resp_json = handler(action, params);
                let resp_body = resp_json.to_string();
                let http_resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    resp_body.len(),
                    resp_body
                );
                let _ = socket.write_all(http_resp.as_bytes()).await;
            }
        });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn reads_decks_models_fields_and_known_words() {
        let url = spawn_mock_anki(|action, params| match action {
            "deckNames" => json!({"result": ["Japanese", "Japanese::Mining"], "error": null}),
            "modelNames" => json!({"result": ["Lapis", "Basic"], "error": null}),
            "modelFieldNames" => {
                assert_eq!(params["modelName"], "Lapis");
                json!({"result": ["Expression", "Reading", "Sentence"], "error": null})
            }
            "findNotes" => json!({"result": [101, 102], "error": null}),
            "notesInfo" => json!({
                "result": [
                    {
                        "noteId": 101,
                        "modelName": "Lapis",
                        "fields": {
                            "Expression": {"value": "<b>食べる</b>[たべる]", "order": 0}
                        }
                    },
                    {
                        "noteId": 102,
                        "modelName": "Lapis",
                        "fields": {
                            "CustomFirst": {"value": " 猫 ", "order": 0}
                        }
                    }
                ],
                "error": null
            }),
            _ => json!({"result": null, "error": "unknown action"}),
        })
        .await;

        let client = AnkiClient::new(url);
        assert_eq!(
            client.deck_names().await.unwrap(),
            vec!["Japanese", "Japanese::Mining"]
        );
        assert_eq!(client.model_names().await.unwrap(), vec!["Lapis", "Basic"]);
        assert_eq!(
            client.model_field_names("Lapis").await.unwrap(),
            vec!["Expression", "Reading", "Sentence"]
        );

        let known = client
            .collect_known_words(&["Japanese".into()], &["Expression".into()])
            .await
            .unwrap();
        assert!(known.contains("食べる"));
        assert!(known.contains("猫"));
        assert_eq!(known.len(), 2);
    }

    #[tokio::test]
    async fn surfaces_ankiconnect_error() {
        let url = spawn_mock_anki(|_, _| json!({"result": null, "error": "model was not found"}))
            .await;
        let client = AnkiClient::new(url);
        let err = client.model_field_names("Missing").await.unwrap_err();
        assert!(err.to_string().contains("model was not found"));
    }

    #[tokio::test]
    async fn ignore_new_cards_appends_is_new_filter() {
        let url = spawn_mock_anki(|action, params| match action {
            "findNotes" => {
                let q = params["query"].as_str().unwrap_or("");
                assert!(q.contains("-is:new"), "expected -is:new in query `{q}`");
                json!({"result": [], "error": null})
            }
            _ => json!({"result": [], "error": null}),
        })
        .await;
        let client = AnkiClient::new(url);
        let known = client
            .collect_known_words_with_options(&["日本語".into()], &["Word".into()], true)
            .await
            .unwrap();
        assert!(known.is_empty());
    }

    #[tokio::test]
    async fn store_media_file_lowercases_filename() {
        let url = spawn_mock_anki(|action, params| match action {
            "storeMediaFile" => {
                assert_eq!(params["filename"], "myshow_ep01_0000.opus");
                json!({"result": "myshow_ep01_0000.opus", "error": null})
            }
            _ => json!({"result": null, "error": "unexpected action"}),
        })
        .await;
        let client = AnkiClient::new(url);
        let stored = client
            .store_media_file("MyShow_EP01_0000.OPUS", b"data")
            .await
            .unwrap();
        assert_eq!(stored, "myshow_ep01_0000.opus");
    }
}
