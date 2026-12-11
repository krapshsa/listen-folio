# ListenFolio

[English](../README.md) | [繁體中文](README.zh-TW.md) | 简体中文 | [日本語](README.ja.md)

Windows 桌面学习工具，使用 Rust 与 GPUI 构建。将音频或视频转为可同步播放、查词典、编辑并导出笔记与 Anki 卡片的逐字稿。

### 点击单词跳播

点击逐字稿中的任意单词即可立即跳转播放，并以逐词高亮同步跟读。

![点击单词即时跳播并同步逐词高亮](assets/click-to-seek.webp)

### 轮盘菜单查词典与单词卡

右键点击单词（或按住向右拖动）打开轮盘菜单，即时查询离线词库并建立编号单词卡，随时导出至 Anki。

![通过轮盘菜单查询离线词典并创建单词卡](assets/radial-dictionary.webp)

## 功能

- **导入来源**：本地 MP3 / MP4 / M4A、MP3 直链网址，以及 YouTube / X 视频（支持原文字幕对齐）
- **离线转录**：内置 Whisper（`small` / `large-v3-turbo` / `large-v3`），开箱支持 Vulkan GPU 加速（NVIDIA、AMD、Intel）并自动回退 CPU
- **阅读与复习**：音视频同步播放、点击单词跳转、轮盘菜单（查词典、创建单词卡、编辑、复制）
- **离线词库**：按需下载 Open English WordNet、ECDICT（繁／简）、EJDict-hand
- **导出**：TXT、SRT 字幕，以及单份或批量 Anki `.apkg`
- **界面语言**：English、繁體中文、简体中文、日本語

## 使用方式

从 GitHub Releases 下载 `listenfolio-windows-x64.zip`，解压到有写入权限的文件夹后运行 `listenfolio.exe`。

Whisper 模型、FFmpeg / yt-dlp / QuickJS 与离线词库均可在程序的「设置」中按需下载；Vulkan GPU 加速直接使用系统显卡驱动程序，无需额外下载任何 GPU Runtime。

所有数据均以可执行文件所在目录为基准存放（绿色便携结构，备份或迁移时直接复制整个文件夹即可）：

```text
ListenFolio/
├── listenfolio.exe
├── listenfolio-vulkan.exe   # Vulkan GPU 加速工作进程
└── data/
    ├── config/              # 偏好设置
    ├── dictionaries/        # 离线词库
    ├── logs/                # 诊断日志
    ├── models/              # Whisper 模型
    ├── tools/               # FFmpeg、yt-dlp、QuickJS
    └── transcripts/         # 历史逐字稿与归档媒体
```

## 从源码构建

完整的 Windows 10/11 环境安装步骤（Rust MSVC、Visual Studio C++ Build Tools、Windows SDK、CMake、LLVM 与可选 Vulkan SDK）请参阅 [BUILDING.md](BUILDING.md)，或先运行环境依赖检查脚本：

```powershell
# 检查构建环境（纯 CPU 可加 -Mode Cpu）
powershell -ExecutionPolicy Bypass -File .\scripts\check-windows-prereqs.ps1

# 构建并运行主程序（CPU）
cargo run --release --locked
```

如需构建 Vulkan worker（需 Windows Vulkan SDK 并设置 `VULKAN_SDK`）或打包发布压缩包：

```powershell
.\scripts\build-vulkan-worker.ps1     # 输出 target\release\listenfolio-vulkan.exe
.\scripts\build-debug.ps1             # 构建附带 Vulkan worker 的 Debug 主程序
.\scripts\build-windows-package.ps1   # 打包 target\release\listenfolio-windows-x64.zip
```

Workspace 包含主程序 `listenfolio`、共享转录与协议 `crates/transcription`，以及 `crates/vulkan-worker`。

## 许可协议

本项目采用 [Apache License 2.0](../LICENSE) 许可协议。
