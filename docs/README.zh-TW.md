# ListenFolio

[English](../README.md) | 繁體中文 | [简体中文](README.zh-CN.md) | [日本語](README.ja.md)

Windows 桌面學習工具，使用 Rust 與 GPUI 製作。把課程音訊或影片轉成可同步播放、查字典、編輯並匯出筆記與 Anki 卡片的逐字稿。

## 功能

- **匯入來源**：本機 MP3 / MP4 / M4A、MP3 直連網址，以及 YouTube / X 影片（支援原文字幕對齊）
- **離線轉錄**：內建 Whisper（`small` / `large-v3-turbo` / `large-v3`），支援 NVIDIA CUDA GPU 加速
- **閱讀與複習**：影音同步播放、點擊單字跳轉、圓盤選單（查字典、建立單字卡、編輯、複製）
- **離線詞庫**：按需下載 Open English WordNet、ECDICT（繁／簡）、EJDict-hand
- **匯出**：TXT、SRT 字幕，以及單份或批次 Anki `.apkg`
- **介面語言**：English、繁體中文、简体中文、日本語

## 使用方式

從 GitHub Releases 下載 `listenfolio-windows-x64.zip`，解壓到有寫入權限的資料夾後執行 `listenfolio.exe`。

Whisper 模型、FFmpeg / yt-dlp / QuickJS、離線詞庫與 NVIDIA CUDA 12.9.1 Runtime 都會在程式的「設定」中按需下載，不需額外手動安裝系統依賴。

所有資料皆以執行檔所在位置為基準存放（可攜式結構，備份時直接複製整個資料夾即可）：

```text
ListenFolio/
├── listenfolio.exe
├── listenfolio-cuda.exe     # CUDA 加速工作程序
├── cuda/12.9.1/             # NVIDIA CUDA Runtime（按需下載）
└── data/
    ├── config/              # 偏好設定
    ├── dictionaries/        # 離線詞庫
    ├── logs/                # 診斷記錄
    ├── models/              # Whisper 模型
    ├── tools/               # FFmpeg、yt-dlp、QuickJS
    └── transcripts/         # 歷史逐字稿與封存媒體
```

## 從原始碼建置

需求：Windows 10/11、Rust stable（MSVC）、Visual Studio C++ 桌面開發工具、CMake、LLVM（`winget install --id LLVM.LLVM --exact`）。

```powershell
# 執行主程式（CPU）
$env:LIBCLANG_PATH = 'C:\Program Files\LLVM\bin'
cargo run --release
```

若要建置 CUDA worker（需 CUDA Toolkit 12.9.1 並設定 `CUDA_PATH`）或打包發行檔：

```powershell
.\scripts\build-cuda-worker.ps1       # 輸出 target\release\listenfolio-cuda.exe
.\scripts\build-debug.ps1             # 建置附帶 CUDA worker 的 Debug 主程式
.\scripts\build-windows-package.ps1   # 打包 target\release\listenfolio-windows-x64.zip
```

Workspace 包含主程式 `listenfolio`、共用轉錄與協定 `crates/transcription`，以及 `crates/cuda-worker`。

## 授權與程式碼簽章

本專案以 [Apache License 2.0](../LICENSE) 授權。

Windows 發行檔的免費程式碼簽章由 [SignPath.io](https://signpath.io/) 提供，憑證由 [SignPath Foundation](https://signpath.org/) 簽發，詳見 [Code Signing Policy](CODE_SIGNING_POLICY.md)。
