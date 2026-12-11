# ListenFolio

[English](../README.md) | 繁體中文 | [简体中文](README.zh-CN.md) | [日本語](README.ja.md)

Windows 桌面學習工具，使用 Rust 與 GPUI 製作。把課程音訊或影片轉成可同步播放、查字典、編輯並匯出筆記與 Anki 卡片的逐字稿。

### 點擊單字跳播

點擊逐字稿中的任何單字即可立即跳轉播放，並以逐字高亮同步跟讀。

![點擊單字即時跳播並同步逐字高亮](assets/click-to-seek.webp)

### 圓盤選單查字典與單字卡

對單字按右鍵（或按住向右拖曳）開啟圓盤選單，即時查詢離線詞庫並建立編號單字卡，隨時匯出至 Anki。

![透過圓盤選單查詢離線字典並建立單字卡](assets/radial-dictionary.webp)

## 功能

- **匯入來源**：本機 MP3 / MP4 / M4A、MP3 直連網址，以及 YouTube / X 影片（支援原文字幕對齊）
- **離線轉錄**：內建 Whisper（`small` / `large-v3-turbo` / `large-v3`），開箱支援 Vulkan GPU 加速（NVIDIA、AMD、Intel）並自動退回 CPU
- **閱讀與複習**：影音同步播放、點擊單字跳轉、圓盤選單（查字典、建立單字卡、編輯、複製）
- **離線詞庫**：按需下載 Open English WordNet、ECDICT（繁／簡）、EJDict-hand
- **匯出**：TXT、SRT 字幕，以及單份或批次 Anki `.apkg`
- **介面語言**：English、繁體中文、简体中文、日本語

## 使用方式

從 GitHub Releases 下載 `listenfolio-windows-x64.zip`，解壓到有寫入權限的資料夾後執行 `listenfolio.exe`。

Whisper 模型、FFmpeg / yt-dlp / QuickJS 與離線詞庫都會在程式的「設定」中按需下載；Vulkan GPU 加速直接使用系統顯示卡驅動程式，免額外下載任何 GPU Runtime。

所有資料皆以執行檔所在位置為基準存放（可攜式結構，備份時直接複製整個資料夾即可）：

```text
ListenFolio/
├── listenfolio.exe
├── listenfolio-vulkan.exe   # Vulkan GPU 加速工作程序
└── data/
    ├── config/              # 偏好設定
    ├── dictionaries/        # 離線詞庫
    ├── logs/                # 診斷記錄
    ├── models/              # Whisper 模型
    ├── tools/               # FFmpeg、yt-dlp、QuickJS
    └── transcripts/         # 歷史逐字稿與封存媒體
```

## 從原始碼建置

完整的 Windows 10/11 環境安裝步驟（Rust MSVC、Visual Studio C++ Build Tools、Windows SDK、CMake、LLVM 與可選 Vulkan SDK）請參閱 [BUILDING.md](BUILDING.md)，或先執行環境相依性檢查腳本：

```powershell
# 檢查建置環境（純 CPU 可加 -Mode Cpu）
powershell -ExecutionPolicy Bypass -File .\scripts\check-windows-prereqs.ps1

# 建置並執行主程式（CPU）
cargo run --release --locked
```

若要建置 Vulkan worker（需 Windows Vulkan SDK 並設定 `VULKAN_SDK`）或打包發行檔：

```powershell
.\scripts\build-vulkan-worker.ps1     # 輸出 target\release\listenfolio-vulkan.exe
.\scripts\build-debug.ps1             # 建置附帶 Vulkan worker 的 Debug 主程式
.\scripts\build-windows-package.ps1   # 打包 target\release\listenfolio-windows-x64.zip
```

Workspace 包含主程式 `listenfolio`、共用轉錄與協定 `crates/transcription`，以及 `crates/vulkan-worker`。

## 授權

本專案以 [Apache License 2.0](../LICENSE) 授權。
