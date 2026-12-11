# ListenFolio

English | [繁體中文](docs/README.zh-TW.md) | [简体中文](docs/README.zh-CN.md) | [日本語](docs/README.ja.md)

A Windows desktop study tool built with Rust and GPUI. Turn audio or video into playable, editable transcripts with offline dictionary lookup and Anki export.

### Click-to-Seek Playback

Click any word in the transcript to jump playback immediately and follow along with word-level highlighting.

![Click any word to jump playback and follow synced word highlighting](docs/assets/click-to-seek.webp)

### Radial Dictionary & Vocabulary Cards

Right-click (or drag right on) a word to open the radial menu, look it up in the offline dictionary, and build numbered vocabulary cards ready for Anki export.

![Open the radial word menu to look up offline definitions and build vocabulary cards](docs/assets/radial-dictionary.webp)

## Features

- **Import**: Local MP3 / MP4 / M4A files, direct MP3 URLs, and YouTube / X videos (with original-language subtitle alignment)
- **Offline Transcription**: Built-in Whisper (`small` / `large-v3-turbo` / `large-v3`) with out-of-the-box Vulkan GPU acceleration (NVIDIA, AMD, Intel) and automatic CPU fallback
- **Reading & Review**: Synced audio/video playback, click-to-seek words, and a radial word menu (dictionary lookup, vocabulary cards, inline edit, copy)
- **Offline Dictionaries**: On-demand Open English WordNet, ECDICT (Traditional & Simplified Chinese), and EJDict-hand
- **Export**: TXT, SRT subtitles, and single or batch Anki `.apkg` decks
- **UI Languages**: English, 繁體中文, 简体中文, 日本語

## Usage

Download `listenfolio-windows-x64.zip` from GitHub Releases, extract it to a writable folder, and run `listenfolio.exe`.

Whisper models, FFmpeg / yt-dlp / QuickJS, and offline dictionaries are all downloaded on demand in **Settings** — Vulkan GPU acceleration works out of the box with your system graphics driver (no extra GPU runtime download required).

All data is stored next to the executable (portable layout; copy the whole folder to back up or move):

```text
ListenFolio/
├── listenfolio.exe
├── listenfolio-vulkan.exe   # Vulkan GPU worker
└── data/
    ├── config/              # Preferences
    ├── dictionaries/        # Offline dictionaries
    ├── logs/                # Diagnostic logs
    ├── models/              # Whisper models
    ├── tools/               # FFmpeg, yt-dlp, QuickJS
    └── transcripts/         # Transcript history and archived media
```

## Build from Source

See [docs/BUILDING.md](docs/BUILDING.md) for full Windows 10/11 setup instructions (Rust MSVC, Visual Studio C++ Build Tools, Windows SDK, CMake, LLVM, and optional Vulkan SDK), or run the prerequisite checker first:

```powershell
# Check build prerequisites (use -Mode Cpu if skipping Vulkan)
powershell -ExecutionPolicy Bypass -File .\scripts\check-windows-prereqs.ps1

# Build and run the main app (CPU)
cargo run --release --locked
```

To build the Vulkan worker (requires the Windows Vulkan SDK with `VULKAN_SDK` set) or package a release ZIP:

```powershell
.\scripts\build-vulkan-worker.ps1     # Outputs target\release\listenfolio-vulkan.exe
.\scripts\build-debug.ps1             # Builds a Debug app paired with the Vulkan worker
.\scripts\build-windows-package.ps1   # Packages target\release\listenfolio-windows-x64.zip
```

The workspace consists of the desktop app (`listenfolio`), shared transcription and worker protocol (`crates/transcription`), and the Vulkan worker (`crates/vulkan-worker`).

## License

Licensed under the [Apache License, Version 2.0](LICENSE).
