param(
    [string] $ReleaseDirectory = (Join-Path $PSScriptRoot '..\target\release')
)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem
$encoding = [Text.Encoding]::GetEncoding(28591)
$profilePattern = '(?i)(?:[A-Z]:[\\/]+Users[\\/]+|/(?:Users|home)/)(?<user>[^\\/\x00-\x20"<>:]+)[\\/]'
$credentialPattern = '(?i)-----BEGIN (?:[A-Z0-9]+ )*PRIVATE KEY-----|\b(?:sk-(?:proj-|svcacct-|ant-)?[a-z0-9_-]{22,}|gh[pousr]_[a-z0-9]{30,}|github_pat_[a-z0-9_]{45,}|hf_[a-z0-9]{30,}|(?:AKIA|ASIA)[A-Z0-9]{16}|AIza[a-z0-9_-]{35}|xox[baprs]-[a-z0-9-]{12,})\b|https?://[^/\s@:"<>]+:[^/\s@"<>]+@'
$allowedProfiles = @('Public', 'Default')
if ($env:GITHUB_ACTIONS -eq 'true') {
    $allowedProfiles += Split-Path -Leaf $env:USERPROFILE
}

function Confirm-BinaryBytes {
    param([string] $Label, [byte[]] $Bytes, [int] $Length)

    if ($Length -lt 2 -or $Bytes[0] -ne 0x4d -or $Bytes[1] -ne 0x5a) {
        throw "$Label is missing the Windows executable signature."
    }
    $ascii = $encoding.GetString($Bytes, 0, $Length)
    foreach ($content in @($ascii, [Text.Encoding]::Unicode.GetString($Bytes, 0, $Length), [Text.Encoding]::Unicode.GetString($Bytes, 1, $Length - 1))) {
        foreach ($match in [regex]::Matches($content, $profilePattern)) {
            if ($match.Groups['user'].Value -notin $allowedProfiles) {
                throw "$Label contains a user profile path."
            }
        }
        if ($content -match $credentialPattern) {
            throw "$Label contains a possible credential."
        }
    }
}

function Confirm-Archive {
    param([string] $Name, [string[]] $ExpectedEntries)

    $path = Join-Path $ReleaseDirectory $Name
    $archive = [IO.Compression.ZipFile]::OpenRead($path)
    try {
        if ($archive.Entries.Count -ne $ExpectedEntries.Count -or (
            Compare-Object -ReferenceObject $ExpectedEntries -DifferenceObject $archive.Entries.FullName -CaseSensitive
        )) {
            throw "$Name contains unexpected entries."
        }

        foreach ($entry in $archive.Entries) {
            $stream = $entry.Open()
            $buffer = [IO.MemoryStream]::new()
            try {
                $stream.CopyTo($buffer)
                $bytes = $buffer.GetBuffer()
                $length = [int]$buffer.Length
                Confirm-BinaryBytes -Label "$Name / $($entry.Name)" -Bytes $bytes -Length $length
            } finally {
                $stream.Dispose()
                $buffer.Dispose()
            }
        }
    } finally {
        $archive.Dispose()
    }
}

Confirm-Archive -Name 'listenfolio-windows-x64.zip' -ExpectedEntries @(
    'listenfolio.exe', 'msvcp140.dll', 'vcruntime140.dll', 'vcruntime140_1.dll'
)
Write-Output 'Windows package passed the contents and privacy checks.'
