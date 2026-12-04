# jpautomine

Automated Japanese sentence mining from video & subtitle files into **Anki** via **AnkiConnect**.

## Features

* **Automated `i+1` Sentence Mining**: Parses `.srt`, `.vtt`, and `.ass` subtitles (or extracts embedded tracks via `ffprobe`/`ffmpeg`), tokenizes with Sudachi morphological analysis, and filters candidates by `i+1` and frequency rank.
* **AnkiConnect Vocabulary Sync**: Reads your known vocabulary directly from selected Anki decks, with optional `-is:new` exclusion for unstudied cards and a custom `ignored.txt` word list.
* **Full Yomitan Dictionary Support**: Powered by `hoshidicts` for term, frequency, and pitch accent dictionaries, supporting structured-content HTML, compact glossaries, categorized priority ordering, and all standard Yomitan `{marker}` field-mapping tokens.
* **Concurrent Media Extraction & Batch Pairing**: Extracts sentence audio (`.opus`/`.mp3`) and screenshots (`.webp`) concurrently with FFmpeg, and auto-pairs full season directories of videos and subtitles.
* **Native Desktop GUI & CLI**: Includes both a lightweight native `egui` desktop app (`jpautomine-ui`, with a 5-step first-run setup wizard, drag-and-drop mining, and interactive dry-run preview) and an ergonomic CLI (`jpautomine`).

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

## Download

Pre-built binaries for **Windows (`x86_64`)**, **Linux (`x86_64`)**, and **macOS (Apple Silicon `arm64` & Intel `x86_64`)** are available on the [GitHub Releases](../../releases) page. Each archive bundles both `jpautomine-ui` (GUI) and `jpautomine` (CLI) along with `SHA256SUMS.txt`.

Or build from source:

```bash
cargo build --release -p jpautomine-ui -p jpautomine-cli
```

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

## Architecture

* `crates/jpautomine-core`: Pure Rust mining engine (config, `.srt`/`.vtt`/`.ass` parsing, embedded subtitle extraction via `ffprobe`/`ffmpeg`, Sudachi morphological analysis, `i+1` & frequency filtering, `hoshidicts` Yomitan dictionary lookup & structured-content HTML rendering, concurrent FFmpeg media extraction, and AnkiConnect batch upload).
* `crates/jpautomine-cli`: Ergonomic CLI (`jpautomine`) with `indicatif` progress bars, `--dry-run` preview table, and automatic batch directory pairing.
* `crates/jpautomine-ui`: Lightweight native desktop GUI (`jpautomine-ui`) built with `egui`/`eframe`, featuring a guided 5-step first-run setup wizard, categorized dictionary manager, drag-and-drop mining with interactive candidate preview, and full settings editor.

## Libraries

| Library | License |
|---|---|
| [hoshidicts](https://github.com/Manhhao/hoshidicts-rs) | GPL-3.0-or-later |
| [sudachi](https://github.com/WorksApplications/sudachi.rs) | Apache-2.0 |
| [eframe](https://github.com/emilk/egui/tree/main/crates/eframe) & [egui_extras](https://github.com/emilk/egui) | MIT OR Apache-2.0 |
| [rfd](https://github.com/PolyMeilex/rfd) | MIT |
| [tokio](https://github.com/tokio-rs/tokio) | MIT |
| [reqwest](https://github.com/seanmonstar/reqwest) | MIT OR Apache-2.0 |
| [serde](https://github.com/serde-rs/serde) & [serde_json](https://github.com/serde-rs/json) | MIT OR Apache-2.0 |
| [toml](https://github.com/toml-rs/toml) | MIT OR Apache-2.0 |
| [clap](https://github.com/clap-rs/clap) | MIT OR Apache-2.0 |
| [indicatif](https://github.com/console-rs/indicatif) | MIT |
| [comfy-table](https://github.com/nukesor/comfy-table) | MIT |
| [anyhow](https://github.com/dtolnay/anyhow) | MIT OR Apache-2.0 |
| [tracing](https://github.com/tokio-rs/tracing) & [tracing-subscriber](https://github.com/tokio-rs/tracing) | MIT |
| [directories](https://github.com/soc/directories-rs) | MIT OR Apache-2.0 |
| [regex](https://github.com/rust-lang/regex) | MIT OR Apache-2.0 |
| [base64](https://github.com/marshallpierce/rust-base64) | MIT OR Apache-2.0 |
| [tempfile](https://github.com/Stebalien/tempfile) | MIT OR Apache-2.0 |
| [zip](https://github.com/zip-rs/zip2) | MIT |

## Attribution

* **[Yomitan](https://github.com/yomidevs/yomitan)** (`GPL-3.0-or-later`): Yomitan's dictionary archive schema, structured-content glossary HTML formatting, compact glossary layout, and `{marker}` Anki field-mapping token conventions inspired and informed `jpautomine`'s card builder and field-mapping UI.
* **[hoshidicts](https://github.com/Manhhao/hoshidicts)** & **[hoshidicts-rs](https://github.com/Manhhao/hoshidicts-rs)** (`GPL-3.0-or-later`): Dictionary indexing, deinflection, and lookup engine.
* **[SudachiDict](https://github.com/WorksApplications/SudachiDict)** (`Apache-2.0`): Japanese morphological analyzer dictionaries by Works Applications.
* **[AnkiConnect](https://github.com/FooSoft/anki-connect)** (`GPL-3.0`): Local HTTP API used to read known vocabulary decks and upload mined notes to Anki.
* **Recommended Dictionaries** (optionally downloaded on user request):
  * **JMdict** & **JMnedict** via [yomidevs/jmdict-yomitan](https://github.com/yomidevs/jmdict-yomitan) (EDRDG dictionary data, `CC BY-SA 4.0`).
  * **Jiten** media frequency list via [jiten.moe](https://jiten.moe).
  * **BCCWJ** frequency list via [Kuuuube/yomitan-dictionaries](https://github.com/Kuuuube/yomitan-dictionaries).
  * **Kanjium Pitch Accent** via [toasted-nutbread/yomichan-pitch-accent-dictionary](https://github.com/toasted-nutbread/yomichan-pitch-accent-dictionary).
* **[FFmpeg](https://ffmpeg.org/)**: Invoked as an external CLI tool for subtitle extraction, audio clipping, and screenshot capture.

## License

This project is licensed under the **GNU General Public License v3.0 or later** (`GPL-3.0-or-later`). See [LICENSE](LICENSE) for the full text.
