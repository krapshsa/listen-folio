[CmdletBinding()]
param(
    [ValidateSet('All', 'Core', 'Package')]
    [string] $Mode = 'All',
    [switch] $Json
)

$ErrorActionPreference = 'Stop'

$repo = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$minRustVersion = [version]'1.85.0'

$requiredScopes = switch ($Mode) {
    'Core'    { @('core') }
    'Package' { @('core', 'package') }
    'All'     { @('core', 'package') }
}

$results = New-Object 'System.Collections.Generic.List[object]'

function Add-CheckResult {
    param(
        [string] $Id,
        [string] $Scope,
        [ValidateSet('PASS', 'WARN', 'FAIL', 'SKIP')]
        [string] $Status,
        [string] $Detail,
        [string] $Fix = ''
    )

    $results.Add([PSCustomObject]@{
        id     = $Id
        scope  = $Scope
        status = $Status
        detail = $Detail
        fix    = $Fix
    })
}

function Resolve-RequiredStatus {
    param(
        [string] $Scope,
        [bool] $Passed
    )

    if ($Passed) { return 'PASS' }
    if ($requiredScopes -contains $Scope) { return 'FAIL' }
    return 'SKIP'
}

function Invoke-NativeLine {
    param(
        [string] $FilePath,
        [string[]] $Arguments
    )

    $previousPreference = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $output = & $FilePath @Arguments 2>&1
        $code = $LASTEXITCODE
        $lines = @($output | ForEach-Object { $_.ToString().Trim() } | Where-Object { $_ -ne '' })
        return [PSCustomObject]@{
            ExitCode = $code
            Lines    = $lines
        }
    } finally {
        $ErrorActionPreference = $previousPreference
    }
}

