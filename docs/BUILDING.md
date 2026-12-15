# Building ListenFolio on Windows

This guide covers setting up a clean Windows 10/11 (x64) machine to build ListenFolio from source, including the optional Vulkan GPU worker (`listenfolio-vulkan.exe`) and portable release ZIP.

## 1. Check Current Prerequisites

Run the deterministic prerequisite checker first. It performs read-only checks and exits `0` when the environment is ready for the requested mode (or `1` with actionable fixes):

```powershell
# Check everything (CPU build + Vulkan worker + release packaging)
powershell -ExecutionPolicy Bypass -File .\scripts\check-windows-prereqs.ps1

# Check only a specific build scope
powershell -ExecutionPolicy Bypass -File .\scripts\check-windows-prereqs.ps1 -Mode Cpu
powershell -ExecutionPolicy Bypass -File .\scripts\check-windows-prereqs.ps1 -Mode Vulkan
powershell -ExecutionPolicy Bypass -File .\scripts\check-windows-prereqs.ps1 -Mode Package

# Machine-readable JSON output (useful for automation / agents)
powershell -ExecutionPolicy Bypass -File .\scripts\check-windows-prereqs.ps1 -Json
```

## 2. Prerequisites Summary

| Dependency | Scope | Version / Requirement | Why It Is Needed |
| --- | --- | --- | --- |
| Windows | Core | Windows 10/11 x64 (`AMD64`) | Target desktop platform |
| Git | Core | Any recent release in `PATH` | Repository checkout |
| Rust (MSVC) | Core | Stable `>= 1.85.0` (`x86_64-pc-windows-msvc`) | Workspace uses Rust `edition = "2024"`, `resolver = "3"` |
| Visual Studio / Build Tools (C++) | Core | MSVC x64 C++ tools (`Microsoft.VisualStudio.Component.VC.Tools.x86.x64`) | MSVC linker and `whisper.cpp` / `rusqlite` native compilation |
| Windows 10/11 SDK | Core | Includes `x64\rc.exe` and `x64\fxc.exe` | `embed-resource` app icon (`build.rs`) and GPUI D3D11 shaders |
| CMake | Core | `>= 3.25.0` in `PATH` | `whisper-rs-sys` CMake build and `scripts/vulkan/release-config.cmake` (`CMP0141`, `cmake_language(DEFER)`) |
| LLVM (`libclang.dll`) | Core | `LIBCLANG_PATH` or `C:\Program Files\LLVM\bin\libclang.dll` | `bindgen` inside `whisper-rs-sys` |
| Windows Vulkan SDK | Vulkan / Package | Recommended `1.4.363.1` (`com.lunarg.vulkan.core`) with `VULKAN_SDK` set | Compiles Vulkan shaders (`Bin\glslc.exe`) and links `Lib\vulkan-1.lib` |
| VC++ x64 Redistributable | Package | `msvcp140.dll`, `vcruntime140.dll`, `vcruntime140_1.dll` under VS `VC\Redist\MSVC` | Bundled into the portable ZIP by `scripts/build-windows-package.ps1` |

> **Workspace path tip**: Clone the repository into a short ASCII path (for example `C:\src\listenfolio`) to avoid CMake encoding issues and Windows `MAX_PATH` limits during `whisper.cpp` / `vulkan-shaders-gen` builds.

## 3. Fresh Windows Setup

### 3.1 Core Toolchain (via `winget`)

Run in an elevated or standard PowerShell window (elevated avoids repeated UAC prompts for Build Tools, CMake, and LLVM):

```powershell
winget install --id Git.Git --exact --accept-package-agreements --accept-source-agreements
winget install --id Rustlang.Rustup --exact --accept-package-agreements --accept-source-agreements
winget install --id Kitware.CMake --exact --accept-package-agreements --accept-source-agreements
winget install --id LLVM.LLVM --exact --accept-package-agreements --accept-source-agreements
```

Install **Visual Studio 2022 Build Tools** with the C++ desktop workload (includes MSVC x64 tools, Windows SDK with `rc.exe`/`fxc.exe`, and the x64 VC++ Redistributable):

```powershell
winget install --id Microsoft.VisualStudio.2022.BuildTools --exact --accept-package-agreements --accept-source-agreements --override "--quiet --wait --norestart --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
```

If you already have Visual Studio 2022 Community/Pro/Enterprise installed, open **Visual Studio Installer** and verify that **Desktop development with C++** is enabled (specifically MSVC x64/x86 build tools, a Windows 10/11 SDK, and C++ Redistributable `Microsoft.VisualStudio.Component.VC.Redist.14.Latest`).

### 3.2 Configure Rust and Environment Variables

Open a **new** PowerShell window so `PATH` picks up the newly installed tools, then configure Rust and (optionally) persist `LIBCLANG_PATH`:

```powershell
rustup default stable-x86_64-pc-windows-msvc
rustup update stable

# Optional when LLVM is in the default C:\Program Files\LLVM\bin path,
# required if LLVM is installed in a custom directory:
setx LIBCLANG_PATH "C:\Program Files\LLVM\bin"
```

