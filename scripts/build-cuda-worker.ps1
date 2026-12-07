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
    Join-Path $repo 'target\release\listenfolio-cuda.exe'
}
if ([IO.Path]::GetExtension($output) -ne '.exe') { throw 'The output path must end in .exe.' }
if (-not $env:CUDA_PATH -or -not (Test-Path -LiteralPath (Join-Path $env:CUDA_PATH 'bin\nvcc.exe'))) {
    throw 'Set CUDA_PATH to the x64 CUDA Toolkit 12.9 Update 1 before building.'
}

$toolkit = Get-Content -LiteralPath (Join-Path $env:CUDA_PATH 'version.json') -Raw | ConvertFrom-Json
# Keep the worker paired with the runtime archives pinned by the installer.
if ($toolkit.cuda.version -ne '12.9.1') {
    throw 'The installer downloads CUDA 12.9 Update 1 runtime libraries. Build with the same toolkit.'
}
$target = Join-Path $repo 'target\cuda-worker'
$kernelConfig = (Join-Path $repo 'scripts\cuda\release-kernels.cmake') -replace '\\', '/'
if (!(Test-Path -LiteralPath $kernelConfig -PathType Leaf)) {
    throw "CUDA kernel configuration is missing: $kernelConfig"
}

$buildEnv = [ordered]@{
    # Keep the worker's host-side operations compatible with AVX2 CPUs.
    'GGML_NATIVE'                       = 'OFF'
    'GGML_AVX2'                         = 'ON'
    'GGML_CUDA_FA'                      = 'OFF'
    'GGML_CUDA_FORCE_CUBLAS'            = 'ON'
    'GGML_CUDA_COMPRESSION_MODE'        = 'speed'
    'CMAKE_PROJECT_whisper.cpp_INCLUDE' = $kernelConfig
}
if (-not $env:NVCC_PREPEND_FLAGS) {
    $buildEnv['NVCC_PREPEND_FLAGS'] = '--threads 2'
}

$previousEnv = @{}
foreach ($name in $buildEnv.Keys) {
    $previousEnv[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
    [Environment]::SetEnvironmentVariable($name, $buildEnv[$name], 'Process')
}

$logging = @()
if ($VerboseBuild) { $logging += '-vv' }
try {
    cargo build --manifest-path (Join-Path $repo 'Cargo.toml') --locked --release -p listenfolio-cuda --features cuda --target x86_64-pc-windows-msvc --target-dir $target -j $jobs @logging
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
} finally {
    foreach ($name in $previousEnv.Keys) {
        [Environment]::SetEnvironmentVariable($name, $previousEnv[$name], 'Process')
    }
}

$worker = Get-Item -LiteralPath (Join-Path $target 'x86_64-pc-windows-msvc\release\listenfolio-cuda.exe')
[void][IO.Directory]::CreateDirectory((Split-Path -Parent $output))
Copy-Item -LiteralPath $worker.FullName -Destination $output -Force
Get-FileHash -LiteralPath $output -Algorithm SHA256
