# jpautomine

Automated Japanese sentence mining from video & subtitle files into **Anki** via **AnkiConnect**.

## Architecture

* `crates/jpautomine-core`: Pure Rust mining engine (config, `.srt`/`.vtt`/`.ass` parsing, embedded subtitle extraction via `ffprobe`/`ffmpeg`, Sudachi morphological analysis, `i+1` & frequency filtering, `hoshidicts` Yomitan dictionary lookup & structured-content HTML rendering, concurrent FFmpeg media extraction, and AnkiConnect batch upload).
* `crates/jpautomine-cli`: Ergonomic CLI (`jpautomine`) with `indicatif` progress bars, `--dry-run` preview table, and automatic batch directory pairing.
* `crates/jpautomine-ui`: Lightweight native desktop GUI (`jpautomine-ui`) built with `egui`/`eframe`, featuring a guided 5-step first-run setup wizard, categorized dictionary manager, drag-and-drop mining with interactive candidate preview, and full settings editor.

## Prerequisites

1. **FFmpeg & FFprobe** on `PATH`.
2. **Anki** running with **AnkiConnect** (`http://127.0.0.1:8765`).
3. **Sudachi system dictionary** (e.g. `system_core.dic`):
   * On first interactive run, `jpautomine` will prompt to download `system_core.dic` automatically, or you can run:
     `jpautomine dict download-sudachi` (supports `--variant small|core|full`).
   * You can also place `system_core.dic` manually in `~/.local/share/jpautomine/sudachi/` (`%LOCALAPPDATA%\jpautomine\sudachi\` on Windows), set `SUDACHI_DICT_PATH`, or set `tokenizer.sudachi_dict_path` in `config.toml`.
4. **Yomitan dictionaries** (`.zip` files for terms, frequencies, and pitch accent):
   * On first interactive run, `jpautomine` will prompt to download and import the recommended dictionaries (**JMdict**, **JMnedict**, **Jiten**, **BCCWJ**, **アクセント辞典**), or you can run:
     `jpautomine dict download-recommended` (optionally `--only jmdict --only bccwj`).

## Desktop GUI (`jpautomine-ui`)

Build and run the native desktop app:

```bash
cargo run --release -p jpautomine-ui
```

* **First-Run Setup Wizard**: Guides you through downloading Sudachi V1, installing recommended Yomitan dictionaries, selecting Anki known-word decks & target deck/note type, and configuring `[field_mapping]` with a Yomitan-style token dropdown or custom HTML.
* **Mine Tab**: Drag & drop video/subtitle files or folders, override subtitle pairing per episode, run an interactive dry-run preview with checkboxes, and export selected cards to Anki with live progress.
* **Dictionaries Tab**: View installed dictionaries categorized by **Term**, **Frequency**, and **Pitch**, reorder priority with ↑/↓, toggle enabled state, or import `.zip` dictionaries.
* **Settings Tab**: Edit `[anki]`, `[field_mapping]`, `[filters]` (including `ignored.txt`), `[glossary]`, `[media]`, and `[tokenizer]` options, switch Dark/Light theme, or re-run the setup wizard.

## CLI Usage

```bash
# 1. Download recommended Yomitan dictionaries (or import your own .zip files)
jpautomine dict download-recommended
jpautomine dict import custom_dict.zip
jpautomine dict list

# 2. Generate a [field_mapping] block for your Anki Note Type
jpautomine anki-fields Lapis

# 3. Preview candidates without running FFmpeg or uploading to Anki
jpautomine mine episode01.mkv --dry-run

# 4. Mine a single video (auto-detects sibling or embedded Japanese subtitles)
jpautomine mine episode01.mkv

# 5. Mine a full season directory (auto-pairs subtitles by stem or episode number)
jpautomine mine ./season1/ --deck "Japanese::Mining"
```

## Configuration (`config.toml`)

`jpautomine` automatically creates `~/.config/jpautomine/config.toml` (or `%APPDATA%\jpautomine\config.toml` on Windows) on first run.

### `[field_mapping]` (1-to-1 Mapping)

Map your Anki Note Type field names (left) to `jpautomine` `CardData` keys (right):

* `expression`
* `reading`
* `sentence`
* `sentence_highlighted`
* `glossary_first`
* `glossary_all`
* `pitch_accent`
* `frequency_rank`
* `sentence_audio`
* `picture`
* `source_filename`

### Yomitan Tokens & `compact_glossaries`

`[field_mapping]` also supports **all standard Yomitan term markers** (either as bare keys or `{marker}` templates), including:

* `glossary`, `glossary-brief`, `glossary-no-dictionary`, `glossary-plain`, `glossary-first`, `glossary-first-brief`
* `single-glossary-<dict-slug>`, `single-glossary-<dict-slug>-brief`, `single-glossary-<dict-slug>-no-dictionary`, `single-glossary-<dict-slug>-plain`
* `single-frequency-number-<dict-slug>`, `single-frequency-<dict-slug>`, `frequency-harmonic-rank`, `frequency-average-rank`
* `pitch-accents`, `pitch-accent-positions`, `pitch-accent-categories`, `pitch-accent-graphs`
* `furigana`, `furigana-plain`, `cloze-prefix`, `cloze-body`, `cloze-body-kana`, `cloze-suffix`, `part-of-speech`, `tags`

Run `jpautomine dict list` to see the exact `<dict-slug>` for each installed dictionary.

To enable Yomitan's **Compact glossaries** (` | ` separator instead of `<ul><li>...</li></ul>`):

```toml
[glossary]
compact_glossaries = true
compact_tags = false
```

