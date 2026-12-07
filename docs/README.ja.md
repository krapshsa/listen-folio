# ListenFolio

[English](../README.md) | [繁體中文](README.zh-TW.md) | [简体中文](README.zh-CN.md) | 日本語

Rust と GPUI で作られた Windows デスクトップ向け学習ツールです。音声や動画を、同期再生・辞書検索・編集・ノートおよび Anki カードへの書き出しができる文字起こしに変換します。

## 機能

- **インポート**：ローカルの MP3 / MP4 / M4A、MP3 直リンク URL、YouTube / X 動画（原語字幕のアライメント対応）
- **オフライン文字起こし**：Whisper（`small` / `large-v3-turbo` / `large-v3`）内蔵、NVIDIA CUDA GPU アクセラレーション対応
- **閲覧・復習**：音声／動画の同期再生、単語クリックでのシーク、ラジアルメニュー（辞書検索・単語カード作成・編集・コピー）
- **オフライン辞書**：Open English WordNet、ECDICT（繁体字／簡体字）、EJDict-hand をオンデマンドでダウンロード
- **エクスポート**：TXT、SRT 字幕、単体または一括の Anki `.apkg`
- **表示言語**：English、繁體中文、简体中文、日本語

## 使い方

GitHub Releases から `listenfolio-windows-x64.zip` をダウンロードし、書き込み可能なフォルダに展開して `listenfolio.exe` を起動します。

Whisper モデル、FFmpeg / yt-dlp / QuickJS、オフライン辞書、NVIDIA CUDA 12.9.1 ランタイムはすべてアプリ内の「設定」から必要に応じてダウンロードでき、システムへの手動インストールは不要です。

データはすべて実行ファイルと同じフォルダ配下に保存されるポータブル構成です（バックアップや移行はフォルダごとコピーするだけ）：

```text
ListenFolio/
├── listenfolio.exe
├── listenfolio-cuda.exe     # CUDA ワーカー
├── cuda/12.9.1/             # NVIDIA CUDA ランタイム（オンデマンド取得）
└── data/
    ├── config/              # 設定ファイル
    ├── dictionaries/        # オフライン辞書
    ├── logs/                # 診断ログ
    ├── models/              # Whisper モデル
    ├── tools/               # FFmpeg、yt-dlp、QuickJS
    └── transcripts/         # 文字起こし履歴とメディアアーカイブ
```

## ソースからのビルド

要件：Windows 10/11、Rust stable（MSVC）、Visual Studio「C++ によるデスクトップ開発」、CMake、LLVM（`winget install --id LLVM.LLVM --exact`）。

```powershell
# メインアプリを実行（CPU）
$env:LIBCLANG_PATH = 'C:\Program Files\LLVM\bin'
cargo run --release
```

CUDA ワーカーのビルド（CUDA Toolkit 12.9.1 と `CUDA_PATH` の設定が必要）およびリリース ZIP の作成：

```powershell
.\scripts\build-cuda-worker.ps1       # target\release\listenfolio-cuda.exe を出力
.\scripts\build-debug.ps1             # CUDA ワーカー同梱の Debug ビルドを作成
.\scripts\build-windows-package.ps1   # target\release\listenfolio-windows-x64.zip を作成
```

ワークスペースはデスクトップアプリ（`listenfolio`）、共通の文字起こし・ワーカープロトコル（`crates/transcription`）、CUDA ワーカー（`crates/cuda-worker`）で構成されています。

## ライセンスとコード署名

[Apache License 2.0](../LICENSE) の下で公開されています。

Windows リリース版の無料コード署名は [SignPath.io](https://signpath.io/) により提供され、証明書は [SignPath Foundation](https://signpath.org/) により発行されます。詳細は [Code Signing Policy](CODE_SIGNING_POLICY.md) を参照してください。
