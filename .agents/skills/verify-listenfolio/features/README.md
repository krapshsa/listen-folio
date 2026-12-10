# ListenFolio verification map

This directory is the maintained source for verifying user-facing behavior in ListenFolio. Read this index before driving the app, then follow the matching feature recipe.

## Baseline preconditions

- `target/release/listenfolio.exe` and `target/release/listenfolio-vulkan.exe` are present and up to date.
- Launch an isolated instance with `control-listenfolio.ps1 launch -Seed -Locale en -Theme light` (sets `data/config/auto-update-check` to `false` and seeds `Sample Lecture` inside a disposable `%TEMP%\listenfolio-verify-<id>\` directory).
- Run `control-listenfolio.ps1 doctor -Session $sess` and require `"healthy": true`, `"log_errors": []`, and `"window_title": "ListenFolio"`.
- Store all screenshots and JSON state captures in a proof directory outside `$RunDir`.
- Never drive a ListenFolio window that was not created by the current verification run.

## Driving conventions

- Start each recipe from the baseline state unless its preconditions say otherwise.
- Prefer named targets (`-Target <name>`) over raw logical coordinates; use `-X`/`-Y` only when a sub-control has no named target yet.
- Treat commands as literal PowerShell 5.1 invocations (`powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl ...`).
- Inspect captured PNG screenshots visually (`read_file`) in addition to reading JSON metrics.
- Always run `control-listenfolio.ps1 cleanup -Session $sess` in a `finally` block; verify proof files survive cleanup.

## Proof and skip reporting

- Capture both the action and the resulting state (before/after screenshots + `state` JSON).
- UI mutation proofs must check persisted files in `data/config/` or `data/transcripts/` alongside the rendered window.
- CLI worker proofs (`vulkan-probe`) must record command, stdout, stderr, and exit code.
- If a precondition is missing (for example, Whisper models, FFmpeg/yt-dlp, offline dictionaries, or network access in an offline sandbox), report the exact unmet precondition and mark that sub-feature unverified rather than weakening the check.
- Never report a skipped entry point as verified through another entry point.

## Feature entry contract

Each feature file starts with an H1 title and one paragraph describing user-visible behavior, followed by exactly four H2 sections in this order:

1. `Sub-features` — short IDs with one line per behavior.
2. `How to get to it (user POV)` — every user entry point.
3. `Driving it with control-listenfolio.ps1` — starts with `Preconditions:` and pairs each user action with an exact command and observable result.
4. `Gotchas` — traps that can waste or invalidate a run.

## Features

- [Settings and preferences](./settings-and-preferences.md) covers theme toggling, Settings modal navigation, interface language switching, radial menu style, and config persistence.
- [History and transcript reading](./history-and-transcript.md) covers opening a transcript from the sidebar, transcript layout, vocabulary drawer, Anki export modal, and diagnostic log panel.
- [Vulkan GPU acceleration](./vulkan-gpu-worker.md) covers `listenfolio-vulkan.exe --probe`, sidebar acceleration status, and the GPU acceleration settings tab.
- [Portable isolation and diagnostics](./portable-isolation-and-logs.md) covers portable `data/` directory isolation, UTF-8 diagnostic log creation, and clean startup without errors.
