# ListenFolio

[English](../README.md) | [繁體中文](README.zh-TW.md) | [简体中文](README.zh-CN.md) | 日本語

Rust と GPUI で作られた Windows デスクトップ向け学習ツールです。音声や動画を、同期再生・辞書検索・編集・ノートおよび Anki カードへの書き出しができる文字起こしに変換します。

### インポートプレビューと文字起こし設定

YouTube・X・MP3 直リンク URL を貼り付ける（またはローカルファイルをドロップする）と詳細をプレビュー表示し、原語字幕のアライメントまたは音声からの直接文字起こし、ローカル Windows OCR、抽出キーワード、補足メモを設定して開始できます。

![動画 URL をプレビューし、ローカル OCR と抽出キーワードを有効にして文字起こしを開始する様子](assets/import-preview.webp)

### 単語クリックでのシーク再生と閲覧モード

文字起こし内の任意の単語をクリックすると単語ハイライト付きで即座にシーク再生でき、`Default`、`Theater`（字幕オーバーレイ付き）、`Fullscreen`、および文字起こしのみの `Text` モードを自在に切り替えられます。

![単語クリックで即座にシーク再生し、Default・Text・Theater の各閲覧モードを切り替える様子](assets/click-to-seek.webp)

### ラジアルメニューでの辞書検索・フレーズ提案・単語カード

単語を右クリック（または右方向へドラッグ）してラジアルメニューからオフライン辞書を検索し、その場に表示されるフレーズ提案から文脈フレーズや分離句動詞へワンクリックでアップグレードして Anki 用カードを作成できます。

![ラジアルメニューからオフライン辞書を検索し、フレーズ提案で単語カードをアップグレードする様子](assets/radial-dictionary.webp)

## 機能

- **インポートとプレビュー**：ローカルの MP3 / MP4 / M4A、MP3 直リンク URL、YouTube / X 動画に対応。プレビューカード、原語字幕アライメント、編集可能なタイトル・コンテキストヒント、抽出キーワード、ワンクリック再文字起こしを搭載
- **オフライン文字起こし**：Cohere Transcribe 2.0（`Nano` / `2B`）で 14 言語と 10 ms 単語タイムスタンプに対応。画面内の固有名詞を補正するローカル Windows OCR、専用 GPU での Vulkan 高速化および CPU 自動フォールバックをサポート
- **閲覧・復習**：音声／動画の同期再生（`Text` 文字起こし専用・`Default`・`Theater`・`Fullscreen` モード）、単語クリックでのシーク、`Ctrl+F` 文字起こし検索、ライト／ダークテーマ、ラジアルメニュー（辞書検索・インプレースのフレーズ提案・インライン編集・コピー）
- **オフライン辞書**：Open English WordNet、ECDICT（繁体字／簡体字）、EJDict-hand をオンデマンドでダウンロード
- **エクスポート**：TXT、SRT 字幕、単体または一括の Anki `.apkg`
- **表示言語**：English、繁體中文、简体中文、日本語

## 使い方

GitHub Releases から `listenfolio-windows-x64.zip` をダウンロードし、書き込み可能なフォルダに展開して `listenfolio.exe` を起動します。

Transcribe 2.0 モデル、FFmpeg / yt-dlp / QuickJS、オフライン辞書はすべてアプリ内の「設定」から必要に応じてダウンロードできます。専用 GPU では Vulkan 高速化をそのまま利用し、必要に応じて CPU へ自動フォールバックします。

データはすべて実行ファイルと同じフォルダ配下に保存されるポータブル構成です（バックアップや移行はフォルダごとコピーするだけ）：

```text
ListenFolio/
├── listenfolio.exe
└── data/
    ├── config/              # 設定ファイル
    ├── dictionaries/        # オフライン辞書
    ├── logs/                # 診断ログ
    ├── models/              # Transcribe 2.0 ランタイムとモデル
    ├── tools/               # FFmpeg、yt-dlp、QuickJS
    └── transcripts/         # 文字起こし履歴とメディアアーカイブ
```

## ソースからのビルド

Windows 10/11 の詳細な環境構築手順（Rust MSVC、Visual Studio C++ Build Tools、Windows SDK）は [BUILDING.md](BUILDING.md) を参照してください。先に前提条件チェックスクリプトを実行できます：

```powershell
# ビルド前提条件を確認
powershell -ExecutionPolicy Bypass -File .\scripts\check-windows-prereqs.ps1

# メインアプリをビルドして実行
cargo run --release --locked

# リリース ZIP を作成
.\scripts\build-windows-package.ps1   # target\release\listenfolio-windows-x64.zip を作成
```

ワークスペースはデスクトップアプリ（`listenfolio`）と共通の文字起こし・再生モジュール（`crates/transcription`）で構成されています。

## ライセンス

[Apache License 2.0](../LICENSE) の下で公開されています。
