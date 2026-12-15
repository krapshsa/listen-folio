# Vulkan GPU acceleration

Vulkan GPU acceleration detects a discrete Vulkan-capable GPU and `System32\vulkan-1.dll` at startup, displays readiness in the sidebar status badge, and exposes GPU hardware details in Settings → GPU acceleration.

## Sub-features

- `vulkan-runtime-detection` detects discrete GPU hardware plus `System32\vulkan-1.dll` without needing a separate probe binary.
- `sidebar-accel-badge` shows `Vulkan` in ready tone when discrete GPU + `vulkan-1.dll` are available.
- `settings-accel-tab` opens the GPU acceleration settings pane showing the active device card.

## How to get to it (user POV)

- Inspect the `Accel` status badge (`Vulkan`) in the bottom-left sidebar footer.
- Click `Accel` in the sidebar footer, or open Settings (`≡`) and click `GPU acceleration`.

## Driving it with control-listenfolio.ps1

Preconditions:

- Baseline session launched from `target/release/listenfolio.exe`, and `doctor` reports `"healthy": true`.
- Host Windows machine has a discrete GPU and `vulkan-1.dll` installed in System32.

- **Verify host Vulkan runtime in doctor.** Run `powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl doctor -Session $sess`. Reports `"healthy": true` and `"vulkan_runtime_installed": true`.
- **Verify startup log recorded hardware detection.** Run `powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl state -Session $sess`. `log_tail` contains valid startup records with zero `[ERROR]` lines.
- **Open GPU acceleration settings pane.** Run `powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl click -Session $sess -Target transcription-acceleration -WaitMs 400` then `powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl screenshot -Session $sess -Out "$proof\01-gpu-settings.png"`. Settings opens directly to `GPU acceleration` showing the detected discrete GPU and Vulkan enabled status.
- **Close Settings.** Run `powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl keys -Session $sess -Keys Escape -WaitMs 300`.

## Gotchas

- Integrated GPUs intentionally use the CPU Transcribe 2.0 engine (`CrispASR` CPU runtime) because discrete-only Vulkan is faster on desktop CPUs; on iGPU-only machines, `GPU acceleration` shows CPU mode rather than Vulkan.
- Full GPU Transcribe 2.0 transcription requires a downloaded `cohere-transcribe-2*.gguf` model and the CrispASR Vulkan engine bundle under `data/models/transcribe2/`, which are intentionally absent from a fresh empty staging directory.
