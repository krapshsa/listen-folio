# ListenFolio

English | [繁體中文](docs/README.zh-TW.md) | [简体中文](docs/README.zh-CN.md) | [日本語](docs/README.ja.md)

A Windows desktop study tool built with Rust and GPUI. Turn audio or video into playable, editable transcripts with offline dictionary lookup and Anki export.

## Features

- **Import**: Local MP3 / MP4 / M4A files, direct MP3 URLs, and YouTube / X videos (with original-language subtitle alignment)
- **Offline Transcription**: Built-in Whisper (`small` / `large-v3-turbo` / `large-v3`) with NVIDIA CUDA acceleration
- **Reading & Review**: Synced audio/video playback, click-to-seek words, and a radial word menu (dictionary lookup, vocabulary cards, inline edit, copy)
- **Offline Dictionaries**: On-demand Open English WordNet, ECDICT (Traditional & Simplified Chinese), and EJDict-hand
- **Export**: TXT, SRT subtitles, and single or batch Anki `.apkg` decks
- **UI Languages**: English, 繁體中文, 简体中文, 日本語

## Usage

Download `listenfolio-windows-x64.zip` from GitHub Releases, extract it to a writable folder, and run `listenfolio.exe`.

Whisper models, FFmpeg / yt-dlp / QuickJS, offline dictionaries, and the NVIDIA CUDA 12.9.1 runtime are all downloaded on demand in **Settings** — no manual system dependencies required.

All data is stored next to the executable (portable layout; copy the whole folder to back up or move):

```text
ListenFolio/
├── listenfolio.exe
├── listenfolio-cuda.exe     # CUDA worker
├── cuda/12.9.1/             # NVIDIA CUDA runtime (on demand)
└── data/
    ├── config/              # Preferences
    ├── dictionaries/        # Offline dictionaries
    ├── logs/                # Diagnostic logs
    ├── models/              # Whisper models
    ├── tools/               # FFmpeg, yt-dlp, QuickJS
    └── transcripts/         # Transcript history and archived media
```

## Build from Source

Requirements: Windows 10/11, Rust stable (MSVC), Visual Studio Desktop development with C++, CMake, and LLVM (`winget install --id LLVM.LLVM --exact`).

```powershell
# Run the main app (CPU)
$env:LIBCLANG_PATH = 'C:\Program Files\LLVM\bin'
cargo run --release
```

To build the CUDA worker (requires CUDA Toolkit 12.9.1 with `CUDA_PATH` set) or package a release ZIP:

```powershell
.\scripts\build-cuda-worker.ps1       # Outputs target\release\listenfolio-cuda.exe
.\scripts\build-debug.ps1             # Builds a Debug app paired with the CUDA worker
.\scripts\build-windows-package.ps1   # Packages target\release\listenfolio-windows-x64.zip
```

The workspace consists of the desktop app (`listenfolio`), shared transcription and worker protocol (`crates/transcription`), and the CUDA worker (`crates/cuda-worker`).

## License & Code Signing

Licensed under the [Apache License, Version 2.0](LICENSE).

Free code signing provided by [SignPath.io](https://signpath.io/), certificate by [SignPath Foundation](https://signpath.org/). See the [Code Signing Policy](docs/CODE_SIGNING_POLICY.md) for details.
