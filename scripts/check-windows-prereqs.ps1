[CmdletBinding()]
param(
    [ValidateSet('All', 'Cpu', 'Vulkan', 'Package')]
    [string] $Mode = 'All',
    [switch] $Json
)

$ErrorActionPreference = 'Stop'

$repo = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$minRustVersion = [version]'1.85.0'
$minCmakeVersion = [version]'3.25.0'
$recommendedVulkanVersion = '1.4.363.1'

$requiredScopes = switch ($Mode) {
    'Cpu'     { @('core') }
    'Vulkan'  { @('core', 'vulkan') }
    'Package' { @('core', 'vulkan', 'package') }
    'All'     { @('core', 'vulkan', 'package') }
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

# 6. CMake (>= 3.25.0 in PATH)
$cmakeCmd = Get-Command cmake -ErrorAction SilentlyContinue
if (-not $cmakeCmd) {
    $defaultCmake = 'C:\Program Files\CMake\bin\cmake.exe'
    $fixMsg = if (Test-Path -LiteralPath $defaultCmake -PathType Leaf) {
        'Add C:\Program Files\CMake\bin to PATH and open a new terminal.'
    } else {
        'winget install --id Kitware.CMake --exact (then open a new terminal so cmake is in PATH)'
    }
    Add-CheckResult -Id 'cmake' -Scope 'core' -Status 'FAIL' -Detail 'cmake is not in PATH.' -Fix $fixMsg
} else {
    $cmakeProbe = Invoke-NativeLine -FilePath $cmakeCmd.Source -Arguments @('--version')
    $cmakeFirst = if ($cmakeProbe.Lines.Count -gt 0) { $cmakeProbe.Lines[0] } else { '' }
    $cmakeMatch = [regex]::Match($cmakeFirst, 'cmake version\s+(\d+\.\d+\.\d+)')
    $cmakeVer = if ($cmakeMatch.Success) { [version]$cmakeMatch.Groups[1].Value } else { $null }
    if ($cmakeProbe.ExitCode -ne 0 -or -not $cmakeVer) {
        Add-CheckResult -Id 'cmake' -Scope 'core' -Status 'FAIL' -Detail "Unable to parse cmake version from $($cmakeCmd.Source)." -Fix 'winget install --id Kitware.CMake --exact'
    } elseif ($cmakeVer -lt $minCmakeVersion) {
        Add-CheckResult -Id 'cmake' -Scope 'core' -Status 'FAIL' -Detail "CMake $cmakeVer is older than required $minCmakeVersion." -Fix 'winget upgrade --id Kitware.CMake --exact'
    } else {
        Add-CheckResult -Id 'cmake' -Scope 'core' -Status 'PASS' -Detail "CMake $cmakeVer ($($cmakeCmd.Source))"
    }
}

# 7. LLVM / libclang.dll (required by bindgen in whisper-rs-sys)
$libclangPath = $null
$libclangNote = ''
if ($env:LIBCLANG_PATH) {
    $candidate = if (Test-Path -LiteralPath $env:LIBCLANG_PATH -PathType Leaf) {
        $env:LIBCLANG_PATH
    } else {
        Join-Path $env:LIBCLANG_PATH 'libclang.dll'
    }
    if (Test-Path -LiteralPath $candidate -PathType Leaf) {
        $libclangPath = $candidate
        $libclangNote = 'via LIBCLANG_PATH'
    } else {
        Add-CheckResult -Id 'llvm-libclang' -Scope 'core' -Status 'FAIL' -Detail "LIBCLANG_PATH is set to '$($env:LIBCLANG_PATH)', but libclang.dll was not found there." -Fix 'Fix LIBCLANG_PATH to point to the directory containing libclang.dll (e.g. C:\Program Files\LLVM\bin).'
    }
} else {
    $defaultLibclang = 'C:\Program Files\LLVM\bin\libclang.dll'
    if (Test-Path -LiteralPath $defaultLibclang -PathType Leaf) {
        $libclangPath = $defaultLibclang
        $libclangNote = 'default LLVM path; LIBCLANG_PATH not set'
    } else {
        $clangCmd = Get-Command clang -ErrorAction SilentlyContinue
        if ($clangCmd) {
            $besideClang = Join-Path (Split-Path -Parent $clangCmd.Source) 'libclang.dll'
            if (Test-Path -LiteralPath $besideClang -PathType Leaf) {
                $libclangPath = $besideClang
                $libclangNote = 'detected beside clang in PATH'
            }
        }
    }

    if (-not $libclangPath) {
        Add-CheckResult -Id 'llvm-libclang' -Scope 'core' -Status 'FAIL' -Detail 'LLVM libclang.dll not found (checked LIBCLANG_PATH, C:\Program Files\LLVM\bin, and PATH).' -Fix 'winget install --id LLVM.LLVM --exact; setx LIBCLANG_PATH "C:\Program Files\LLVM\bin"'
    }
}
if ($libclangPath) {
    Add-CheckResult -Id 'llvm-libclang' -Scope 'core' -Status 'PASS' -Detail "$libclangPath ($libclangNote)"
}

# 8. Vulkan SDK (required for listenfolio-vulkan.exe)
$vulkanStatus = $null
$vulkanDetail = ''
$vulkanFix = ''
if ($env:VULKAN_SDK) {
    $glslc = Join-Path $env:VULKAN_SDK 'Bin\glslc.exe'
    $vkLib = Join-Path $env:VULKAN_SDK 'Lib\vulkan-1.lib'
    if (-not (Test-Path -LiteralPath $glslc -PathType Leaf)) {
        $vulkanStatus = Resolve-RequiredStatus -Scope 'vulkan' -Passed $false
        $vulkanDetail = "VULKAN_SDK=$($env:VULKAN_SDK) is missing Bin\glslc.exe."
        $vulkanFix = "Install LunarG Windows Vulkan SDK $recommendedVulkanVersion (com.lunarg.vulkan.core) and set VULKAN_SDK. See docs/BUILDING.md."
    } elseif (-not (Test-Path -LiteralPath $vkLib -PathType Leaf)) {
        $vulkanStatus = Resolve-RequiredStatus -Scope 'vulkan' -Passed $false
        $vulkanDetail = "VULKAN_SDK=$($env:VULKAN_SDK) is missing Lib\vulkan-1.lib."
        $vulkanFix = "Install LunarG Windows Vulkan SDK $recommendedVulkanVersion (com.lunarg.vulkan.core) and set VULKAN_SDK. See docs/BUILDING.md."
    } else {
        $glslcProbe = Invoke-NativeLine -FilePath $glslc -Arguments @('--version')
        if ($glslcProbe.ExitCode -eq 0) {
            $glslcLine = if ($glslcProbe.Lines.Count -gt 0) { $glslcProbe.Lines[0] } else { 'glslc OK' }
            $vulkanStatus = 'PASS'
            $vulkanDetail = "$($env:VULKAN_SDK) ($glslcLine)"
        } else {
            $vulkanStatus = Resolve-RequiredStatus -Scope 'vulkan' -Passed $false
            $vulkanDetail = "glslc.exe at $glslc failed to run (exit $($glslcProbe.ExitCode))."
            $vulkanFix = "Reinstall LunarG Windows Vulkan SDK $recommendedVulkanVersion. See docs/BUILDING.md."
        }
    }
} else {
    $detectedSdk = Get-ChildItem -Path 'C:\VulkanSDK' -Directory -ErrorAction SilentlyContinue |
        Where-Object {
            (Test-Path -LiteralPath (Join-Path $_.FullName 'Bin\glslc.exe') -PathType Leaf) -and
            (Test-Path -LiteralPath (Join-Path $_.FullName 'Lib\vulkan-1.lib') -PathType Leaf)
        } |
        Sort-Object Name -Descending |
        Select-Object -First 1

    $vulkanStatus = Resolve-RequiredStatus -Scope 'vulkan' -Passed $false
    if ($detectedSdk) {
        $vulkanDetail = "VULKAN_SDK is not set, but a Vulkan SDK exists at $($detectedSdk.FullName)."
        $vulkanFix = "setx VULKAN_SDK `"$($detectedSdk.FullName)`" (and set `$env:VULKAN_SDK in the current terminal)."
    } else {
        $vulkanDetail = 'VULKAN_SDK is not set and no Vulkan SDK was found under C:\VulkanSDK.'
        $vulkanFix = "Install LunarG Windows Vulkan SDK $recommendedVulkanVersion (com.lunarg.vulkan.core) and set VULKAN_SDK. See docs/BUILDING.md."
    }
}
Add-CheckResult -Id 'vulkan-sdk' -Scope 'vulkan' -Status $vulkanStatus -Detail $vulkanDetail -Fix $vulkanFix

# 9. Visual C++ x64 Redistributable DLLs (required by scripts/build-windows-package.ps1)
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

# 10. Advisory: Workspace path safety (ASCII & short path for CMake / MAX_PATH)
$hasNonAscii = $repo -match '[^\x20-\x7E]'
if ($hasNonAscii -or $repo.Length -ge 100) {
    Add-CheckResult -Id 'workspace-path' -Scope 'advisory' -Status 'WARN' -Detail "Workspace path '$repo' (length $($repo.Length)) may trigger CMake encoding or Windows MAX_PATH issues." -Fix 'Clone the repository into a short ASCII path such as C:\src\listenfolio.'
} else {
    Add-CheckResult -Id 'workspace-path' -Scope 'advisory' -Status 'PASS' -Detail "$repo (ASCII, length $($repo.Length))"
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
