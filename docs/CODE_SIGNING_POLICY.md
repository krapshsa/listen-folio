# Code Signing Policy

Free code signing provided by [SignPath.io](https://signpath.io/), certificate by [SignPath Foundation](https://signpath.org/).

## Scope

This policy applies to official Windows release binaries of ListenFolio (`listenfolio.exe` and `listenfolio-cuda.exe`) published through GitHub Releases at [github.com/krapshsa/listen-folio](https://github.com/krapshsa/listen-folio).

## Build and Signing Process

- All signed release binaries are built directly from the public GitHub repository using GitHub Actions on GitHub-hosted runners.
- Local developer builds are never signed with the release code signing certificate.
- Release signing requests submitted to SignPath require explicit approval from a designated Approver before the signed artifacts are published.

## Team Roles

All project members listed below have multi-factor authentication (MFA) enabled on both GitHub and SignPath.

- **Committers / Authors**: [@krapshsa](https://github.com/krapshsa)
- **Reviewers**: [@krapshsa](https://github.com/krapshsa)
- **Approvers**: [@krapshsa](https://github.com/krapshsa)

## Privacy Policy

This program will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it.

ListenFolio is an offline-first desktop application with no telemetry or background analytics. Network requests occur only when explicitly triggered by the user:

- Importing audio or video from a user-supplied URL (direct MP3 URL, YouTube, or X).
- Downloading optional Whisper models, FFmpeg / yt-dlp / QuickJS tools, offline dictionaries, or the NVIDIA CUDA runtime from **Settings**.
- Opening an external online dictionary link clicked by the user.
