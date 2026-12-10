---
name: verify-listenfolio
description: "Drive and verify the real ListenFolio Windows GPUI desktop app and bundled listenfolio-vulkan.exe worker in an isolated portable staging directory. Use when proving UI, theme, settings, transcript reading, vocabulary drawer, diagnostic log, or Vulkan GPU probe behavior end to end."
---

# Verify ListenFolio

Drive the real `listenfolio.exe` Windows desktop executable (and bundled `listenfolio-vulkan.exe` worker) inside a disposable portable directory so verification never reads or mutates `target/release/data/` or any running user instance.

Read [features/README.md](./features/README.md) before driving a feature. Each feature file lists exact user entry points, commands, observable states, and gotchas.

## Helpers

All commands run through the repository helper:

```powershell
$ctrl = ".agents\skills\verify-listenfolio\scripts\control-listenfolio.ps1"
powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl <action> [options...]
```

Supported actions: `launch`, `doctor`, `click`, `keys`, `screenshot`, `state`, `vulkan-probe`, `cleanup`.

## Launch

ListenFolio resolves its `data/` directory relative to `std::env::current_exe()` (`src/app_dirs.rs`). Launching from a disposable staging directory gives full filesystem isolation, so two verification runs never collide.

Prerequisites: `target/release/listenfolio.exe` and `target/release/listenfolio-vulkan.exe` must exist. If source changed, rebuild first per `AGENTS.md` (`cargo build --release --locked -p listenfolio`, keeping `listenfolio-vulkan.exe` beside `listenfolio.exe`).

```powershell
$launch = powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl launch -Seed -Locale en -Theme light | ConvertFrom-Json
$sess = $launch.session_file
```

- Copies `target/release/listenfolio.exe` and `target/release/listenfolio-vulkan.exe` into `%TEMP%\listenfolio-verify-<id>\` (or `-RunDir <path>`).
- Writes `data/config/auto-update-check` = `false` (verification scaffolding to prevent outbound GitHub API noise) plus optional `-Locale` (`en`, `zh-Hant`, `zh-Hans`, `ja`) and `-Theme` (`light`, `dark`).
- With `-Seed`, creates `data/transcripts/Sample Lecture/` containing `audio.mp3` (copied from repo `test.mp3`), `metadata.json`, `transcript.json` (2 segments, 11 words, 1 low-confidence review word), and `vocabulary.json` (1 saved card for `audio`).
- Ready when BOTH the visible top-level Win32 window titled `ListenFolio` exists AND `data/logs/listenfolio-*-<pid>.log` has recorded Direct3D/app initialization.
- Writes `session.json` inside `$RunDir` with `pid`, `hwnd`, `run_dir`, `exe_path`, `exe_sha256`, and `log_path`.

Never drive an existing ListenFolio window that was not launched by this verification run.

## Doctor

Run before driving any feature and whenever anything looks off:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl doctor -Session $sess
```

Checks (read-only):
1. `pid` is alive and its `MainModule.FileName` matches `session.json`'s `exe_path`.
2. `hwnd` is a valid visible window titled `ListenFolio` and reports logical/physical client metrics and DPI scale.
3. The session log exists and has zero `[ERROR]` or panic entries.
4. The staged `listenfolio-vulkan.exe --probe` exits `0` and prints `listenfolio-vulkan/2`.

Exits `0` with `"healthy": true` when ready to drive; exits `1` otherwise.

## Drive

ListenFolio renders directly via GPUI/Direct3D without native Win32 child controls (UI Automation sees only the top-level HWND). `control-listenfolio.ps1` delivers DPI-scaled `WM_MOUSEMOVE` / `WM_LBUTTONDOWN` / `WM_LBUTTONUP` / `WM_RBUTTONDOWN` / `WM_KEYDOWN` / `WM_KEYUP` messages directly to the owned `hwnd` without stealing the user's physical mouse cursor.

Named targets (resolved from live logical window dimensions and layout constants in `src/app/ui.rs`, `src/app/ui/sidebar.rs`, and `src/app/ui/settings.rs`):

- Toolbar: `toggle-theme`, `toggle-vocabulary`, `open-settings`
- Sidebar: `new-task`, `history-first`, `environment-check`, `transcription-acceleration`, `terminal-toggle`
- Settings modal: `settings-close`, `settings-tab-general`, `settings-tab-dictionary`, `settings-tab-anki`, `settings-tab-environment`, `settings-tab-acceleration`
- General settings controls: `settings-language-en`, `settings-language-zh-Hant`, `settings-language-zh-Hans`, `settings-language-ja`, `settings-radial-labeled`, `settings-radial-compact`
- Vocabulary drawer: `vocabulary-export-anki`

Example commands:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl click -Session $sess -Target toggle-theme -WaitMs 500
powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl click -Session $sess -Target open-settings -WaitMs 400
powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl keys -Session $sess -Keys Escape -WaitMs 400
powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl click -Session $sess -X 100 -Y 128 -WaitMs 700
```

## Evidence

Store proof artifacts OUTSIDE `$RunDir` (for example in `$env:TEMP\listenfolio-proof-<run-id>\` or the agent's scratch directory) so `cleanup` never deletes them.

Proof commands:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl screenshot -Session $sess -Out "$proof\step.png"
powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl state -Session $sess | Set-Content -Encoding UTF8 "$proof\state.json"
powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl vulkan-probe -Session $sess | Set-Content -Encoding UTF8 "$proof\vulkan-probe.json"
```

Proof standards:
- Exercise the real UI click/key path, not direct file edits, for every behavior under test.
- Capture BEFORE and AFTER screenshots (and inspect the PNG visually with `read_file`, plus check `sample_rgb` / `sample_luma` to rule out blank frames).
- Verify persisted disk side effects (`data/config/theme`, `data/config/locale`, `data/config/radial-menu`, `data/transcripts/...`) via `state` alongside visual screenshots.
- When verifying persistence across restarts, close the session and relaunch with `-RunDir` pointing at the same `data/` (without `-Theme`/`-Locale` overrides) or inspect the persisted config files before teardown.
- Confirm proof artifacts still exist on disk after `cleanup`.

## Cleanup

Always run cleanup — including in a `finally` block after failed runs — so no ListenFolio process or staging folder is stranded:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl cleanup -Session $sess
```

- Verifies `pid` still matches `exe_path` before stopping that exact PID (never kills by process name).
- Removes `$RunDir` (staged executables, disposable `data/`, `session.json`).
- Never touches proof artifacts stored outside `$RunDir`.
