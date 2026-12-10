# Portable isolation and diagnostics

ListenFolio stores all configuration, logs, models, tools, dictionaries, and transcripts in `data/` next to `listenfolio.exe`, allowing isolated verification runs with complete UTF-8 diagnostic logs and zero side effects on `target/release/data/`.

## Sub-features

- `portable-data-layout` creates `data/logs/` and `data/config/` inside the staging directory next to the launched executable.
- `diagnostic-log-init` writes a timestamped UTF-8 log (`listenfolio-<ms>-<pid>.log`) containing version, platform, PID, Direct3D renderer, and hardware detection.
- `repo-non-pollution` leaves `target/release/data/` untouched during isolated verification runs.

## How to get to it (user POV)

- Extract or copy `listenfolio.exe` (and `listenfolio-vulkan.exe`) to any writable folder and launch it.
- Click `Diagnostic log` in the sidebar footer to inspect live session logs, or open `data/logs/listenfolio-*.log`.

## Driving it with control-listenfolio.ps1

Preconditions:

- `target/release/listenfolio.exe` exists.
- Record whether `target/release/data/logs` exists and its latest timestamp before launch.

- **Launch fresh unseeded instance.** Run `$launch = powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl launch -Locale en -Theme light | ConvertFrom-Json` and `$sess = $launch.session_file`. Launch succeeds from an empty `data/` directory (except verification scaffolding `auto-update-check`, `locale`, `theme`).
- **Verify health and log.** Run `powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl doctor -Session $sess`. Returns `"healthy": true`, `"log_exists": true`, `"log_errors": []`.
- **Inspect disk state and log tail.** Run `powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl state -Session $sess`. `run_dir` is under `%TEMP%\listenfolio-verify-*`, `transcripts` is empty, and `log_tail` contains valid UTF-8 startup records.
- **Open diagnostic log panel in UI.** Run `powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl click -Session $sess -Target terminal-toggle -WaitMs 400` then `powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl screenshot -Session $sess -Out "$proof\01-portable-log.png"`. Inline diagnostic panel renders the same session entries.
- **Clean up and confirm isolation.** Run `powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl cleanup -Session $sess`. Output reports `"killed": true` and `"removed_dir": true`, proof screenshot remains at `$proof\01-portable-log.png`, and `target/release/data/` is unchanged.

## Gotchas

- Windows PowerShell 5.1 defaults `Get-Content` to the system ANSI code page; always pass `-Encoding UTF8` when reading `data/logs/listenfolio-*.log` directly so Traditional Chinese log lines do not turn into mojibake.
- If `auto-update-check` is not set to `false` in an offline sandbox, startup logs one `[WARN]` DNS resolution failure for `api.github.com` (not an `[ERROR]`). `control-listenfolio.ps1 launch` disables auto-update checks as verification scaffolding so logs stay clean.
