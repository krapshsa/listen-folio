# ListenFolio

[English](../README.md) | [繁體中文](README.zh-TW.md) | 简体中文 | [日本語](README.ja.md)

Windows 桌面学习工具，使用 Rust 与 GPUI 构建。将音频或视频转为可同步播放、查词典、编辑并导出笔记与 Anki 卡片的逐字稿。

### 导入预览与转录设置

粘贴 YouTube、X 或 MP3 直链网址（或拖放本地文件）即可预览视频信息，选择对齐原文字幕或直接转录音频，并配合本地 Windows OCR、自动提取专有名词关键词与可选背景笔记提升识别准确度。

![预览视频网址、启用本地 OCR 与提取关键词并开始转录](assets/import-preview.webp)

### 视频点击跳播与阅读模式

点击逐字稿中的任意单词即可立即跳转播放并同步逐词高亮，还可在 `Default`、`Theater`（实时字幕叠加）、`Fullscreen` 与纯逐字稿 `Text` 阅读模式之间自由切换。

![点击单词即时跳播并切换 Default、Text 与 Theater 视频阅读模式](assets/click-to-seek.webp)

### 轮盘菜单查词典、短语建议与单词卡

右键点击单词（或按住向右拖动）打开轮盘菜单查询离线词库，通过原地短语建议将单词一键升级为上下文或可拆分短语卡，随时导出至 Anki。

![通过轮盘菜单查询离线词典、一键升级短语卡并创建编号单词卡](assets/radial-dictionary.webp)

## 功能

- **导入与预览**：本地 MP3 / MP4 / M4A、MP3 直链网址，以及 YouTube / X 视频；支持预览卡片、原文字幕对齐、可编辑标题与背景提示、自动提取关键词与一键重新转录
- **离线转录**：Cohere Transcribe 2.0（`Nano` / `2B`）支持 14 种语言与原生 10 ms 逐词时间轴，可选用本地 Windows OCR 识别画面专有名词；独立显卡开箱支持 Vulkan GPU 加速并自动回退 CPU
- **阅读与复习**：音视频同步播放（`Text` 纯逐字稿、`Default`、`Theater`、`Fullscreen` 模式）、点击单词跳转、`Ctrl+F` 全文搜索、明暗主题切换，以及轮盘菜单（查词典、原地短语建议升级、行内编辑、复制）
- **离线词库**：按需下载 Open English WordNet、ECDICT（繁／简）、EJDict-hand
- **导出**：TXT、SRT 字幕，以及单份或批量 Anki `.apkg`
- **界面语言**：English、繁體中文、简体中文、日本語

## 使用方式

从 GitHub Releases 下载 `listenfolio-windows-x64.zip`，解压到有写入权限的文件夹后运行 `listenfolio.exe`。

Transcribe 2.0 模型、FFmpeg / yt-dlp / QuickJS 与离线词库均可在程序的「设置」中按需下载；独立显卡开箱支持 Vulkan GPU 加速，并在需要时自动回退 CPU。

所有数据均以可执行文件所在目录为基准存放（绿色便携结构，备份或迁移时直接复制整个文件夹即可）：

```text
ListenFolio/
├── listenfolio.exe
└── data/
    ├── config/              # 偏好设置
    ├── dictionaries/        # 离线词库
    ├── logs/                # 诊断日志
    ├── models/              # Transcribe 2.0 推理引擎与模型
    ├── tools/               # FFmpeg、yt-dlp、QuickJS
    └── transcripts/         # 历史逐字稿与归档媒体
```

## 从源码构建

完整的 Windows 10/11 环境安装步骤（Rust MSVC、Visual Studio C++ Build Tools 与 Windows SDK）请参阅 [BUILDING.md](BUILDING.md)，或先运行环境依赖检查脚本：

```powershell
# 检查构建环境
powershell -ExecutionPolicy Bypass -File .\scripts\check-windows-prereqs.ps1

# 构建并运行主程序
cargo run --release --locked

# 打包发布压缩包
.\scripts\build-windows-package.ps1   # 输出 target\release\listenfolio-windows-x64.zip
```

Workspace 包含主程序 `listenfolio` 与共享转录／播放模块 `crates/transcription`。

## 许可协议

本项目采用 [Apache License 2.0](../LICENSE) 许可协议。
