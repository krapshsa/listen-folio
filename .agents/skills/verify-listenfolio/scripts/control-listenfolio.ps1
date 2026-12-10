param(
    [Parameter(Mandatory = $true, Position = 0)]
    [ValidateSet('launch', 'doctor', 'click', 'keys', 'screenshot', 'state', 'vulkan-probe', 'cleanup')]
    [string] $Action,

    [string] $Session,
    [string] $RunDir,
    [string] $BinaryDir,
    [switch] $Seed,
    [ValidateSet('', 'en', 'zh-Hant', 'zh-Hans', 'ja')]
    [string] $Locale = '',
    [ValidateSet('', 'light', 'dark')]
    [string] $Theme = '',
    [string] $Target,
    [double] $X = -1,
    [double] $Y = -1,
    [switch] $RightClick,
    [string] $Keys,
    [string] $Out,
    [int] $WaitMs = 350
)

$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
$OutputEncoding = [System.Text.UTF8Encoding]::new($false)

$RepoRoot = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..\..\..\..')).Path

Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms

Add-Type @"
using System;
using System.Runtime.InteropServices;

public static class LfWin32 {
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT {
        public int Left;
        public int Top;
        public int Right;
        public int Bottom;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct POINT {
        public int X;
        public int Y;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct MOUSEINPUT {
        public int dx;
        public int dy;
        public uint mouseData;
        public uint dwFlags;
        public uint time;
        public IntPtr dwExtraInfo;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct KEYBDINPUT {
        public ushort wVk;
        public ushort wScan;
        public uint dwFlags;
        public uint time;
        public IntPtr dwExtraInfo;
    }

    [StructLayout(LayoutKind.Explicit)]
    public struct INPUTUNION {
        [FieldOffset(0)] public MOUSEINPUT mi;
        [FieldOffset(0)] public KEYBDINPUT ki;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct INPUT {
        public uint type;
        public INPUTUNION u;
    }

    public const uint INPUT_MOUSE = 0;
    public const uint INPUT_KEYBOARD = 1;
    public const uint MOUSEEVENTF_LEFTDOWN = 0x0002;
    public const uint MOUSEEVENTF_LEFTUP = 0x0004;
    public const uint MOUSEEVENTF_RIGHTDOWN = 0x0008;
    public const uint MOUSEEVENTF_RIGHTUP = 0x0010;
    public const uint KEYEVENTF_KEYUP = 0x0002;
    public const uint PW_RENDERFULLCONTENT = 0x00000002;
    public const int SW_RESTORE = 9;
    public const int DWMWA_EXTENDED_FRAME_BOUNDS = 9;
    public const uint WM_MOUSEMOVE = 0x0200;
    public const uint WM_LBUTTONDOWN = 0x0201;
    public const uint WM_LBUTTONUP = 0x0202;
    public const uint WM_RBUTTONDOWN = 0x0204;
    public const uint WM_RBUTTONUP = 0x0205;
    public const uint WM_KEYDOWN = 0x0100;
    public const uint WM_KEYUP = 0x0101;
    public const uint WM_CHAR = 0x0102;
    public const int MK_LBUTTON = 0x0001;
    public const int MK_RBUTTON = 0x0002;

    [DllImport("user32.dll")]
    public static extern bool PostMessage(IntPtr hWnd, uint Msg, IntPtr wParam, IntPtr lParam);

    public static IntPtr MakeLParam(int x, int y) {
        return (IntPtr)(((y & 0xFFFF) << 16) | (x & 0xFFFF));
    }

    public static void PostClickClient(IntPtr hWnd, int clientX, int clientY, bool rightButton) {
        IntPtr lp = MakeLParam(clientX, clientY);
        PostMessage(hWnd, WM_MOUSEMOVE, IntPtr.Zero, lp);
        System.Threading.Thread.Sleep(30);
        if (rightButton) {
            PostMessage(hWnd, WM_RBUTTONDOWN, (IntPtr)MK_RBUTTON, lp);
            System.Threading.Thread.Sleep(30);
            PostMessage(hWnd, WM_RBUTTONUP, IntPtr.Zero, lp);
        } else {
            PostMessage(hWnd, WM_LBUTTONDOWN, (IntPtr)MK_LBUTTON, lp);
            System.Threading.Thread.Sleep(30);
            PostMessage(hWnd, WM_LBUTTONUP, IntPtr.Zero, lp);
        }
    }

    public static void PostKey(IntPtr hWnd, ushort vk) {
        PostMessage(hWnd, WM_KEYDOWN, (IntPtr)vk, (IntPtr)0x00000001);
        System.Threading.Thread.Sleep(25);
        PostMessage(hWnd, WM_KEYUP, (IntPtr)vk, unchecked((IntPtr)0xC0000001));
    }

    [DllImport("user32.dll")]
    public static extern bool IsWindow(IntPtr hWnd);

    [DllImport("user32.dll")]
    public static extern bool IsWindowVisible(IntPtr hWnd);

    [DllImport("user32.dll")]
    public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);

    [DllImport("user32.dll")]
    public static extern bool SetForegroundWindow(IntPtr hWnd);

    [DllImport("user32.dll")]
    public static extern IntPtr GetForegroundWindow();

    [DllImport("user32.dll")]
    public static extern bool BringWindowToTop(IntPtr hWnd);

    [DllImport("user32.dll")]
    public static extern bool GetClientRect(IntPtr hWnd, out RECT lpRect);

    [DllImport("user32.dll")]
    public static extern bool GetWindowRect(IntPtr hWnd, out RECT lpRect);

    [DllImport("user32.dll")]
    public static extern bool ClientToScreen(IntPtr hWnd, ref POINT lpPoint);

    [DllImport("user32.dll")]
    public static extern uint GetDpiForWindow(IntPtr hWnd);

    [DllImport("user32.dll")]
    public static extern bool SetCursorPos(int X, int Y);

    [DllImport("user32.dll")]
    public static extern uint SendInput(uint nInputs, INPUT[] pInputs, int cbSize);

    [DllImport("user32.dll")]
    public static extern bool PrintWindow(IntPtr hWnd, IntPtr hdcBlt, uint nFlags);

    [DllImport("user32.dll")]
    public static extern bool SetProcessDPIAware();

    [DllImport("dwmapi.dll")]
    public static extern int DwmGetWindowAttribute(IntPtr hwnd, int dwAttribute, out RECT pvAttribute, int cbAttribute);

    public static void ClickAt(int screenX, int screenY, bool rightButton) {
        SetCursorPos(screenX, screenY);
        System.Threading.Thread.Sleep(40);
        var inputs = new INPUT[2];
        inputs[0].type = INPUT_MOUSE;
        inputs[0].u.mi.dwFlags = rightButton ? MOUSEEVENTF_RIGHTDOWN : MOUSEEVENTF_LEFTDOWN;
        inputs[1].type = INPUT_MOUSE;
        inputs[1].u.mi.dwFlags = rightButton ? MOUSEEVENTF_RIGHTUP : MOUSEEVENTF_LEFTUP;
        SendInput(2, inputs, Marshal.SizeOf(typeof(INPUT)));
    }

    public static void TapKey(ushort vk, bool shift) {
        if (shift) {
            var down = new INPUT[1];
            down[0].type = INPUT_KEYBOARD;
            down[0].u.ki.wVk = 0x10; // VK_SHIFT
            SendInput(1, down, Marshal.SizeOf(typeof(INPUT)));
        }
        var press = new INPUT[2];
        press[0].type = INPUT_KEYBOARD;
        press[0].u.ki.wVk = vk;
        press[1].type = INPUT_KEYBOARD;
        press[1].u.ki.wVk = vk;
        press[1].u.ki.dwFlags = KEYEVENTF_KEYUP;
        SendInput(2, press, Marshal.SizeOf(typeof(INPUT)));
        if (shift) {
            var up = new INPUT[1];
            up[0].type = INPUT_KEYBOARD;
            up[0].u.ki.wVk = 0x10;
            up[0].u.ki.dwFlags = KEYEVENTF_KEYUP;
            SendInput(1, up, Marshal.SizeOf(typeof(INPUT)));
        }
    }
}
"@

[void][LfWin32]::SetProcessDPIAware()

function Read-Session {
    param([string] $Path)
    if (!$Path -or !(Test-Path -LiteralPath $Path -PathType Leaf)) {
        throw "Session file not found: $Path"
    }
    return (Get-Content -LiteralPath $Path -Raw -Encoding UTF8 | ConvertFrom-Json)
}

function Get-OwnedProcess {
    param($Info)
    $proc = Get-Process -Id ([int]$Info.pid) -ErrorAction SilentlyContinue
    if (!$proc) { return $null }
    try {
        $actualPath = $proc.MainModule.FileName
        if (![string]::Equals($actualPath, $Info.exe_path, [StringComparison]::OrdinalIgnoreCase)) {
            return $null
        }
    } catch {
        return $null
    }
    return $proc
}

function Get-WindowMetrics {
    param([IntPtr] $Hwnd)
    $client = New-Object LfWin32+RECT
    [void][LfWin32]::GetClientRect($Hwnd, [ref]$client)
    $origin = New-Object LfWin32+POINT
    $origin.X = 0
    $origin.Y = 0
    [void][LfWin32]::ClientToScreen($Hwnd, [ref]$origin)
    $dpi = [LfWin32]::GetDpiForWindow($Hwnd)
    if ($dpi -le 0) { $dpi = 96 }
    $scale = [double]$dpi / 96.0
    return [pscustomobject]@{
        client_left   = $origin.X
        client_top    = $origin.Y
        phys_width    = $client.Right - $client.Left
        phys_height   = $client.Bottom - $client.Top
        dpi           = $dpi
        scale         = $scale
        logical_width = ($client.Right - $client.Left) / $scale
        logical_height = ($client.Bottom - $client.Top) / $scale
    }
}

function Focus-Window {
    param([IntPtr] $Hwnd)
    [void][LfWin32]::ShowWindow($Hwnd, [LfWin32]::SW_RESTORE)
    [void][LfWin32]::BringWindowToTop($Hwnd)
    [void][LfWin32]::SetForegroundWindow($Hwnd)
    Start-Sleep -Milliseconds 120
}

function Resolve-TargetLogicalPoint {
    param([string] $Name, $Metrics)
    $w = [double]$Metrics.logical_width
    $h = [double]$Metrics.logical_height
    # Settings modal dimensions from src/app/ui/settings.rs (p_6 = 24px margin, max 1000x720)
    $modalW = [Math]::Min(1000.0, $w - 48.0)
    $modalH = [Math]::Min(720.0, $h - 48.0)
    $modalLeft = ($w - $modalW) / 2.0
    $modalTop = ($h - $modalH) / 2.0
    $navX = $modalLeft + 98.0
    $navTop = $modalTop + 44.0 + 8.0
    $paneLeft = $modalLeft + 196.0 + 20.0

    switch ($Name) {
        'toggle-theme'               { return @(($w - 242.0), 22.0) }
        'toggle-vocabulary'          { return @(($w - 202.0), 22.0) }
        'open-settings'              { return @(($w - 162.0), 22.0) }
        'new-task'                   { return @(116.0, 76.0) }
        'history-first'              { return @(100.0, 128.0) }
        'environment-check'          { return @(116.0, ($h - 102.0)) }
        'transcription-acceleration' { return @(116.0, ($h - 68.0)) }
        'terminal-toggle'            { return @(116.0, ($h - 32.0)) }
        'settings-close'             { return @(($modalLeft + $modalW - 22.0), ($modalTop + 22.0)) }
        'settings-tab-general'       { return @($navX, ($navTop + 16.0)) }
        'settings-tab-dictionary'    { return @($navX, ($navTop + 50.0)) }
        'settings-tab-anki'          { return @($navX, ($navTop + 84.0)) }
        'settings-tab-environment'   { return @($navX, ($navTop + 118.0)) }
        'settings-tab-acceleration'  { return @($navX, ($navTop + 152.0)) }
        'settings-language-en'       { return @(($paneLeft + 120.0), ($modalTop + 44.0 + 92.0)) }
        'settings-language-zh-Hant'  { return @(($paneLeft + 120.0), ($modalTop + 44.0 + 136.0)) }
        'settings-language-zh-Hans'  { return @(($paneLeft + 120.0), ($modalTop + 44.0 + 180.0)) }
        'settings-language-ja'       { return @(($paneLeft + 120.0), ($modalTop + 44.0 + 224.0)) }
        'settings-radial-labeled'    { return @(($paneLeft + 120.0), ($modalTop + 44.0 + 348.0)) }
        'settings-radial-compact'    { return @(($paneLeft + 120.0), ($modalTop + 44.0 + 418.0)) }
        'vocabulary-export-anki'     { return @(($w - 58.0), 70.0) }
        default { throw "Unknown target '$Name'." }
    }
}

function Invoke-NativeCapture {
    param([string] $FilePath, [string[]] $Arguments)
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $FilePath
    $psi.Arguments = ($Arguments -join ' ')
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    $p = [System.Diagnostics.Process]::Start($psi)
    $stdout = $p.StandardOutput.ReadToEnd()
    $stderr = $p.StandardError.ReadToEnd()
    $p.WaitForExit()
    return [pscustomobject]@{
        exit_code = $p.ExitCode
        stdout    = $stdout
        stderr    = $stderr
    }
}

function Seed-Transcript {
    param([string] $DataDir)
    $folder = Join-Path $DataDir 'transcripts\Sample Lecture'
    [void][IO.Directory]::CreateDirectory($folder)
    $sampleAudio = Join-Path $RepoRoot 'test.mp3'
    if (Test-Path -LiteralPath $sampleAudio -PathType Leaf) {
        Copy-Item -LiteralPath $sampleAudio -Destination (Join-Path $folder 'audio.mp3') -Force
    }
    $metadata = @{
        title       = 'Sample Lecture'
        source_name = 'test.mp3'
        media_type  = '音訊'
        duration    = @{ secs = 8; nanos = 0 }
        created_at  = @{ secs = 1765000000; nanos = 0 }
    } | ConvertTo-Json -Depth 6
    [IO.File]::WriteAllText((Join-Path $folder 'metadata.json'), $metadata, [Text.UTF8Encoding]::new($false))

    $transcript = @{
        duration = @{ secs = 8; nanos = 0 }
        segments = @(
            @{
                start = @{ secs = 0; nanos = 200000000 }
                end   = @{ secs = 3; nanos = 600000000 }
                words = @(
                    @{ text = 'ListenFolio'; space_before = $false; start = @{ secs = 0; nanos = 200000000 }; end = @{ secs = 1; nanos = 0 }; confidence = 0.96 }
                    @{ text = 'turns'; space_before = $true; start = @{ secs = 1; nanos = 50000000 }; end = @{ secs = 1; nanos = 500000000 }; confidence = 0.94 }
                    @{ text = 'audio'; space_before = $true; start = @{ secs = 1; nanos = 550000000 }; end = @{ secs = 2; nanos = 100000000 }; confidence = 0.91 }
                    @{ text = 'into'; space_before = $true; start = @{ secs = 2; nanos = 150000000 }; end = @{ secs = 2; nanos = 500000000 }; confidence = 0.52 }
                    @{ text = 'studyable'; space_before = $true; start = @{ secs = 2; nanos = 550000000 }; end = @{ secs = 3; nanos = 100000000 }; confidence = 0.93 }
                    @{ text = 'transcripts.'; space_before = $true; start = @{ secs = 3; nanos = 150000000 }; end = @{ secs = 3; nanos = 600000000 }; confidence = 0.97 }
                )
            }
            @{
                start = @{ secs = 4; nanos = 0 }
                end   = @{ secs = 7; nanos = 200000000 }
                words = @(
                    @{ text = 'Click'; space_before = $false; start = @{ secs = 4; nanos = 0 }; end = @{ secs = 4; nanos = 600000000 }; confidence = 0.98 }
                    @{ text = 'any'; space_before = $true; start = @{ secs = 4; nanos = 700000000 }; end = @{ secs = 5; nanos = 100000000 }; confidence = 0.95 }
                    @{ text = 'word'; space_before = $true; start = @{ secs = 5; nanos = 200000000 }; end = @{ secs = 5; nanos = 800000000 }; confidence = 0.96 }
                    @{ text = 'to'; space_before = $true; start = @{ secs = 5; nanos = 900000000 }; end = @{ secs = 6; nanos = 200000000 }; confidence = 0.99 }
                    @{ text = 'seek.'; space_before = $true; start = @{ secs = 6; nanos = 300000000 }; end = @{ secs = 7; nanos = 200000000 }; confidence = 0.97 }
                )
            }
        )
    } | ConvertTo-Json -Depth 8
    [IO.File]::WriteAllText((Join-Path $folder 'transcript.json'), $transcript, [Text.UTF8Encoding]::new($false))

    $vocab = @(
        @{ row = 0; column = 2; text = 'audio' }
    )
    $vocabJson = ConvertTo-Json -InputObject $vocab -Depth 4
    [IO.File]::WriteAllText((Join-Path $folder 'vocabulary.json'), $vocabJson, [Text.UTF8Encoding]::new($false))
}

switch ($Action) {
    'launch' {
        if (!$BinaryDir) {
            $BinaryDir = Join-Path $RepoRoot 'target\release'
        }
        $srcExe = Join-Path $BinaryDir 'listenfolio.exe'
        $srcVulkan = Join-Path $BinaryDir 'listenfolio-vulkan.exe'
        if (!(Test-Path -LiteralPath $srcExe -PathType Leaf)) {
            throw "Missing listenfolio.exe at $srcExe"
        }
        if (!$RunDir) {
            $id = [Guid]::NewGuid().ToString('N').Substring(0, 8)
            $RunDir = Join-Path $env:TEMP "listenfolio-verify-$id"
        }
        [void][IO.Directory]::CreateDirectory($RunDir)
        $dstExe = Join-Path $RunDir 'listenfolio.exe'
        Copy-Item -LiteralPath $srcExe -Destination $dstExe -Force
        if (Test-Path -LiteralPath $srcVulkan -PathType Leaf) {
            Copy-Item -LiteralPath $srcVulkan -Destination (Join-Path $RunDir 'listenfolio-vulkan.exe') -Force
        }

        $dataDir = Join-Path $RunDir 'data'
        $configDir = Join-Path $dataDir 'config'
        [void][IO.Directory]::CreateDirectory($configDir)
        # Keep verification deterministic and offline by disabling automatic GitHub update checks.
        [IO.File]::WriteAllText((Join-Path $configDir 'auto-update-check'), 'false', [Text.UTF8Encoding]::new($false))
        if ($Locale) {
            [IO.File]::WriteAllText((Join-Path $configDir 'locale'), $Locale, [Text.UTF8Encoding]::new($false))
        }
        if ($Theme) {
            [IO.File]::WriteAllText((Join-Path $configDir 'theme'), $Theme, [Text.UTF8Encoding]::new($false))
        }
        if ($Seed) {
            Seed-Transcript -DataDir $dataDir
        }

        $proc = Start-Process -FilePath $dstExe -WorkingDirectory $RunDir -PassThru
        $deadline = (Get-Date).AddSeconds(12)
        $hwnd = [IntPtr]::Zero
        $logFile = $null
        while ((Get-Date) -lt $deadline) {
            $proc.Refresh()
            if ($proc.HasExited) {
                throw "ListenFolio exited early with code $($proc.ExitCode)."
            }
            if ($proc.MainWindowHandle -ne [IntPtr]::Zero -and [LfWin32]::IsWindowVisible($proc.MainWindowHandle)) {
                $hwnd = $proc.MainWindowHandle
            }
            $logsDir = Join-Path $dataDir 'logs'
            if (Test-Path -LiteralPath $logsDir -PathType Container) {
                $candidate = Get-ChildItem -LiteralPath $logsDir -Filter "listenfolio-*-$($proc.Id).log" -ErrorAction SilentlyContinue | Select-Object -First 1
                if ($candidate) {
                    $logFile = $candidate.FullName
                }
            }
            if ($hwnd -ne [IntPtr]::Zero -and $logFile) {
                $text = Get-Content -LiteralPath $logFile -Raw -Encoding UTF8 -ErrorAction SilentlyContinue
                if ($text -and ($text -match 'Direct3D' -or $text -match 'ListenFolio')) {
                    break
                }
            }
            Start-Sleep -Milliseconds 120
        }
        if ($hwnd -eq [IntPtr]::Zero) {
            Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
            throw "Timed out waiting for ListenFolio main window."
        }
        Start-Sleep -Milliseconds 600
        $exeHash = (Get-FileHash -LiteralPath $dstExe -Algorithm SHA256).Hash
        $sessionPath = Join-Path $RunDir 'session.json'
        $info = [ordered]@{
            pid         = $proc.Id
            hwnd        = $hwnd.ToInt64()
            run_dir     = $RunDir
            data_dir    = $dataDir
            exe_path    = $dstExe
            exe_sha256  = $exeHash
            log_path    = $logFile
            seeded      = [bool]$Seed
            started_utc = (Get-Date).ToUniversalTime().ToString('o')
            session_file = $sessionPath
        }
        [IO.File]::WriteAllText($sessionPath, ($info | ConvertTo-Json -Depth 4), [Text.UTF8Encoding]::new($false))
        $info | ConvertTo-Json -Depth 4
    }

    'doctor' {
        $info = Read-Session -Path $Session
        $proc = Get-OwnedProcess -Info $info
        $hwnd = [IntPtr]::new([long]$info.hwnd)
        $windowOk = $proc -and [LfWin32]::IsWindow($hwnd) -and [LfWin32]::IsWindowVisible($hwnd)
        $metrics = if ($windowOk) { Get-WindowMetrics -Hwnd $hwnd } else { $null }
        $logExists = $info.log_path -and (Test-Path -LiteralPath $info.log_path -PathType Leaf)
        $logText = if ($logExists) { Get-Content -LiteralPath $info.log_path -Raw -Encoding UTF8 } else { '' }
        $errors = @($logText -split "`r?`n" | Where-Object { $_ -match '\[ERROR\]|panicked at' })
        $vulkanPath = Join-Path $info.run_dir 'listenfolio-vulkan.exe'
        $vulkanReady = $false
        $vulkanDevice = $null
        if (Test-Path -LiteralPath $vulkanPath -PathType Leaf) {
            $probe = Invoke-NativeCapture -FilePath $vulkanPath -Arguments @('--probe')
            $probeLines = @($probe.stdout -split "`r?`n" | Where-Object { $_.Trim() -ne '' })
            if ($probe.exit_code -eq 0 -and $probeLines.Count -ge 1 -and $probeLines[0].Trim() -eq 'listenfolio-vulkan/2') {
                $vulkanReady = $true
                if ($probeLines.Count -ge 2) { $vulkanDevice = $probeLines[1].Trim() }
            }
        }
        $healthy = [bool]($proc -and $windowOk -and $logExists -and $errors.Count -eq 0)
        $report = [ordered]@{
            healthy       = $healthy
            pid           = $info.pid
            process_alive = [bool]$proc
            window_ok     = [bool]$windowOk
            window_title  = if ($proc) { $proc.MainWindowTitle } else { $null }
            metrics       = $metrics
            exe_sha256    = $info.exe_sha256
            log_exists    = [bool]$logExists
            log_errors    = $errors
            vulkan_ready  = $vulkanReady
            vulkan_device = $vulkanDevice
        }
        $report | ConvertTo-Json -Depth 5
        if (!$healthy) { exit 1 }
    }

    'click' {
        $info = Read-Session -Path $Session
        $proc = Get-OwnedProcess -Info $info
        if (!$proc) { throw "Owned ListenFolio process $($info.pid) is not running." }
        $hwnd = [IntPtr]::new([long]$info.hwnd)
        $metrics = Get-WindowMetrics -Hwnd $hwnd
        if ($Target) {
            $pt = Resolve-TargetLogicalPoint -Name $Target -Metrics $metrics
            $lx = [double]$pt[0]
            $ly = [double]$pt[1]
        } elseif ($X -ge 0 -and $Y -ge 0) {
            $lx = $X
            $ly = $Y
        } else {
            throw "Specify either -Target or both -X and -Y."
        }
        $cx = [int][Math]::Round($lx * $metrics.scale)
        $cy = [int][Math]::Round($ly * $metrics.scale)
        [LfWin32]::PostClickClient($hwnd, $cx, $cy, [bool]$RightClick)
        Start-Sleep -Milliseconds $WaitMs
        [ordered]@{
            action    = 'click'
            target    = $Target
            logical_x = [Math]::Round($lx, 1)
            logical_y = [Math]::Round($ly, 1)
            client_x  = $cx
            client_y  = $cy
            right     = [bool]$RightClick
        } | ConvertTo-Json
    }

    'keys' {
        $info = Read-Session -Path $Session
        $proc = Get-OwnedProcess -Info $info
        if (!$proc) { throw "Owned ListenFolio process $($info.pid) is not running." }
        $hwnd = [IntPtr]::new([long]$info.hwnd)
        switch ($Keys) {
            'Escape'    { [LfWin32]::PostKey($hwnd, 0x1B) }
            'Tab'       { [LfWin32]::PostKey($hwnd, 0x09) }
            'Enter'     { [LfWin32]::PostKey($hwnd, 0x0D) }
            'Space'     { [LfWin32]::PostKey($hwnd, 0x20) }
            default {
                foreach ($ch in $Keys.ToCharArray()) {
                    [void][LfWin32]::PostMessage($hwnd, [LfWin32]::WM_CHAR, [IntPtr][int]$ch, [IntPtr]1)
                    Start-Sleep -Milliseconds 15
                }
            }
        }
        Start-Sleep -Milliseconds $WaitMs
        [ordered]@{
            action = 'keys'
            keys   = $Keys
        } | ConvertTo-Json
    }

    'screenshot' {
        if (!$Out) { throw "Specify -Out <path.png>." }
        $info = Read-Session -Path $Session
        $proc = Get-OwnedProcess -Info $info
        if (!$proc) { throw "Owned ListenFolio process $($info.pid) is not running." }
        $hwnd = [IntPtr]::new([long]$info.hwnd)
        Focus-Window -Hwnd $hwnd
        $rect = New-Object LfWin32+RECT
        [void][LfWin32]::GetWindowRect($hwnd, [ref]$rect)
        $w = [Math]::Max(1, $rect.Right - $rect.Left)
        $h = [Math]::Max(1, $rect.Bottom - $rect.Top)
        $outDir = Split-Path -Parent $Out
        if ($outDir) { [void][IO.Directory]::CreateDirectory($outDir) }

        $bmp = New-Object System.Drawing.Bitmap($w, $h, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
        try {
            $g = [System.Drawing.Graphics]::FromImage($bmp)
            try {
                $hdc = $g.GetHdc()
                $ok = [LfWin32]::PrintWindow($hwnd, $hdc, [LfWin32]::PW_RENDERFULLCONTENT)
                $g.ReleaseHdc($hdc)
                if (!$ok) {
                    $g.CopyFromScreen($rect.Left, $rect.Top, 0, 0, (New-Object System.Drawing.Size($w, $h)))
                }
            } finally {
                $g.Dispose()
            }
            $bmp.Save($Out, [System.Drawing.Imaging.ImageFormat]::Png)
            # Sample center content pixel for quick theme/render verification (avoids black-frame blind passes).
            $sampleX = [Math]::Min($w - 1, [int]($w * 0.65))
            $sampleY = [Math]::Min($h - 1, [int]($h * 0.50))
            $px = $bmp.GetPixel($sampleX, $sampleY)
            [ordered]@{
                path         = (Resolve-Path -LiteralPath $Out).Path
                width        = $w
                height       = $h
                sample_rgb   = ('#{0:X2}{1:X2}{2:X2}' -f $px.R, $px.G, $px.B)
                sample_luma  = [Math]::Round(0.2126 * $px.R + 0.7152 * $px.G + 0.0722 * $px.B, 1)
            } | ConvertTo-Json
        } finally {
            $bmp.Dispose()
        }
    }

    'state' {
        $info = Read-Session -Path $Session
        $configDir = Join-Path $info.data_dir 'config'
        $configs = [ordered]@{}
        if (Test-Path -LiteralPath $configDir -PathType Container) {
            foreach ($f in (Get-ChildItem -LiteralPath $configDir -File | Sort-Object Name)) {
                $configs[$f.Name] = (Get-Content -LiteralPath $f.FullName -Raw -Encoding UTF8).Trim()
            }
        }
        $transcriptsDir = Join-Path $info.data_dir 'transcripts'
        $transcripts = @()
        if (Test-Path -LiteralPath $transcriptsDir -PathType Container) {
            foreach ($d in (Get-ChildItem -LiteralPath $transcriptsDir -Directory | Sort-Object Name)) {
                $metaPath = Join-Path $d.FullName 'metadata.json'
                $vocabPath = Join-Path $d.FullName 'vocabulary.json'
                $meta = if (Test-Path -LiteralPath $metaPath -PathType Leaf) { Get-Content -LiteralPath $metaPath -Raw -Encoding UTF8 | ConvertFrom-Json } else { $null }
                $vocab = if (Test-Path -LiteralPath $vocabPath -PathType Leaf) { @(Get-Content -LiteralPath $vocabPath -Raw -Encoding UTF8 | ConvertFrom-Json) } else { @() }
                $transcripts += [ordered]@{
                    folder     = $d.Name
                    title      = if ($meta) { $meta.title } else { $null }
                    vocab_count = $vocab.Count
                }
            }
        }
        $logTail = @()
        if ($info.log_path -and (Test-Path -LiteralPath $info.log_path -PathType Leaf)) {
            $logTail = @(Get-Content -LiteralPath $info.log_path -Encoding UTF8 | Select-Object -Last 12 | ForEach-Object { [string]$_ })
        }
        [ordered]@{
            run_dir     = $info.run_dir
            config      = $configs
            transcripts = $transcripts
            log_tail    = $logTail
        } | ConvertTo-Json -Depth 6
    }

    'vulkan-probe' {
        $info = Read-Session -Path $Session
        $vulkanPath = Join-Path $info.run_dir 'listenfolio-vulkan.exe'
        $probe = Invoke-NativeCapture -FilePath $vulkanPath -Arguments @('--probe')
        [ordered]@{
            exit_code = $probe.exit_code
            stdout    = @($probe.stdout -split "`r?`n" | Where-Object { $_.Trim() -ne '' })
            stderr    = @($probe.stderr -split "`r?`n" | Where-Object { $_.Trim() -ne '' })
        } | ConvertTo-Json -Depth 4
        if ($probe.exit_code -ne 0) { exit $probe.exit_code }
    }

    'cleanup' {
        $info = Read-Session -Path $Session
        $proc = Get-OwnedProcess -Info $info
        $killed = $false
        if ($proc -and !$proc.HasExited) {
            Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
            $proc.WaitForExit(3000) | Out-Null
            $killed = $true
        }
        Start-Sleep -Milliseconds 250
        $removed = $false
        if ($info.run_dir -and (Test-Path -LiteralPath $info.run_dir -PathType Container)) {
            Remove-Item -LiteralPath $info.run_dir -Recurse -Force -ErrorAction SilentlyContinue
            $removed = !(Test-Path -LiteralPath $info.run_dir)
        }
        [ordered]@{
            action      = 'cleanup'
            pid         = $info.pid
            killed      = $killed
            run_dir     = $info.run_dir
            removed_dir = $removed
        } | ConvertTo-Json
    }
}
