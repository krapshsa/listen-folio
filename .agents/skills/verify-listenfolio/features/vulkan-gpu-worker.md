# Vulkan GPU acceleration

Vulkan GPU acceleration automatically detects a discrete Vulkan-capable GPU and `System32\vulkan-1.dll` at startup and displays a compact compute-device badge in Settings → Setup (Speech model).

## Sub-features

- `vulkan-runtime-detection` detects discrete GPU hardware plus `System32\vulkan-1.dll` without needing a separate probe binary.
- `setup-compute-badge` shows `Vulkan · <GPU name>` in ready tone on discrete-GPU systems, or `CPU` on iGPU/CPU-only systems.

## How to get to it (user POV)

- Click `Setup` in the bottom-left sidebar footer, or open Settings (`≡`) and click `Setup`, then check the compute badge beside the `Speech model` heading.

## Driving it with control-listenfolio.ps1

Preconditions:

- Baseline session launched from `target/release/listenfolio.exe`, and `doctor` reports `"healthy": true`.
- Host Windows machine has a discrete GPU and `vulkan-1.dll` installed in System32.

- **Verify host Vulkan runtime in doctor.** Run `powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl doctor -Session $sess`. Reports `"healthy": true` and `"vulkan_runtime_installed": true`.
- **Verify startup log recorded hardware detection.** Run `powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl state -Session $sess`. `log_tail` contains valid startup records with zero `[ERROR]` lines.
- **Open Setup settings pane.** Run `powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl click -Session $sess -Target environment-check -WaitMs 400` then `powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl screenshot -Session $sess -Out "$proof\01-setup-vulkan.png"`. Settings opens directly to `Setup`, showing the `Vulkan · <GPU>` badge beside `Speech model`.
- **Close Settings.** Run `powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl keys -Session $sess -Keys Escape -WaitMs 300`.

## Gotchas

- Integrated GPUs intentionally use the CPU Transcribe 2.0 engine (`CrispASR` CPU runtime) because discrete-only Vulkan is faster on desktop CPUs; on iGPU-only machines, the badge shows `CPU` cleanly without an error tone.
- Full GPU Transcribe 2.0 transcription requires a downloaded `cohere-transcribe-2*.gguf` model and the CrispASR Vulkan engine bundle under `data/models/transcribe2/`, which are intentionally absent from a fresh empty staging directory.
