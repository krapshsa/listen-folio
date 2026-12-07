# ListenFolio

[English](../README.md) | [繁體中文](README.zh-TW.md) | 简体中文 | [日本語](README.ja.md)

Windows 桌面学习工具，使用 Rust 与 GPUI 构建。将音频或视频转为可同步播放、查词典、编辑并导出笔记与 Anki 卡片的逐字稿。

## 功能

- **导入来源**：本地 MP3 / MP4 / M4A、MP3 直链网址，以及 YouTube / X 视频（支持原文字幕对齐）
- **离线转录**：内置 Whisper（`small` / `large-v3-turbo` / `large-v3`），支持 NVIDIA CUDA GPU 加速
- **阅读与复习**：音视频同步播放、点击单词跳转、轮盘菜单（查词典、创建单词卡、编辑、复制）
- **离线词库**：按需下载 Open English WordNet、ECDICT（繁／简）、EJDict-hand
- **导出**：TXT、SRT 字幕，以及单份或批量 Anki `.apkg`
- **界面语言**：English、繁體中文、简体中文、日本語

## 使用方式

从 GitHub Releases 下载 `listenfolio-windows-x64.zip`，解压到有写入权限的文件夹后运行 `listenfolio.exe`。

Whisper 模型、FFmpeg / yt-dlp / QuickJS、离线词库与 NVIDIA CUDA 12.9.1 Runtime 均可在程序的「设置」中按需下载，无需手动安装系统依赖。

所有数据均以可执行文件所在目录为基准存放（绿色便携结构，备份或迁移时直接复制整个文件夹即可）：

```text
ListenFolio/
├── listenfolio.exe
├── listenfolio-cuda.exe     # CUDA 加速工作进程
├── cuda/12.9.1/             # NVIDIA CUDA Runtime（按需下载）
└── data/
    ├── config/              # 偏好设置
    ├── dictionaries/        # 离线词库
    ├── logs/                # 诊断日志
    ├── models/              # Whisper 模型
    ├── tools/               # FFmpeg、yt-dlp、QuickJS
    └── transcripts/         # 历史逐字稿与归档媒体
```

## 从源码构建

环境要求：Windows 10/11、Rust stable（MSVC）、Visual Studio C++ 桌面开发工具、CMake、LLVM（`winget install --id LLVM.LLVM --exact`）。

```powershell
# 运行主程序（CPU）
$env:LIBCLANG_PATH = 'C:\Program Files\LLVM\bin'
cargo run --release
```

如需构建 CUDA worker（需 CUDA Toolkit 12.9.1 并设置 `CUDA_PATH`）或打包发布压缩包：

```powershell
.\scripts\build-cuda-worker.ps1       # 输出 target\release\listenfolio-cuda.exe
.\scripts\build-debug.ps1             # 构建附带 CUDA worker 的 Debug 主程序
.\scripts\build-windows-package.ps1   # 打包 target\release\listenfolio-windows-x64.zip
```

Workspace 包含主程序 `listenfolio`、共享转录与协议 `crates/transcription`，以及 `crates/cuda-worker`。

## 许可协议与代码签名

本项目采用 [Apache License 2.0](../LICENSE) 许可协议。

Windows 发布版的免费代码签名由 [SignPath.io](https://signpath.io/) 提供，证书由 [SignPath Foundation](https://signpath.org/) 签发，详见 [Code Signing Policy](CODE_SIGNING_POLICY.md)。
