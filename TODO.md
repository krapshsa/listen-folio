# TODO

Active technical debt and upstream workarounds that cannot be resolved yet.
Keep entries self-contained for future maintainers/agents and delete an entry once resolved (`git log` preserves history).

## Waiting on Upstream

### Remove `whisper.cpp` DTW short-window build patch
- **Context**: `whisper-rs 0.16.0` / `whisper-rs-sys 0.15.0` bundles `whisper.cpp 1.8.3`, where `median_filter()` aborts with `WHISPER_ASSERT(filter_width < a->ne[2])` (`0xc0000409` on Windows) whenever a decoded window has `n_frames < 16` (`a->ne[2] = n_frames / 2 <= 7`). Because `listenfolio-vulkan.exe` runs out-of-process, that abort caused GPU transcription to fail and fall back to CPU (and could abort the main app on CPU).
- **Upstream status**: Fixed on `ggml-org/whisper.cpp` `master` in PR #4170 (`868e555`, merged 2026-11-25, after `v1.9.6`; not present in `v1.9.5` or `v1.9.6`). `whisper-rs` on crates.io has not updated past `whisper.cpp 1.8.3` yet; reference upgrade PR: `https://codeberg.org/tazz4843/whisper-rs/pulls/284`.
- **Trigger**: `whisper.cpp` releases a tag containing `868e555` (expected `v1.9.7+`), and either `whisper-rs` publishes an updated crate or we switch to a pinned fork.
- **Verification before removing**:
  1. Check whether the new `whisper.cpp` also guards `n_frames < 4` (`a->ne[2] < 2`, where `ggml_n_dims(a) == 3` and `dtw_and_backtrace`'s `ggml_n_dims(x) == 2` fail); if not, keep only the `n_frames >= 4` guard.
  2. Transcribe a 110ms–140ms speech clip (cut from `test.mp3`) with `listenfolio-vulkan.exe` (`ggml-large-v3.bin`, `BeamSearch { beam_size: 3 }`) and confirm exit code `0` with valid JSON output.
- **Files to clean up**:
  - `scripts/whisper/dtw-short-window-fix.cmake`
  - `.cargo/config.toml` (remove `CMAKE_PROJECT_whisper.cpp_INCLUDE` if no other entries remain)
  - `scripts/vulkan/release-config.cmake` (remove the `include(.../dtw-short-window-fix.cmake)` line; keep `CMAKE_CONFIGURATION_TYPES` unless `whisper-rs-sys` stops emitting unused config dirs)
  - `.github/workflows/windows-packages.yml` (remove `'scripts/whisper/**'` from the Vulkan worker cache key)
  - `AGENTS.md` (remove the `TODO.md` pointer if `TODO.md` becomes empty and is removed)