function Find-VisualStudioInstallations {
    $found = New-Object 'System.Collections.Generic.List[object]'
    $seen = @{}

    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    if (Test-Path -LiteralPath $vswhere -PathType Leaf) {
        $probe = Invoke-NativeLine -FilePath $vswhere -Arguments @(
            '-products', '*',
            '-requires', 'Microsoft.VisualStudio.Component.VC.Tools.x86.x64',
            '-property', 'installationPath'
        )
        if ($probe.ExitCode -eq 0) {
            foreach ($path in $probe.Lines) {
                if ((Test-Path -LiteralPath $path -PathType Container) -and -not $seen.ContainsKey($path)) {
                    $seen[$path] = $true
                    $found.Add([PSCustomObject]@{ Path = $path; Source = 'vswhere' })
                }
            }
        }
    }

    if ($found.Count -eq 0) {
        $roots = @(
            (Join-Path $env:ProgramFiles 'Microsoft Visual Studio')
            (Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio')
        ) | Where-Object { $_ -and (Test-Path -LiteralPath $_ -PathType Container) }

        foreach ($root in $roots) {
            $yearDirs = Get-ChildItem -LiteralPath $root -Directory -ErrorAction SilentlyContinue
            foreach ($yearDir in $yearDirs) {
                $editionDirs = Get-ChildItem -LiteralPath $yearDir.FullName -Directory -ErrorAction SilentlyContinue
                foreach ($editionDir in $editionDirs) {
                    $cl = Get-Item -Path (Join-Path $editionDir.FullName 'VC\Tools\MSVC\*\bin\Hostx64\x64\cl.exe') -ErrorAction SilentlyContinue | Select-Object -First 1
                    if ($cl -and -not $seen.ContainsKey($editionDir.FullName)) {
                        $seen[$editionDir.FullName] = $true
                        $found.Add([PSCustomObject]@{ Path = $editionDir.FullName; Source = 'filesystem' })
                    }
                }
            }
        }
    }

    return $found.ToArray()
}

# 1. OS & Architecture
$arch = if ($env:PROCESSOR_ARCHITEW6432) { $env:PROCESSOR_ARCHITEW6432 } else { $env:PROCESSOR_ARCHITECTURE }
if ([Environment]::Is64BitOperatingSystem -and $arch -eq 'AMD64') {
    Add-CheckResult -Id 'windows-x64' -Scope 'core' -Status 'PASS' -Detail "Windows x64 ($([Environment]::OSVersion.Version))"
} else {
    Add-CheckResult -Id 'windows-x64' -Scope 'core' -Status 'FAIL' -Detail "Unsupported architecture: $arch" -Fix 'Use 64-bit Windows 10 or 11 (x86_64).'
}

# 2. Git
$gitCmd = Get-Command git -ErrorAction SilentlyContinue
if ($gitCmd) {
    $gitProbe = Invoke-NativeLine -FilePath $gitCmd.Source -Arguments @('--version')
    if ($gitProbe.ExitCode -eq 0 -and $gitProbe.Lines.Count -gt 0) {
        Add-CheckResult -Id 'git' -Scope 'core' -Status 'PASS' -Detail "$($gitProbe.Lines[0]) ($($gitCmd.Source))"
    } else {
        Add-CheckResult -Id 'git' -Scope 'core' -Status 'FAIL' -Detail "git found at $($gitCmd.Source) but failed to execute." -Fix 'winget install --id Git.Git --exact'
    }
} else {
    Add-CheckResult -Id 'git' -Scope 'core' -Status 'FAIL' -Detail 'git is not in PATH.' -Fix 'winget install --id Git.Git --exact'
}

# 3. Rust toolchain (MSVC, >= 1.85.0)
$rustcCmd = Get-Command rustc -ErrorAction SilentlyContinue
$cargoCmd = Get-Command cargo -ErrorAction SilentlyContinue
$rustupCmd = Get-Command rustup -ErrorAction SilentlyContinue
if (-not $rustcCmd -or -not $cargoCmd) {
    Add-CheckResult -Id 'rust-toolchain' -Scope 'core' -Status 'FAIL' -Detail 'rustc or cargo is not in PATH.' -Fix 'winget install --id Rustlang.Rustup --exact; rustup default stable-x86_64-pc-windows-msvc'
} else {
    $rustcProbe = Invoke-NativeLine -FilePath $rustcCmd.Source -Arguments @('-vV')
    $rustcText = $rustcProbe.Lines -join "`n"
    $versionMatch = [regex]::Match($rustcText, 'rustc\s+(\d+\.\d+\.\d+)')
    $hostMatch = [regex]::Match($rustcText, '(?m)^host:\s*(.+)$')
    $rustVersion = if ($versionMatch.Success) { [version]$versionMatch.Groups[1].Value } else { $null }
    $rustHost = if ($hostMatch.Success) { $hostMatch.Groups[1].Value.Trim() } else { '' }

    $hasMsvcTarget = ($rustHost -eq 'x86_64-pc-windows-msvc')
    if (-not $hasMsvcTarget -and $rustupCmd) {
        $targetProbe = Invoke-NativeLine -FilePath $rustupCmd.Source -Arguments @('target', 'list', '--installed')
        if ($targetProbe.ExitCode -eq 0 -and ($targetProbe.Lines -contains 'x86_64-pc-windows-msvc')) {
            $hasMsvcTarget = $true
        }
    }

    if ($rustcProbe.ExitCode -ne 0 -or -not $rustVersion) {
        Add-CheckResult -Id 'rust-toolchain' -Scope 'core' -Status 'FAIL' -Detail 'Unable to determine rustc version.' -Fix 'rustup default stable-x86_64-pc-windows-msvc'
    } elseif ($rustVersion -lt $minRustVersion) {
        Add-CheckResult -Id 'rust-toolchain' -Scope 'core' -Status 'FAIL' -Detail "rustc $rustVersion is older than required $minRustVersion (edition 2024)." -Fix 'rustup update stable'
    } elseif (-not $hasMsvcTarget) {
        Add-CheckResult -Id 'rust-toolchain' -Scope 'core' -Status 'FAIL' -Detail "rustc $rustVersion ($rustHost) is missing the x86_64-pc-windows-msvc target." -Fix 'rustup default stable-x86_64-pc-windows-msvc'
    } else {
        Add-CheckResult -Id 'rust-toolchain' -Scope 'core' -Status 'PASS' -Detail "rustc $rustVersion ($rustHost)"
    }
}

# 4. Visual Studio / Build Tools C++ x64 toolchain
$vsInstallations = Find-VisualStudioInstallations
$msvcToolsets = @()
foreach ($inst in $vsInstallations) {
    $cls = Get-Item -Path (Join-Path $inst.Path 'VC\Tools\MSVC\*\bin\Hostx64\x64\cl.exe') -ErrorAction SilentlyContinue
    foreach ($cl in $cls) {
        $verName = $cl.Directory.Parent.Parent.Parent.Name
        $parsedVer = $null
        if ([version]::TryParse($verName, [ref]$parsedVer)) {
            $msvcToolsets += [PSCustomObject]@{
                Version      = $parsedVer
                ClPath       = $cl.FullName
                Installation = $inst.Path
                Source       = $inst.Source
            }
        }
    }
}
$latestMsvc = $msvcToolsets | Sort-Object Version -Descending | Select-Object -First 1
if ($latestMsvc) {
    Add-CheckResult -Id 'msvc-cpp' -Scope 'core' -Status 'PASS' -Detail "MSVC $($latestMsvc.Version) at $($latestMsvc.Installation) (via $($latestMsvc.Source))"
} else {
    Add-CheckResult -Id 'msvc-cpp' -Scope 'core' -Status 'FAIL' -Detail 'Visual Studio / Build Tools x64 C++ toolchain (cl.exe) not found.' -Fix 'winget install --id Microsoft.VisualStudio.2022.BuildTools --exact --override "--quiet --wait --norestart --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"'
}

# 5. Windows 10/11 SDK (rc.exe for embed-resource, fxc.exe for GPUI D3D11)
$kitsBin = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\bin'
$rcExe = $null
$fxcExe = $null
if (Test-Path -LiteralPath $kitsBin -PathType Container) {
    $rcExe = Get-Item -Path "$kitsBin\*\x64\rc.exe" -ErrorAction SilentlyContinue |
        Where-Object { $v = $null; [version]::TryParse($_.Directory.Parent.Name, [ref]$v) } |
        Sort-Object { [version]$_.Directory.Parent.Name } -Descending |
        Select-Object -First 1
    $fxcExe = Get-Item -Path "$kitsBin\*\x64\fxc.exe" -ErrorAction SilentlyContinue |
        Where-Object { $v = $null; [version]::TryParse($_.Directory.Parent.Name, [ref]$v) } |
        Sort-Object { [version]$_.Directory.Parent.Name } -Descending |
        Select-Object -First 1
}
if ($rcExe -and $fxcExe) {
    Add-CheckResult -Id 'windows-sdk' -Scope 'core' -Status 'PASS' -Detail "Windows SDK $($rcExe.Directory.Parent.Name) (rc.exe & fxc.exe found)"
} else {
    $missingSdkTools = @()
    if (-not $rcExe) { $missingSdkTools += 'rc.exe' }
    if (-not $fxcExe) { $missingSdkTools += 'fxc.exe' }
    Add-CheckResult -Id 'windows-sdk' -Scope 'core' -Status 'FAIL' -Detail "Missing Windows SDK tools: $($missingSdkTools -join ', ')." -Fix 'Install Windows 10/11 SDK via Visual Studio Installer (included with VCTools --includeRecommended).'
}

# 6. Visual C++ x64 Redistributable DLLs (required by scripts/build-windows-package.ps1)
$redistRuntime = $vsInstallations | ForEach-Object {
    $redistRoot = Join-Path $_.Path 'VC\Redist\MSVC'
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
} | Sort-Object Version -Descending | Select-Object -First 1

$redistNames = @('msvcp140.dll', 'vcruntime140.dll', 'vcruntime140_1.dll')
if ($redistRuntime) {
    $missingDlls = @($redistNames | Where-Object { -not (Test-Path -LiteralPath (Join-Path $redistRuntime.Directory.FullName $_) -PathType Leaf) })
    if ($missingDlls.Count -eq 0) {
        Add-CheckResult -Id 'msvc-redist' -Scope 'package' -Status 'PASS' -Detail "VC++ Redist $($redistRuntime.Version) ($($redistRuntime.Directory.FullName))"
    } else {
        Add-CheckResult -Id 'msvc-redist' -Scope 'package' -Status (Resolve-RequiredStatus -Scope 'package' -Passed $false) -Detail "Missing CRT DLLs in $($redistRuntime.Directory.FullName): $($missingDlls -join ', ')." -Fix 'Install Microsoft.VisualStudio.Component.VC.Redist.14.Latest via Visual Studio Installer.'
    }
} else {
    Add-CheckResult -Id 'msvc-redist' -Scope 'package' -Status (Resolve-RequiredStatus -Scope 'package' -Passed $false) -Detail 'Visual Studio x64 VC++ Redistributable directory (VC\Redist\MSVC\...\x64\Microsoft.VC*.CRT) not found.' -Fix 'Install Microsoft.VisualStudio.Component.VC.Redist.14.Latest via Visual Studio Installer.'
}

$failed = @($results.ToArray() | Where-Object { $_.status -eq 'FAIL' })
$passedAll = ($failed.Count -eq 0)

if ($Json) {
    [PSCustomObject]@{
        mode   = $Mode
        ok     = $passedAll
        checks = $results.ToArray()
    } | ConvertTo-Json -Depth 4
} else {
    Write-Output "ListenFolio Windows Prerequisites Check (Mode: $Mode)"
    Write-Output ('-' * 64)
    foreach ($item in $results) {
        $tag = ('[{0,-4}]' -f $item.status)
        Write-Output "$tag $($item.id) ($($item.scope)): $($item.detail)"
        if ($item.fix -and ($item.status -eq 'FAIL' -or $item.status -eq 'WARN')) {
            Write-Output "       Fix: $($item.fix)"
        }
    }
    Write-Output ('-' * 64)
    if ($passedAll) {
        Write-Output "Result: READY for Mode '$Mode'."
    } else {
        Write-Output "Result: NOT READY ($($failed.Count) required check(s) failed for Mode '$Mode'). See docs/BUILDING.md."
    }
}

if (-not $passedAll) {
    exit 1
}
exit 0