If PowerShell blocks local `.ps1` scripts on a fresh Windows install, either run scripts via `powershell -ExecutionPolicy Bypass -File ...` or allow local scripts for your user:

```powershell
Set-ExecutionPolicy -Scope CurrentUser -ExecutionPolicy RemoteSigned
```

### 3.3 Windows Vulkan SDK (for GPU Worker & Release Packaging)

Only needed if you want to build `listenfolio-vulkan.exe` or package a release ZIP. The command below installs the exact version verified by CI ([`.github/workflows/windows-packages.yml`](../.github/workflows/windows-packages.yml)) with SHA-256 and Authenticode signature verification:

```powershell
$sdkVersion = '1.4.363.1'
$sdkRoot = "C:\VulkanSDK\$sdkVersion"
$installer = Join-Path $env:TEMP "vulkansdk-windows-X64-$sdkVersion.exe"
$url = "https://sdk.lunarg.com/sdk/download/$sdkVersion/windows/vulkansdk-windows-X64-$sdkVersion.exe"

curl.exe --fail --location --retry 3 --output $installer $url
if ($LASTEXITCODE -ne 0) { throw 'Vulkan SDK download failed.' }

$sha = (Get-FileHash -LiteralPath $installer -Algorithm SHA256).Hash
if ($sha -ne 'C02932BD9A968B22D404536108ADAACAC908C081CD6B0113F5BFEFC523DD0A6A') {
    throw "Vulkan SDK SHA-256 mismatch: $sha"
}

$sig = Get-AuthenticodeSignature -LiteralPath $installer
if ($sig.Status -ne 'Valid' -or $sig.SignerCertificate.Subject -notmatch 'CN="LunarG, Inc\."') {
    throw 'Vulkan SDK installer does not have a valid LunarG signature.'
}

$proc = Start-Process -FilePath $installer -ArgumentList '--root', $sdkRoot, '--accept-licenses', '--default-answer', '--confirm-command', 'install', 'com.lunarg.vulkan.core' -Wait -PassThru
if ($proc.ExitCode -ne 0) { throw "Vulkan SDK install failed ($($proc.ExitCode))." }
Remove-Item -LiteralPath $installer

setx VULKAN_SDK $sdkRoot
$env:VULKAN_SDK = $sdkRoot
```

### 3.4 Verify Setup

Open a **new** PowerShell window and run:

```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\check-windows-prereqs.ps1
```

Confirm the script prints `Result: READY for Mode 'All'.` and exits `0`.

## 4. Build Commands

### CPU-Only Main App

```powershell
cargo build --release --locked -p listenfolio
# Run: .\target\release\listenfolio.exe
```

### Full Local Release (Main App + Vulkan GPU Worker)

```powershell
# 1. Build the Vulkan worker -> target\release\listenfolio-vulkan.exe
.\scripts\build-vulkan-worker.ps1

# 2. Build the main app -> target\release\listenfolio.exe
cargo build --release --locked -p listenfolio
```

Keeping `target\release\listenfolio-vulkan.exe` next to `target\release\listenfolio.exe` enables Vulkan GPU transcription automatically when launching the release executable.

### Debug Build Paired with Vulkan Worker

```powershell
# Reuses target\release\listenfolio-vulkan.exe (or builds after running build-vulkan-worker.ps1)
.\scripts\build-debug.ps1
```

### Portable Release ZIP & Verification

```powershell
# Outputs target\release\listenfolio-windows-x64.zip
.\scripts\build-windows-package.ps1

# Verifies archive contents, binary signatures, privacy (no local user paths), and worker hash
.\scripts\verify-windows-packages.ps1
```

Local builds disable automatic GitHub Releases updates by default; pass `-OfficialRelease` to `scripts/build-windows-package.ps1` only when packaging official release builds.

## 5. Common Troubleshooting

- **`cmake` not found in PowerShell**: Visual Studio's bundled CMake is not added to the global `PATH`. Install standalone `Kitware.CMake` (which adds `C:\Program Files\CMake\bin` to `PATH`) and open a new terminal.
- **`bindgen` cannot find `libclang.dll`**: Install `LLVM.LLVM` and set `LIBCLANG_PATH` to the folder containing `libclang.dll` (default: `C:\Program Files\LLVM\bin`).
- **Vulkan build complains about missing `glslc.exe` or `vulkan-1.lib`**: Ensure `VULKAN_SDK` points to the versioned SDK directory (e.g. `C:\VulkanSDK\1.4.363.1`), not its parent `C:\VulkanSDK`.
- **Notes on `whisper.cpp` CMake patching**: [`.cargo/config.toml`](../.cargo/config.toml) automatically injects [`scripts/whisper/dtw-short-window-fix.cmake`](../scripts/whisper/dtw-short-window-fix.cmake) during Cargo builds; no manual step is required. See [`TODO.md`](../TODO.md) for upstream tracking.
