param(
    [string] $VulkanWorker
)

$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$target = Join-Path $repo 'target'
$workerName = 'listenfolio-vulkan.exe'

if (!$VulkanWorker) {
    $VulkanWorker = @(
        Join-Path $target "release\$workerName"
        Join-Path $target "vk\x86_64-pc-windows-msvc\release\$workerName"
    ) | Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } | Select-Object -First 1
}
if (!$VulkanWorker) {
    throw "Vulkan worker missing. Run scripts/build-vulkan-worker.ps1 or pass -VulkanWorker."
}
$worker = Get-Item -LiteralPath $VulkanWorker
if ($worker.PSIsContainer) {
    throw "Expected a Vulkan worker executable: $VulkanWorker"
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
