# Building ListenFolio on Windows

This guide covers setting up a clean Windows 10/11 (x64) machine to build ListenFolio from source and package the portable release ZIP.

## 1. Check Current Prerequisites

Run the deterministic prerequisite checker first. It performs read-only checks and exits `0` when the environment is ready for the requested mode (or `1` with actionable fixes):

```powershell
# Check everything (build + release packaging)
powershell -ExecutionPolicy Bypass -File .\scripts\check-windows-prereqs.ps1

# Check only core build prerequisites
powershell -ExecutionPolicy Bypass -File .\scripts\check-windows-prereqs.ps1 -Mode Core

# Machine-readable JSON output (useful for automation / agents)
powershell -ExecutionPolicy Bypass -File .\scripts\check-windows-prereqs.ps1 -Json
```

## 2. Prerequisites Summary

| Dependency | Scope | Version / Requirement | Why It Is Needed |
| --- | --- | --- | --- |
| Windows | Core | Windows 10/11 x64 (`AMD64`) | Target desktop platform |
| Git | Core | Any recent release in `PATH` | Repository checkout |
| Rust (MSVC) | Core | Stable `>= 1.85.0` (`x86_64-pc-windows-msvc`) | Workspace uses Rust `edition = "2024"`, `resolver = "3"` |
| Visual Studio / Build Tools (C++) | Core | MSVC x64 C++ tools (`Microsoft.VisualStudio.Component.VC.Tools.x86.x64`) | MSVC linker and bundled `rusqlite` compilation |
| Windows 10/11 SDK | Core | Includes `x64\rc.exe` and `x64\fxc.exe` | `embed-resource` app icon (`build.rs`) and GPUI D3D11 shaders |
| VC++ x64 Redistributable | Package | `msvcp140.dll`, `vcruntime140.dll`, `vcruntime140_1.dll` under VS `VC\Redist\MSVC` | Bundled into the portable ZIP by `scripts/build-windows-package.ps1` |

> Note: Speech transcription uses the on-demand CrispASR runtime and Cohere Transcribe 2.0 GGUF models downloaded inside the app, so building ListenFolio from source does **not** require CMake, LLVM/libclang, or the Vulkan SDK.

## 3. Fresh Windows Setup

### 3.1 Core Toolchain (via `winget`)

```powershell
winget install --id Git.Git --exact --accept-package-agreements --accept-source-agreements
winget install --id Rustlang.Rustup --exact --accept-package-agreements --accept-source-agreements
winget install --id Microsoft.VisualStudio.2022.BuildTools --exact --accept-package-agreements --accept-source-agreements --override "--quiet --wait --norestart --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
```

### 3.2 Configure Rust and Verify

Open a **new** PowerShell window so `PATH` picks up the newly installed tools:

```powershell
rustup default stable-x86_64-pc-windows-msvc
rustup update stable
powershell -ExecutionPolicy Bypass -File .\scripts\check-windows-prereqs.ps1
```

Confirm the script prints `Result: READY for Mode 'All'.` and exits `0`.

## 4. Build Commands

### Release Build

```powershell
cargo build --release --locked -p listenfolio
# Run: .\target\release\listenfolio.exe
```

### Portable Release ZIP & Verification

```powershell
# Outputs target\release\listenfolio-windows-x64.zip
.\scripts\build-windows-package.ps1

# Verifies archive contents, binary signatures, and privacy (no local user paths)
.\scripts\verify-windows-packages.ps1
```

Local builds disable automatic GitHub Releases updates by default; pass `-OfficialRelease` to `scripts/build-windows-package.ps1` only when packaging official release builds.
