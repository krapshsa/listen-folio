param(
    [string] $CudaWorker
)

$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$target = Join-Path $repo 'target'
$workerName = 'listenfolio-cuda.exe'

if (!$CudaWorker) {
    $CudaWorker = @(
        Join-Path $target "release\$workerName"
        Join-Path $target "cuda-worker\x86_64-pc-windows-msvc\release\$workerName"
    ) | Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } | Select-Object -First 1
}
if (!$CudaWorker) {
    throw "CUDA worker missing. Run scripts/build-cuda-worker.ps1 or pass -CudaWorker."
}
$worker = Get-Item -LiteralPath $CudaWorker
if ($worker.PSIsContainer) {
    throw "Expected a CUDA worker executable: $CudaWorker"
}

cargo build --manifest-path (Join-Path $repo 'Cargo.toml') --locked -p listenfolio --target-dir $target
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$debugDir = Join-Path $target 'debug'
$destination = Join-Path $debugDir $workerName
$sha256 = (Get-FileHash -LiteralPath $worker.FullName -Algorithm SHA256).Hash
if ($worker.FullName -ne $destination -and
    (!(Test-Path -LiteralPath $destination -PathType Leaf) -or
     (Get-FileHash -LiteralPath $destination -Algorithm SHA256).Hash -ne $sha256)) {
    Copy-Item -LiteralPath $worker.FullName -Destination $destination -Force
}
Write-Output (Join-Path $debugDir 'listenfolio.exe')
