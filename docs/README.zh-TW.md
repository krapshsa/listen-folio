# ListenFolio

[English](../README.md) | 繁體中文 | [简体中文](README.zh-CN.md) | [日本語](README.ja.md)

Windows 桌面學習工具，使用 Rust 與 GPUI 製作。把課程音訊或影片轉成可同步播放、查字典、編輯並匯出筆記與 Anki 卡片的逐字稿。

### 匯入預覽與轉錄設定

貼上 YouTube、X 或 MP3 直連網址（或拖放本機檔案）即可預覽影片資訊，選擇對齊原文字幕或直接轉錄音訊，並搭配本機 Windows OCR、自動擷取專有名詞關鍵字與選填背景筆記提升辨識準確度。

![預覽影片網址、啟用本機 OCR 與擷取關鍵字並開始轉錄](assets/import-preview.webp)

### 影片點擊跳播與閱讀模式

點擊逐字稿中的任何單字即可立即跳轉播放並同步逐字高亮，還能在 `Default`、`Theater`（即時字幕疊加）、`Fullscreen` 與純逐字稿 `Text` 閱讀模式之間自由切換。

![點擊單字即時跳播並切換 Default、Text 與 Theater 影片閱讀模式](assets/click-to-seek.webp)

### 圓盤選單查字典、片語建議與單字卡

對單字按右鍵（或按住向右拖曳）開啟圓盤選單查詢離線詞庫，直接透過原地片語建議將單字升級為上下文或可拆式片語卡，隨時匯出至 Anki。

![透過圓盤選單查詢離線字典、一鍵升級片語卡並建立編號單字卡](assets/radial-dictionary.webp)

## 功能

- **匯入與預覽**：本機 MP3 / MP4 / M4A、MP3 直連網址，以及 YouTube / X 影片；支援預覽卡片、原文字幕對齊、可編輯標題與背景提示、自動擷取關鍵字與一鍵重新轉錄
- **離線轉錄**：Cohere Transcribe 2.0（`Nano` / `2B`）支援 14 種語言與原生 10 ms 逐字時間軸，可選用本機 Windows OCR 辨識畫面專有名詞；獨立顯卡開箱支援 Vulkan GPU 加速並自動退回 CPU
- **閱讀與複習**：影音同步播放（`Text` 純逐字稿、`Default`、`Theater`、`Fullscreen` 模式）、點擊單字跳轉、`Ctrl+F` 全文搜尋、明暗主題切換，以及圓盤選單（查字典、原地片語建議升級、行內編輯、複製）
- **離線詞庫**：按需下載 Open English WordNet、ECDICT（繁／簡）、EJDict-hand
- **匯出**：TXT、SRT 字幕，以及單份或批次 Anki `.apkg`
- **介面語言**：English、繁體中文、简体中文、日本語

## 使用方式

從 GitHub Releases 下載 `listenfolio-windows-x64.zip`，解壓到有寫入權限的資料夾後執行 `listenfolio.exe`。

Transcribe 2.0 模型、FFmpeg / yt-dlp / QuickJS 與離線詞庫都會在程式的「設定」中按需下載；獨立顯卡開箱支援 Vulkan GPU 加速，並於需要時自動退回 CPU。

所有資料皆以執行檔所在位置為基準存放（可攜式結構，備份時直接複製整個資料夾即可）：

```text
ListenFolio/
├── listenfolio.exe
└── data/
    ├── config/              # 偏好設定
    ├── dictionaries/        # 離線詞庫
    ├── logs/                # 診斷記錄
    ├── models/              # Transcribe 2.0 推論引擎與模型
    ├── tools/               # FFmpeg、yt-dlp、QuickJS
    └── transcripts/         # 歷史逐字稿與封存媒體
```

## 從原始碼建置

完整的 Windows 10/11 環境安裝步驟（Rust MSVC、Visual Studio C++ Build Tools 與 Windows SDK）請參閱 [BUILDING.md](BUILDING.md)，或先執行環境相依性檢查腳本：

```powershell
# 檢查建置環境
powershell -ExecutionPolicy Bypass -File .\scripts\check-windows-prereqs.ps1

# 建置並執行主程式
cargo run --release --locked

# 打包發行檔
.\scripts\build-windows-package.ps1   # 輸出 target\release\listenfolio-windows-x64.zip
```

Workspace 包含主程式 `listenfolio` 與共用轉錄／播放模組 `crates/transcription`。

## 授權

本專案以 [Apache License 2.0](../LICENSE) 授權。
