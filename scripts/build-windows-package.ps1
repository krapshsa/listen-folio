param(
    [string] $OutputPath
)

$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$output = if ($OutputPath) {
    $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputPath)
} else {
    Join-Path $repo 'target\release\listenfolio-windows-x64.zip'
}
if (Test-Path -LiteralPath $output) { throw "Already exists: $output" }
if ([IO.Path]::GetExtension($output) -ne '.zip') { throw 'The output path must end in .zip.' }

$target = Join-Path $repo 'target'
$release = Join-Path $target 'release'
$vulkanWorker = Join-Path $release 'listenfolio-vulkan.exe'
if (!(Test-Path -LiteralPath $vulkanWorker -PathType Leaf)) {
    throw "Missing Vulkan worker: $vulkanWorker. Run scripts/build-vulkan-worker.ps1 first."
}

$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
if (!(Test-Path -LiteralPath $vswhere -PathType Leaf)) {
    throw 'Install Visual Studio or Build Tools with the C++ desktop development workload.'
}
$installations = & $vswhere -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if ($LASTEXITCODE -ne 0) { throw 'Could not locate the Visual Studio C++ toolchain.' }
$runtimeDirectory = $installations | ForEach-Object {
    $redistRoot = Join-Path $_ 'VC\Redist\MSVC'
    if (Test-Path -LiteralPath $redistRoot -PathType Container) {
        Get-ChildItem -LiteralPath $redistRoot -Directory -ErrorAction SilentlyContinue | ForEach-Object {
            $parsed = $null
            if ([version]::TryParse($_.Name, [ref]$parsed)) {
                $x64Dir = Join-Path $_.FullName 'x64'
                if (Test-Path -LiteralPath $x64Dir -PathType Container) {
                    Get-ChildItem -LiteralPath $x64Dir -Directory -Filter 'Microsoft.VC*.CRT' -ErrorAction SilentlyContinue | ForEach-Object {
                        [PSCustomObject]@{ Version = $parsed; Directory = $_ }
                    }
                }
            }
        }
    }
} | Sort-Object Version -Descending | Select-Object -First 1 -ExpandProperty Directory
if (!$runtimeDirectory) { throw 'The x64 Visual C++ Redistributable files are missing from Visual Studio.' }
$runtimeNames = 'msvcp140.dll', 'vcruntime140.dll', 'vcruntime140_1.dll'
$runtime = @($runtimeNames | ForEach-Object {
    Get-Item -LiteralPath (Join-Path $runtimeDirectory.FullName $_)
})

cargo build --manifest-path (Join-Path $repo 'Cargo.toml') --release --locked -p listenfolio --target-dir $target
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$executable = Join-Path $release 'listenfolio.exe'
Copy-Item -LiteralPath $runtime.FullName -Destination $release -Force
$files = @($executable, $vulkanWorker) + @($runtimeNames | ForEach-Object { Join-Path $release $_ })
[void][IO.Directory]::CreateDirectory((Split-Path -Parent $output))
Compress-Archive -LiteralPath $files -DestinationPath $output
Get-FileHash -LiteralPath $output -Algorithm SHA256
