#requires -Version 5.1
<#
.SYNOPSIS
  Free disk space by deleting build output that is only a cache. Started by tidy.bat.

.DESCRIPTION
  Default: removes what cargo and the tools regenerate on demand and that is rarely reused:
    target\<triple>\      the Linux and macOS check builds tools\xlint\lint-all.sh makes
    target\tmp            cargo's scratch folder
    target\*\incremental  incremental compilation caches (often the largest part of target)
    dist\                 staged packages from tools\package.ps1
    __pycache__ folders and stray *.tmp / .music-render-* leftovers in the checkout

  -Deep also removes the whole target\ folder (a full `cargo clean`: the next build compiles
  everything again) and .cache\ (the local content cache; rebuild it with `ffe-tools build-data`).

  Also by default: old experiment builds (target\debug, target\hyperspace-depth, target\city,
  target\reports, target\city-import) and the scratch output in .cache\ (everything except
  .cache\ui11, the content cache the tests read). target\release is kept.

  Never touched: game\, saves\, recordings\, FMVs\, extracted\, music.bin, .cache\ui11, the sources and git.

  -Preview only lists what would go and how much space it would free.
#>
param(
    [switch]$Deep,
    [switch]$Preview
)

$ErrorActionPreference = 'Continue'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

# A folder's size in bytes. robocopy lists without copying and copes with the long paths
# deep inside target\; null when its summary cannot be read.
function Get-FolderBytes([string]$path) {
    $empty = Join-Path $env:TEMP 'ffe-tidy-empty'
    New-Item -ItemType Directory -Force $empty | Out-Null
    # /XJ skips junctions: .cache\perf-audit-*\ holds junctions into the real assets\ folder.
    $summary = robocopy $path $empty /L /E /XJ /NFL /NDL /NJH /NP /BYTES /R:0 /W:0 2>$null |
        Where-Object { $_ -match '^\s*Bytes\s*:' } | Select-Object -First 1
    if ($summary -and $summary -match ':\s*(\d+)') { return [int64]$Matches[1] }
    return $null
}

# Removes the junctions and symbolic links inside a folder, but never descends into them, so
# the recursive delete that follows cannot reach the folders they point to (the game's assets).
function Remove-LinksInside([string]$path) {
    $pending = [System.Collections.Generic.Stack[string]]::new()
    $pending.Push($path)
    while ($pending.Count -gt 0) {
        $dir = $pending.Pop()
        Get-ChildItem -LiteralPath $dir -Directory -Force -ErrorAction SilentlyContinue | ForEach-Object {
            if ($_.Attributes -band [IO.FileAttributes]::ReparsePoint) {
                # rmdir without /S removes the link only.
                cmd /c rmdir ('"' + $_.FullName + '"') 2>$null
            }
            else { $pending.Push($_.FullName) }
        }
    }
}

function Format-Size($bytes) {
    if ($null -eq $bytes) { return 'unknown size' }
    if ($bytes -ge 1GB) { return ('{0:N1} GB' -f ($bytes / 1GB)) }
    if ($bytes -ge 1MB) { return ('{0:N0} MB' -f ($bytes / 1MB)) }
    return ('{0:N0} KB' -f ($bytes / 1KB))
}

# Whether a program from this checkout is running (its files would be locked).
$running = Get-Process -ErrorAction SilentlyContinue |
    Where-Object { $_.Path -and $_.Path.StartsWith($root, [StringComparison]::OrdinalIgnoreCase) }
if ($running) {
    Write-Host ('Note: {0} is running from this folder; its files stay.' -f
        (($running | ForEach-Object { $_.ProcessName } | Sort-Object -Unique) -join ', ')) -ForegroundColor Yellow
}

