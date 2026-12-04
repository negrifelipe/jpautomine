use tokio::sync::mpsc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MiningEvent {
    SubtitlesParsed {
        source: String,
        line_count: usize,
    },
    SubtitlesSynced {
        reference: String,
        median_offset_ms: i64,
        split_count: usize,
    },
    KnownWordsLoaded {
        count: usize,
    },
    CandidatesFiltered {
        total_lines: usize,
        candidate_count: usize,
        after_frequency_count: usize,
    },
    MediaProgress {
        current: usize,
        total: usize,
        word: String,
    },
    ExpressionAudioProgress {
        current: usize,
        total: usize,
        word: String,
        found_source: Option<String>,
    },
    NotesUploaded {
        count: usize,
        skipped_duplicates: usize,
    },
    Warning {
        message: String,
    },
}

#[derive(Debug, Clone, Default)]
pub struct EventEmitter {
    tx: Option<mpsc::Sender<MiningEvent>>,
}

impl EventEmitter {
    pub fn new(tx: Option<mpsc::Sender<MiningEvent>>) -> Self {
        Self { tx }
    }

    pub async fn emit(&self, event: MiningEvent) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(event).await;
        }
    }

    pub async fn warn(&self, message: impl Into<String>) {
        self.emit(MiningEvent::Warning {
            message: message.into(),
        })
        .await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn emits_events_and_handles_missing_or_closed_channel() {
        let none_emitter = EventEmitter::new(None);
        none_emitter
            .emit(MiningEvent::Warning {
                message: "ignored".into(),
            })
            .await;

        let (tx, mut rx) = mpsc::channel(4);
        let emitter = EventEmitter::new(Some(tx));
        emitter.warn("heads up").await;
        assert_eq!(
            rx.recv().await,
            Some(MiningEvent::Warning {
                message: "heads up".into()
            })
        );

        drop(rx);
        emitter.warn("after close").await;
    }
}
