param(
    [string] $OutputPath,
    [switch] $VerboseBuild
)

$ErrorActionPreference = 'Stop'
$jobs = [Math]::Max(1, [Math]::Min(6, [int][Math]::Floor([Environment]::ProcessorCount / 2)))
$repo = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$output = if ($OutputPath) {
    $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputPath)
} else {
    Join-Path $repo 'target\release\listenfolio-vulkan.exe'
}
if ([IO.Path]::GetExtension($output) -ne '.exe') { throw 'The output path must end in .exe.' }

if (-not $env:VULKAN_SDK -or -not (Test-Path -LiteralPath (Join-Path $env:VULKAN_SDK 'Bin\glslc.exe'))) {
    throw 'Set VULKAN_SDK to a Windows Vulkan SDK installation (with Bin\glslc.exe and Lib\vulkan-1.lib) before building.'
}
if (-not (Test-Path -LiteralPath (Join-Path $env:VULKAN_SDK 'Lib\vulkan-1.lib'))) {
    throw "Vulkan import library is missing under $env:VULKAN_SDK\Lib\vulkan-1.lib."
}

$target = Join-Path $repo 'target\vk'
$cmakeConfig = (Join-Path $repo 'scripts\vulkan\release-config.cmake') -replace '\\', '/'
if (!(Test-Path -LiteralPath $cmakeConfig -PathType Leaf)) {
    throw "Vulkan CMake configuration is missing: $cmakeConfig"
}

$buildEnv = [ordered]@{
    # Keep host-side operations compatible with AVX2 CPUs.
    'GGML_NATIVE'                       = 'OFF'
    'GGML_AVX2'                         = 'ON'
    'CMAKE_PROJECT_whisper.cpp_INCLUDE' = $cmakeConfig
    'PATH'                              = "$(Join-Path $env:VULKAN_SDK 'Bin');$env:PATH"
}

$previousEnv = @{}
foreach ($name in $buildEnv.Keys) {
    $previousEnv[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
    [Environment]::SetEnvironmentVariable($name, $buildEnv[$name], 'Process')
}

$logging = @()
if ($VerboseBuild) { $logging += '-vv' }
try {
    cargo build --manifest-path (Join-Path $repo 'Cargo.toml') --locked --release -p listenfolio-vulkan --features vulkan --target x86_64-pc-windows-msvc --target-dir $target -j $jobs @logging
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
} finally {
    foreach ($name in $previousEnv.Keys) {
        [Environment]::SetEnvironmentVariable($name, $previousEnv[$name], 'Process')
    }
}

$worker = Get-Item -LiteralPath (Join-Path $target 'x86_64-pc-windows-msvc\release\listenfolio-vulkan.exe')
[void][IO.Directory]::CreateDirectory((Split-Path -Parent $output))
Copy-Item -LiteralPath $worker.FullName -Destination $output -Force
Get-FileHash -LiteralPath $output -Algorithm SHA256
