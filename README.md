# ListenFolio

English | [繁體中文](docs/README.zh-TW.md) | [简体中文](docs/README.zh-CN.md) | [日本語](docs/README.ja.md)

A Windows desktop study tool built with Rust and GPUI. Turn audio or video into playable, editable transcripts with offline dictionary lookup and Anki export.

### Import Preview & Transcription Setup

Paste a YouTube, X, or direct MP3 link (or drop a local file) to preview metadata, align original-language subtitles or transcribe audio directly with local Windows OCR, extracted proper-noun keywords, and optional context notes.

![Preview a video URL, enable local OCR and extracted keywords, and start transcription](docs/assets/import-preview.webp)

### Click-to-Seek Playback & Reading Modes

Click any word in the transcript to jump playback immediately with synced word-level highlighting, and switch seamlessly between `Default`, `Theater` (with live subtitle overlay), `Fullscreen`, and transcript-only `Text` reading modes.

![Click any word to jump playback and switch between Default, Text, and Theater video modes](docs/assets/click-to-seek.webp)

### Radial Dictionary, Phrase Suggestions & Vocabulary Cards

Right-click (or drag right on) a word to open the radial menu, look up offline definitions, upgrade single words into contextual or separable phrases in place, and build numbered vocabulary cards ready for Anki export.

![Open the radial word menu to look up offline definitions, upgrade to multi-word phrases, and build vocabulary cards](docs/assets/radial-dictionary.webp)

## Features

- **Import & Preview**: Local MP3 / MP4 / M4A files, direct MP3 URLs, and YouTube / X videos with rich preview cards, original-language subtitle alignment, editable metadata hints, extracted keywords, optional context notes, and one-click re-transcription
- **Offline Transcription**: Cohere Transcribe 2.0 (`Nano` / `2B`) across 14 languages with native 10 ms word timestamps, optional local Windows OCR for on-screen proper nouns, Vulkan GPU acceleration for discrete GPUs, and automatic CPU fallback
- **Reading & Review**: Synced audio/video playback (`Text`, `Default`, `Theater`, and `Fullscreen` modes), click-to-seek words, `Ctrl+F` transcript search, light/dark themes, and a radial word menu (dictionary lookup, in-place phrase suggestions, inline edit, copy)
- **Offline Dictionaries**: On-demand Open English WordNet, ECDICT (Traditional & Simplified Chinese), and EJDict-hand
- **Export**: TXT, SRT subtitles, and single or batch Anki `.apkg` decks
- **UI Languages**: English, 繁體中文, 简体中文, 日本語

## Usage

Download `listenfolio-windows-x64.zip` from GitHub Releases, extract it to a writable folder, and run `listenfolio.exe`.

Transcribe 2.0 models, FFmpeg / yt-dlp / QuickJS, and offline dictionaries are all downloaded on demand in **Settings** — Vulkan GPU acceleration works out of the box on discrete GPUs with automatic CPU fallback.

All data is stored next to the executable (portable layout; copy the whole folder to back up or move):

```text
ListenFolio/
├── listenfolio.exe
└── data/
    ├── config/              # Preferences
    ├── dictionaries/        # Offline dictionaries
    ├── logs/                # Diagnostic logs
    ├── models/              # Transcribe 2.0 runtime & GGUF models
    ├── tools/               # FFmpeg, yt-dlp, QuickJS
    └── transcripts/         # Transcript history and archived media
```

## Build from Source

See [docs/BUILDING.md](docs/BUILDING.md) for full Windows 10/11 setup instructions (Rust MSVC, Visual Studio C++ Build Tools, and Windows SDK), or run the prerequisite checker first:

```powershell
# Check build prerequisites
powershell -ExecutionPolicy Bypass -File .\scripts\check-windows-prereqs.ps1

# Build and run the main app
cargo run --release --locked

# Package a portable release ZIP
.\scripts\build-windows-package.ps1   # Outputs target\release\listenfolio-windows-x64.zip
```

The workspace consists of the desktop app (`listenfolio`) and shared transcription/playback utilities (`crates/transcription`).

## License

Licensed under the [Apache License, Version 2.0](LICENSE).
