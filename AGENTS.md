# AGENTS.md

Guide for AI coding agents and contributors working on **jpautomine** — an automated Japanese sentence mining tool from video & subtitle files into Anki via AnkiConnect.

## Workspace Layout

Rust 2024 edition (`Cargo.toml` workspace resolver `2`, license `GPL-3.0-only`):

- `crates/jpautomine-core` — Pure mining engine library:
  - `src/config.rs` — TOML configuration (`Config`, `AnkiConfig`, `FilterConfig`, `DerivedFormsConfig`, `MediaConfig`, `AudioConfig`, `GlossaryConfig`, `SubtitleFilterConfig`).
  - `src/subtitles/` — `.srt`, `.vtt`, `.ass` parsing, embedded subtitle extraction (`ffprobe`/`ffmpeg`), cleaning/merging filters, and `alass-core` auto-sync.
  - `src/tokenizer/` — Sudachi morphological analyzer (`Mode::C`), kana conversion, and POS/content filtering.
  - `src/derived.rs` — Configurable Jiten-style **Derived Forms** matching (`verb_stem_nouns`, `honorific_prefixes`, `potential_passive`, `adverbial_forms`, `verb_adj_variants`, `appearance_impression`, `adjective_nouns`, `degree`, `feelings_tendencies`, `tendency`, `intensifying_ma`).
  - `src/filter.rs` — `i+1` selection, known/ignored word matching (including derived forms), `skip_kana_only`, and episode-wide deduplication.
  - `src/dictionary/` — `hoshidicts` Yomitan dictionary import/lookup, frequency ranking, and structured-content HTML rendering.
  - `src/card.rs` — `CardData`, Yomitan `{marker}` resolution, and `[field_mapping]` rendering/validation.
  - `src/media/mod.rs` — Concurrent FFmpeg sentence audio/screenshot extraction, Japanese audio track probing/selection, and Windows `CREATE_NO_WINDOW` helpers.
  - `src/audio/mod.rs` — Expression pronunciation audio (`{audio}`) fetching and MD5 helpers.
  - `src/anki/mod.rs` — AnkiConnect HTTP client (`storeMediaFile`, `addNotes`, known-word sync, validation).
  - `src/pipeline.rs` — Orchestrates analysis, media extraction, expression audio fetching, and Anki upload.
  - `src/batch.rs` — Video/subtitle auto-pairing for season directories.
- `crates/jpautomine-cli` — CLI binary (`jpautomine`) built with `clap`, `indicatif`, and `comfy-table`.
- `crates/jpautomine-ui` — Native desktop GUI (`jpautomine-ui`) built with `eframe`/`egui` (`views/`, `components/`, `state.rs`, `preview_media.rs`).

## Build & Test

### Prerequisites
- **CMake** and a **C/C++ compiler** (required by the `hoshidicts-rs` git dependency's `build.rs`):
  - Windows: MSVC (Visual Studio / Build Tools with C++ workload) + CMake (`winget install Kitware.CMake`).
  - Linux: `gcc-14`, `g++-14`, `cmake`, `pkg-config`, plus GUI dev libs (`libfontconfig1-dev`, `libxkbcommon-dev`, `libwayland-dev`, `libx11-dev`, `libxcb-render0-dev`, `libxcb-shape0-dev`, `libxcb-xfixes0-dev`, `libgl-dev`, `libegl-dev`).
- **FFmpeg & FFprobe** on `PATH` (required at runtime and for media extraction unit tests).

### Common Commands
```sh
cargo test --workspace --locked
cargo test -p jpautomine-core
cargo check --workspace
cargo build --release --locked -p jpautomine-cli -p jpautomine-ui
```

## Conventions & Invariants

- **Backward-compatible configs**: All config structs in `config.rs` use `#[serde(default)]` so older `config.toml` files load cleanly when new options are added. Keep new behavioral filters opted-in (default `false`) unless explicitly intended for all users.
- **Lowercase Anki media**: Generated and stored Anki media filenames (sentence audio, screenshots, expression audio) and note references (`[sound:...]`, `<img src="...">`) are always lowercased via `sanitize_media_stem`, `AnkiClient::store_media_file`, and `CardData::set_*_filename`. Do **not** lowercase display metadata (`source_filename` / `MiscInfo`) or Anki tags (`jpautomine::...`).
- **No flashing consoles on Windows**: Apply `apply_no_window` (for `tokio::process::Command`) or `apply_no_window_std` (for `std::process::Command`) whenever spawning subprocesses (`ffmpeg`, `ffprobe`, `ffplay`, etc.).
- **Non-blocking UI**: In `jpautomine-ui`, run I/O, FFmpeg, AnkiConnect, and dictionary work on the Tokio runtime in `state.rs` and report results back via channels.
- **Testability**: Keep core pipeline logic testable without live Anki/Sudachi/dictionaries using the `Tokenizer` and `DictionaryLookup` traits and local mock TCP AnkiConnect servers in unit tests.

## Commits, CI & Releases

- **Commit messages**: Use Conventional Commits with comma-separated scopes when touching multiple areas (e.g., `feat(media,anki): lowercase media filenames and note references`, `feat(filter,ui): add configurable derived forms matching`, `ci: add test workflow on push to main`).
- **CI** (`.github/workflows/ci.yml`): Runs `cargo test --workspace --locked` on `ubuntu-24.04` for pushes and PRs to `main` (and `workflow_dispatch`).
- **Releases** (`.github/workflows/release-draft.yml`): Manually triggered via `workflow_dispatch` with a semver input (e.g. `1.2.1`). Builds `linux-x86_64`, `windows-x86_64`, `macos-arm64`, and `macos-x86_64` archives plus `SHA256SUMS.txt` and creates a GitHub Release draft ready to edit and publish.