# What to remove: folders first, then loose files.
$folders = [System.Collections.Generic.List[string]]::new()
if ($Deep) {
    foreach ($name in 'target', '.cache') { $folders.Add($name) }
}
else {
    if (Test-Path target) {
        # Cross-compile check builds: any target\<triple> folder (a name holding dashes).
        Get-ChildItem target -Directory -Force |
            Where-Object { $_.Name -match '^[a-z0-9_]+-[a-z0-9_]+-' } |
            ForEach-Object { $folders.Add("target\$($_.Name)") }
        if (Test-Path target\tmp) { $folders.Add('target\tmp') }
        # Incremental caches of the host profiles and of any cross target left.
        Get-ChildItem target -Directory -Force | ForEach-Object {
            $inc = Join-Path $_.FullName 'incremental'
            if (Test-Path $inc) { $folders.Add("target\$($_.Name)\incremental") }
        }
    }
    if (Test-Path dist) { $folders.Add('dist') }
    # Old experiment builds under target\: a debug build and profiling or benchmark output.
    foreach ($name in 'debug', 'hyperspace-depth', 'city', 'reports', 'city-import') {
        if (Test-Path "target\$name") { $folders.Add("target\$name") }
    }
    # .cache\ holds scratch output (screenshots, logs, old check copies and backups). Its
    # content cache ui11\ is read by the tests, so it stays.
    if (Test-Path .cache) {
        Get-ChildItem .cache -Directory -Force | Where-Object { $_.Name -ne 'ui11' } | ForEach-Object {
            $folders.Add(".cache\$($_.Name)")
        }
    }
}
# Python bytecode caches anywhere in the sources (never inside target or game folders).
Get-ChildItem -Path crates, tools, ci, dashboard -Recurse -Directory -Force -Filter '__pycache__' `
    -ErrorAction SilentlyContinue | ForEach-Object {
    $folders.Add($_.FullName.Substring($root.Length + 1))
}
# Leftovers of an interrupted music render or download.
Get-ChildItem -Force -Directory -Filter '.music-render-*' -ErrorAction SilentlyContinue |
    ForEach-Object { $folders.Add($_.Name) }
$files = @(Get-ChildItem -Force -File -ErrorAction SilentlyContinue |
    Where-Object { $_.Name -like '*.tmp' -or $_.Name -like '.music-bin-*.tmp' })
# Loose scratch files in .cache\ (not the default run's concern under -Deep, which removes it all).
if (-not $Deep -and (Test-Path .cache)) {
    $files += @(Get-ChildItem .cache -File -Force -ErrorAction SilentlyContinue)
}

$freed = [int64]0
$count = 0
foreach ($folder in ($folders | Select-Object -Unique)) {
    if (-not (Test-Path $folder)) { continue }
    $size = Get-FolderBytes (Join-Path $root $folder)
    $label = '{0,-48} {1}' -f $folder, (Format-Size $size)
    if ($Preview) {
        Write-Host "would remove  $label"
    }
    else {
        Write-Host "removing      $label"
        Remove-LinksInside (Join-Path $root $folder)
        # rd copes with long paths and read-only files where Remove-Item can stumble.
        cmd /c rd /s /q ('"\\?\' + (Join-Path $root $folder) + '"') 2>$null
        if (Test-Path $folder) {
            Write-Host "              not everything could be removed (in use?): $folder" -ForegroundColor Yellow
            continue
        }
    }
    if ($size) { $freed += $size }
    $count++
}
foreach ($file in $files) {
    $label = '{0,-48} {1}' -f $file.Name, (Format-Size $file.Length)
    if ($Preview) { Write-Host "would remove  $label" }
    else {
        Write-Host "removing      $label"
        Remove-Item -LiteralPath $file.FullName -Force -ErrorAction SilentlyContinue
        if (Test-Path -LiteralPath $file.FullName) { continue }
    }
    $freed += $file.Length
    $count++
}

Write-Host ''
if ($count -eq 0) {
    Write-Host 'Nothing to tidy.'
}
elseif ($Preview) {
    Write-Host ("Would free about {0} in {1} item(s). Run tidy.bat without -Preview to do it." -f (Format-Size $freed), $count)
}
else {
    Write-Host ("Freed about {0} from {1} item(s)." -f (Format-Size $freed), $count)
}
if (-not $Deep) {
    Write-Host 'For a full clean (all of target\ and .cache\), run: tidy.bat -Deep'
}
