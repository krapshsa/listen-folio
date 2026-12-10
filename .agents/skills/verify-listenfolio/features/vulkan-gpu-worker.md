# Vulkan GPU acceleration

Vulkan GPU acceleration probes the bundled `listenfolio-vulkan.exe` worker at startup, displays readiness in the sidebar status badge, and exposes GPU hardware details in Settings → GPU acceleration.

## Sub-features

- `vulkan-cli-probe` runs `listenfolio-vulkan.exe --probe` and reports protocol version `listenfolio-vulkan/2` plus the detected Vulkan device name.
- `sidebar-accel-badge` shows `Vulkan` in ready tone once startup probing completes.
- `settings-accel-tab` opens the GPU acceleration settings pane showing the active device card.

## How to get to it (user POV)

- Inspect the `Accel` status badge (`Vulkan`) in the bottom-left sidebar footer.
- Click `Accel` in the sidebar footer, or open Settings (`≡`) and click `GPU acceleration`.
- Developers/scripts can also invoke `listenfolio-vulkan.exe --probe` directly from the directory containing the app executable.

## Driving it with control-listenfolio.ps1

Preconditions:

- Baseline session launched with `listenfolio-vulkan.exe` copied next to `listenfolio.exe`, and `doctor` reports `"healthy": true`.
- Host Windows machine has `vulkan-1.dll` installed in System32 and a Vulkan-capable GPU driver.

- **Run direct worker probe.** Run `powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl vulkan-probe -Session $sess`. Exit code is `0`, `stdout[0]` is `listenfolio-vulkan/2`, and `stdout[1]` names the detected GPU (for example `NVIDIA GeForce RTX 4080`).
- **Verify startup log recorded GPU readiness.** Run `powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl state -Session $sess`. `log_tail` includes `listenfolio-vulkan/2` and GPU ready confirmation with zero `[ERROR]` lines.
- **Open GPU acceleration settings pane.** Run `powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl click -Session $sess -Target transcription-acceleration -WaitMs 400` then `powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl screenshot -Session $sess -Out "$proof\01-gpu-settings.png"`. Settings opens directly to `GPU acceleration` showing the Vulkan device status.
- **Close Settings.** Run `powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl keys -Session $sess -Keys Escape -WaitMs 300`.

## Gotchas

- `listenfolio-vulkan.exe --probe` prints Vulkan device enumeration diagnostics to `stderr` while writing the protocol version and device name to `stdout`. Do not treat non-empty `stderr` as failure; check exit code `0` and `stdout`.
- If a machine lacks a Vulkan driver or `listenfolio-vulkan.exe` was omitted from `target/release/`, `vulkan_ready` reports `false` and the app falls back to CPU transcription — report that precondition rather than treating Vulkan as verified.
- Full GPU Whisper transcription requires a downloaded `ggml-*.bin` Whisper model under `data/models/`, which is intentionally absent from a fresh empty staging directory.
