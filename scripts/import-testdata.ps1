[CmdletBinding()]
param(
    [string]$SourceDir = '',
    [string]$CorpusDir = '',
    [switch]$IncludeAudio,
    [switch]$Force
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$repoRoot = Split-Path -Path $PSScriptRoot -Parent
if ([string]::IsNullOrWhiteSpace($SourceDir)) {
    $SourceDir = Join-Path $repoRoot 'target\release\data\transcripts'
}
if ([string]::IsNullOrWhiteSpace($CorpusDir)) {
    $CorpusDir = Join-Path $repoRoot 'testdata'
}

function ConvertTo-CaseSlug {
    param([Parameter(Mandatory)][string]$Text)
    $chars = New-Object System.Text.StringBuilder
    $lastDash = $false
    foreach ($ch in $Text.ToCharArray()) {
        if (($ch -ge 'a' -and $ch -le 'z') -or ($ch -ge 'A' -and $ch -le 'Z') -or ($ch -ge '0' -and $ch -le '9')) {
            [void]$chars.Append([char]::ToLowerInvariant($ch))
            $lastDash = $false
        } elseif (-not $lastDash -and $chars.Length -gt 0) {
            [void]$chars.Append('-')
            $lastDash = $true
        }
        if ($chars.Length -ge 56) {
            break
        }
    }
    $slug = $chars.ToString().Trim('-')
    if ([string]::IsNullOrWhiteSpace($slug)) {
        return 'case'
    }
    return $slug
}

function Write-Utf8NoBom {
    param(
        [Parameter(Mandatory)][string]$Path,
        [Parameter(Mandatory)][string]$Content
    )
    $utf8 = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText($Path, $Content, $utf8)
}

$resolvedSource = (Resolve-Path -Path $SourceDir -ErrorAction SilentlyContinue)
if (-not $resolvedSource) {
    throw "Source transcripts directory not found: $SourceDir"
}

$casesRoot = Join-Path $CorpusDir 'cases'
New-Item -ItemType Directory -Path $casesRoot -Force | Out-Null

# Index existing imported cases by origin_dir so re-running is idempotent.
$existingByOrigin = @{}
Get-ChildItem -Path $casesRoot -Directory -ErrorAction SilentlyContinue | ForEach-Object {
    $metaPath = Join-Path $_.FullName 'meta.json'
    if (Test-Path $metaPath) {
        try {
            $existingMeta = Get-Content -Path $metaPath -Raw -Encoding UTF8 | ConvertFrom-Json
            if ($existingMeta.PSObject.Properties['origin_dir'] -and -not [string]::IsNullOrWhiteSpace($existingMeta.origin_dir)) {
                $existingByOrigin[$existingMeta.origin_dir] = $_.FullName
            }
        } catch {
            # Ignore malformed third-party metadata files.
        }
    }
}

$imported = 0
$skipped = 0

Get-ChildItem -Path $resolvedSource.Path -Directory | Sort-Object Name | ForEach-Object {
    $entryDir = $_
    $metaSrc = Join-Path $entryDir.FullName 'metadata.json'
    $transcriptSrc = Join-Path $entryDir.FullName 'transcript.json'
    if (-not (Test-Path $metaSrc) -or -not (Test-Path $transcriptSrc)) {
        Write-Warning "Skipping '$($entryDir.Name)': missing metadata.json or transcript.json"
        return
    }

    if ($existingByOrigin.ContainsKey($entryDir.Name) -and -not $Force) {
        Write-Host "  [SKIP] $($entryDir.Name) -> already imported at $($existingByOrigin[$entryDir.Name])"
        $skipped++
        return
    }

    $rawMeta = Get-Content -Path $metaSrc -Raw -Encoding UTF8 | ConvertFrom-Json
    $title = if ($rawMeta.PSObject.Properties['title'] -and -not [string]::IsNullOrWhiteSpace($rawMeta.title)) {
        [string]$rawMeta.title
    } else {
        $entryDir.Name
    }

    $baseSlug = ConvertTo-CaseSlug -Text $title
    $suffixTag = if ($entryDir.Name -match '^transcript-([A-Za-z0-9]+)$') {
        $Matches[1].ToLowerInvariant()
    } else {
        $null
    }

    if ($existingByOrigin.ContainsKey($entryDir.Name)) {
        $destDir = $existingByOrigin[$entryDir.Name]
    } else {
        $candidate = if ($suffixTag) { "$baseSlug-$suffixTag" } else { $baseSlug }
        $destDir = Join-Path $casesRoot $candidate
        $counter = 2
        while (Test-Path $destDir) {
            $destDir = Join-Path $casesRoot "$candidate-$counter"
            $counter++
        }
    }

    New-Item -ItemType Directory -Path $destDir -Force | Out-Null

    $caseMeta = [ordered]@{
        title = $title
        origin = 'history_import'
        needs_paragraphs = $false
        origin_dir = $entryDir.Name
    }
    if ($rawMeta.PSObject.Properties['source_name'] -and $rawMeta.source_name) {
        $caseMeta['source_name'] = $rawMeta.source_name
    }
    if ($rawMeta.PSObject.Properties['source_url'] -and $rawMeta.source_url) {
        $caseMeta['source_url'] = $rawMeta.source_url
    }
    if ($rawMeta.PSObject.Properties['media_type'] -and $rawMeta.media_type) {
        $caseMeta['media_type'] = $rawMeta.media_type
    }
    if ($rawMeta.PSObject.Properties['duration'] -and $rawMeta.duration) {
        $caseMeta['duration'] = $rawMeta.duration
    }
    if ($rawMeta.PSObject.Properties['hints'] -and $rawMeta.hints) {
        $caseMeta['hints'] = $rawMeta.hints
    }
    if ($rawMeta.PSObject.Properties['user_context'] -and $rawMeta.user_context) {
        $caseMeta['user_context'] = $rawMeta.user_context
    }

    $metaJson = $caseMeta | ConvertTo-Json -Depth 12
    Write-Utf8NoBom -Path (Join-Path $destDir 'meta.json') -Content $metaJson
    Copy-Item -Path $transcriptSrc -Destination (Join-Path $destDir 'raw_transcript.json') -Force

    if ($IncludeAudio) {
        $audioSrc = Join-Path $entryDir.FullName 'audio.mp3'
        if (Test-Path $audioSrc) {
            Copy-Item -Path $audioSrc -Destination (Join-Path $destDir 'audio.mp3') -Force
        }
    }

    $slugName = Split-Path -Path $destDir -Leaf
    Write-Host "  [IMPORT] $($entryDir.Name) -> $slugName"
    $imported++
}

Write-Host ""
Write-Host "Done: imported $imported case(s), skipped $skipped existing case(s) into '$casesRoot'."
Write-Host "Run offline regression tests with:"
Write-Host "  cargo test -p listenfolio-transcription --test offline_corpus -- --ignored --nocapture"
