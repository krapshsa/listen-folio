# ListenFolio

[English](../README.md) | [繁體中文](README.zh-TW.md) | [简体中文](README.zh-CN.md) | 日本語

Rust と GPUI で作られた Windows デスクトップ向け学習ツールです。音声や動画を、同期再生・辞書検索・編集・ノートおよび Anki カードへの書き出しができる文字起こしに変換します。

### 単語クリックでシーク再生

文字起こし内の任意の単語をクリックすると、その位置へ即座にシークして再生し、単語ごとのハイライトで同期追従します。

![単語をクリックして即座にシーク再生し単語ハイライトで追従する様子](assets/click-to-seek.webp)

### ラジアルメニューでの辞書検索と単語カード

単語を右クリック（または右方向へドラッグ）してラジアルメニューを開き、オフライン辞書で意味を調べて番号付きの単語カードを作成し、そのまま Anki へ書き出せます。

![ラジアルメニューからオフライン辞書を検索し単語カードを作成する様子](assets/radial-dictionary.webp)

## 機能

- **インポート**：ローカルの MP3 / MP4 / M4A、MP3 直リンク URL、YouTube / X 動画（原語字幕のアライメント対応）
- **オフライン文字起こし**：Whisper（`small` / `large-v3-turbo` / `large-v3`）内蔵、Vulkan GPU アクセラレーション対応（NVIDIA・AMD・Intel）および CPU 自動フォールバック
- **閲覧・復習**：音声／動画の同期再生、単語クリックでのシーク、ラジアルメニュー（辞書検索・単語カード作成・編集・コピー）
- **オフライン辞書**：Open English WordNet、ECDICT（繁体字／簡体字）、EJDict-hand をオンデマンドでダウンロード
- **エクスポート**：TXT、SRT 字幕、単体または一括の Anki `.apkg`
- **表示言語**：English、繁體中文、简体中文、日本語

## 使い方

GitHub Releases から `listenfolio-windows-x64.zip` をダウンロードし、書き込み可能なフォルダに展開して `listenfolio.exe` を起動します。

Whisper モデル、FFmpeg / yt-dlp / QuickJS、オフライン辞書はすべてアプリ内の「設定」から必要に応じてダウンロードできます。Vulkan GPU 高速化はシステムのグラフィックドライバーをそのまま利用するため、追加の GPU ランタイムのダウンロードは不要です。

データはすべて実行ファイルと同じフォルダ配下に保存されるポータブル構成です（バックアップや移行はフォルダごとコピーするだけ）：

```text
ListenFolio/
├── listenfolio.exe
├── listenfolio-vulkan.exe   # Vulkan GPU ワーカー
└── data/
    ├── config/              # 設定ファイル
    ├── dictionaries/        # オフライン辞書
    ├── logs/                # 診断ログ
    ├── models/              # Whisper モデル
    ├── tools/               # FFmpeg、yt-dlp、QuickJS
    └── transcripts/         # 文字起こし履歴とメディアアーカイブ
```

## ソースからのビルド

Windows 10/11 の詳細な環境構築手順（Rust MSVC、Visual Studio C++ Build Tools、Windows SDK、CMake、LLVM、任意の Vulkan SDK）は [BUILDING.md](BUILDING.md) を参照してください。先に前提条件チェックスクリプトを実行できます：

```powershell
# ビルド前提条件を確認（CPU のみの場合は -Mode Cpu を指定）
powershell -ExecutionPolicy Bypass -File .\scripts\check-windows-prereqs.ps1

# メインアプリをビルドして実行（CPU）
cargo run --release --locked
```

Vulkan ワーカーのビルド（Windows Vulkan SDK と `VULKAN_SDK` の設定が必要）およびリリース ZIP の作成：

```powershell
.\scripts\build-vulkan-worker.ps1     # target\release\listenfolio-vulkan.exe を出力
.\scripts\build-debug.ps1             # Vulkan ワーカー同梱の Debug ビルドを作成
.\scripts\build-windows-package.ps1   # target\release\listenfolio-windows-x64.zip を作成
```

ワークスペースはデスクトップアプリ（`listenfolio`）、共通の文字起こし・ワーカープロトコル（`crates/transcription`）、Vulkan ワーカー（`crates/vulkan-worker`）で構成されています。

## ライセンス

[Apache License 2.0](../LICENSE) の下で公開されています。
