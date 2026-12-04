mod batch;
mod ui;

use std::path::PathBuf;

use anyhow::Result;
use clap::{Parser, Subcommand};
use jpautomine_core::anki::AnkiClient;
use jpautomine_core::card::VALID_CARD_DATA_KEYS;
use jpautomine_core::config::Config;
use jpautomine_core::dictionary::DictionaryManager;
use jpautomine_core::pipeline::{MineRequest, run_mining_pipeline};

#[derive(Debug, Parser)]
#[command(
    name = "jpautomine",
    version,
    about = "Automated Japanese sentence mining from video & subtitles to Anki"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Manage Yomitan dictionaries
    Dict {
        #[command(subcommand)]
        action: DictAction,
    },
    /// Inspect an Anki Note Type and print a ready-to-paste [field_mapping] block
    AnkiFields {
        /// Exact Anki Note Type (model) name
        note_type: String,
    },
    /// Mine vocabulary from a video, subtitle file, or directory
    Mine {
        /// Path to video file, subtitle file, or directory
        path: PathBuf,
        /// Optional external subtitle file
        #[arg(long)]
        sub: Option<PathBuf>,
        /// Override target Anki deck
        #[arg(long)]
        deck: Option<String>,
        /// Preview candidates without running FFmpeg or uploading to Anki
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Debug, Subcommand)]
enum DictAction {
    /// Import one or more Yomitan .zip dictionaries
    Import {
        /// Paths to Yomitan .zip files
        #[arg(required = true)]
        paths: Vec<PathBuf>,
        /// Reduce RAM usage during import
        #[arg(long)]
        low_ram: bool,
    },
    /// List installed dictionaries
    List,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .init();

    let cli = Cli::parse();
    let config = Config::load_default()?;

    match cli.command {
        Commands::Dict { action } => match action {
            DictAction::Import { paths, low_ram } => {
                let mut mgr = DictionaryManager::open_default()?;
                for path in paths {
                    let info = mgr.import_zip(&path, low_ram)?;
                    println!(
                        "Imported '{}' (terms={}, freq={}, pitch={}, kanji={})",
                        info.title, info.terms, info.freq, info.pitch, info.kanji
                    );
                }
            }
            DictAction::List => {
                let mgr = DictionaryManager::open_default()?;
                let dicts = mgr.list();
                if dicts.is_empty() {
                    println!(
                        "No dictionaries installed in {}. Use `jpautomine dict import <zip>`.",
                        mgr.dicts_dir().display()
                    );
                } else {
                    for d in dicts {
                        let status = if d.enabled { "enabled" } else { "disabled" };
                        println!(
                            "- {} [{}] (terms={}, freq={}, pitch={}, kanji={})",
                            d.title, status, d.terms, d.freq, d.pitch, d.kanji
                        );
                    }
                }
            }
        },
        Commands::AnkiFields { note_type } => {
            let anki = AnkiClient::new(&config.anki.url);
            let fields = anki.model_field_names(&note_type).await?;
            println!("{}", format_anki_fields_snippet(&note_type, &fields));
        }
        Commands::Mine {
            path,
            sub,
            deck,
            dry_run,
        } => {
            let jobs = batch::discover_mining_jobs(&path, sub.as_deref())?;
            let total_jobs = jobs.len();
            let mut failures = 0usize;

            for (idx, (video_path, subtitle_path)) in jobs.into_iter().enumerate() {
                if total_jobs > 1 {
                    let label = video_path
                        .as_ref()
                        .or(subtitle_path.as_ref())
                        .and_then(|p| p.file_name())
                        .and_then(|n| n.to_str())
                        .unwrap_or("episode");
                    println!("\n[{}/{}] Mining {label}...", idx + 1, total_jobs);
                }

                let (tx, rx) = tokio::sync::mpsc::channel(64);
                let listener = ui::spawn_progress_listener(rx);

                let req = MineRequest {
                    video_path,
                    subtitle_path,
                    deck_override: deck.clone(),
                    dry_run,
                };
                let res = run_mining_pipeline(&config, &req, Some(tx)).await;
                let _ = listener.await;

                match res {
                    Ok(summary) => {
                        if dry_run {
                            println!("\n{}", ui::render_dry_run_table(&summary.candidates));
                        }
                        println!(
                            "Processed '{}': {} subtitle lines, {} candidates, {} created, {} skipped",
                            summary.source_name,
                            summary.subtitle_lines,
                            summary.candidates.len(),
                            summary.notes_created,
                            summary.notes_skipped
                        );
                    }
                    Err(err) => {
                        eprintln!("Error mining episode {}: {err:#}", idx + 1);
                        failures += 1;
                    }
                }
            }

            if failures > 0 {
                anyhow::bail!("{failures} episode(s) failed during batch mining");
            }
        }
    }

    Ok(())
}

pub fn suggest_card_key(anki_field: &str) -> &'static str {
    let lower = anki_field.to_ascii_lowercase();
    if lower.contains("audio") {
        "sentence_audio"
    } else if lower.contains("picture") || lower.contains("image") || lower.contains("screenshot") {
        "picture"
    } else if lower.contains("reading") || lower.contains("furigana") {
        "reading"
    } else if lower.contains("sentence") || lower.contains("context") {
        "sentence_highlighted"
    } else if lower.contains("main") || lower.contains("primary") {
        "glossary_first"
    } else if lower.contains("glossary") || lower.contains("def") || lower.contains("meaning") {
        "glossary_all"
    } else if lower.contains("pitch") {
        "pitch_accent"
    } else if lower.contains("freq") {
        "frequency_rank"
    } else if lower.contains("misc") || lower.contains("source") {
        "source_filename"
    } else if lower.contains("expr")
        || lower.contains("word")
        || lower.contains("vocab")
        || lower == "front"
    {
        "expression"
    } else {
        ""
    }
}

pub fn format_anki_fields_snippet(note_type: &str, fields: &[String]) -> String {
    let mut out = String::new();
    out.push_str(&format!("# Note Type: {note_type}\n"));
    out.push_str(&format!(
        "# Valid CardData keys: {}\n",
        VALID_CARD_DATA_KEYS.join(", ")
    ));
    out.push_str("[field_mapping]\n");
    for field in fields {
        let suggested = suggest_card_key(field);
        out.push_str(&format!("{field} = \"{suggested}\"\n"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_cli_subcommands() {
        assert!(Cli::try_parse_from(["jpautomine", "dict", "list"]).is_ok());
        assert!(
            Cli::try_parse_from(["jpautomine", "dict", "import", "a.zip", "b.zip", "--low-ram"])
                .is_ok()
        );
        assert!(Cli::try_parse_from(["jpautomine", "anki-fields", "Lapis"]).is_ok());
        assert!(
            Cli::try_parse_from([
                "jpautomine",
                "mine",
                "ep01.mkv",
                "--sub",
                "ep01.ass",
                "--deck",
                "Anime",
                "--dry-run"
            ])
            .is_ok()
        );
    }

    #[test]
    fn formats_anki_fields_toml_snippet() {
        let snippet = format_anki_fields_snippet(
            "Lapis",
            &[
                "Expression".into(),
                "Sentence".into(),
                "SentenceAudio".into(),
                "CustomField".into(),
            ],
        );
        assert!(snippet.contains("[field_mapping]"));
        assert!(snippet.contains("Expression = \"expression\""));
        assert!(snippet.contains("Sentence = \"sentence_highlighted\""));
        assert!(snippet.contains("SentenceAudio = \"sentence_audio\""));
        assert!(snippet.contains("CustomField = \"\""));
    }
}
