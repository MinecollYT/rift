<#
.SYNOPSIS
  Writes the license texts of every crate linked into rift.exe to one file.
.DESCRIPTION
  MIT, Apache-2.0, BSD and ISC require the copyright and license text to
  ship with binaries. Reads `cargo metadata` for the Windows target, walks the
  non-dev dependencies of rift and copies the LICENSE/COPYING/NOTICE files of
  each crate package. Identical texts are written once. Crates that ship no
  license file get the copyright line from their upstream repository (table
  $copyright below, checked by hand) or, failing that, their Cargo authors.
  Called by release.ps1; also usable on its own.
.PARAMETER OutFile
  Path of the text file to write.
#>
param([Parameter(Mandatory)][string]$OutFile)
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot -Parent)

$json = cargo metadata --format-version 1 --locked --filter-platform x86_64-pc-windows-msvc
if ($LASTEXITCODE -ne 0) { throw "cargo metadata failed (exit $LASTEXITCODE)" }
$meta = $json | ConvertFrom-Json

$packages = @{}
foreach ($p in $meta.packages) { $packages[$p.id] = $p }
$nodes = @{}
foreach ($n in $meta.resolve.nodes) { $nodes[$n.id] = $n }

# Everything reachable from rift over normal and build edges (dev-only edges
# are test code and not shipped).
$root = $meta.resolve.root
$seen = [System.Collections.Generic.HashSet[string]]::new()
$queue = [System.Collections.Generic.Queue[string]]::new()
$queue.Enqueue($root)
while ($queue.Count -gt 0) {
    $id = $queue.Dequeue()
    if (-not $seen.Add($id)) { continue }
    foreach ($d in $nodes[$id].deps) {
        # kind is null for normal dependencies
        if ($d.dep_kinds | Where-Object { $_.kind -ne 'dev' }) { $queue.Enqueue($d.pkg) }
    }
}
[void]$seen.Remove($root)

# Copyright lines for crates whose package has no license file, taken from
# the LICENSE/COPYRIGHT/AUTHORS files in their upstream repositories
# (checked 2026-12). Keyed by crate name.
$copyright = @{
    'accesskit'            = 'Copyright The AccessKit Authors (Matt Campbell, Arnold Loubriat, Google LLC and others, see AUTHORS in the repository)'
    'delegate'             = 'Copyright (c) 2018 The Rust Delegate Crate Developers'
    'lyon_geom'            = 'Copyright (c) 2013 Nicolas Silva'
    'lyon_path'            = 'Copyright (c) 2013 Nicolas Silva'
    'profiling'            = 'Copyright (c) 2020 Philip Degarmo and other contributors'
    'rust-i18n-macro'      = 'Copyright (c) 2021 Longbridge'
    'rust-i18n-support'    = 'Copyright (c) 2021 Longbridge'
    'svg_fmt'              = 'Copyright (c) 2019 Nicolas Silva'
    'taffy'                = 'Copyright (c) 2018 Visly Inc.; Copyright (c) 2026 Taffy Authors'
    'zune-inflate'         = 'Copyright (c) zune-image developers'
}
$copyright['accesskit_consumer'] = $copyright['accesskit']
$copyright['accesskit_windows'] = $copyright['accesskit']
$copyright['profiling-procmacros'] = $copyright['profiling']
# russh, russh-cryptovec, russh-util, pageant: Apache-2.0 text without a
# copyright line upstream; holders per Cargo authors and README.
foreach ($n in 'russh', 'russh-cryptovec', 'russh-util', 'pageant') {
    $copyright[$n] = 'Copyright the russh authors (Pierre-Etienne Meunier, Eugene Pankov and contributors)'
}

$pattern = '^(LICEN[CS]E|COPYING|NOTICE|COPYRIGHT|UNLICENSE)([-_.].*)?$'
$texts = [ordered]@{}   # normalized text -> list of "name version"
$rows = @()
$missing = 0
foreach ($id in ($seen | Sort-Object { $packages[$_].name }, { $packages[$_].version })) {
    $p = $packages[$id]
    $label = "$($p.name) $($p.version)"
    $dir = Split-Path $p.manifest_path -Parent
    $files = @(Get-ChildItem -LiteralPath $dir -File | Where-Object { $_.Name -match $pattern } | Sort-Object Name)
    if ($p.license_file) {
        $lf = Join-Path $dir $p.license_file
        if ((Test-Path -LiteralPath $lf) -and -not ($files | Where-Object { $_.FullName -eq (Resolve-Path -LiteralPath $lf).Path })) {
            $files += Get-Item -LiteralPath $lf
        }
    }
    $license = if ($p.license) { $p.license } elseif ($p.license_file) { "see $($p.license_file)" } else { 'unknown' }
    $refs = @()
    foreach ($f in $files) {
        $text = ([IO.File]::ReadAllText($f.FullName) -replace "`r`n", "`n").Trim()
        if (-not $text) { continue }
        if (-not $texts.Contains($text)) { $texts[$text] = [System.Collections.Generic.List[string]]::new() }
        $texts[$text].Add("$label ($($f.Name))")
        $refs += [array]::IndexOf(@($texts.Keys), $text) + 1
    }
    if (-not $refs) { $missing++ }
    $refText = if ($refs) { 'text ' + (($refs | ForEach-Object { "#$_" }) -join ', ') } else {
        $holder = if ($copyright.ContainsKey($p.name)) { $copyright[$p.name] }
                  elseif ($p.authors) { 'Copyright the ' + $p.name + ' authors: ' + (($p.authors | ForEach-Object { $_ -replace '\s*<[^>]*>', '' }) -join ', ') }
                  else { 'Copyright the ' + $p.name + ' authors' }
        "no license file in the crate package; $holder"
    }
    $rows += "$label  [$license]  $refText  $($p.repository)"
}

$sb = [Text.StringBuilder]::new()
[void]$sb.AppendLine('Third-party software in Rift')
[void]$sb.AppendLine('============================')
[void]$sb.AppendLine('')
[void]$sb.AppendLine('rift.exe statically links the crates below. Each is used under its own')
[void]$sb.AppendLine('license; their copyright notices and license texts follow the list.')
[void]$sb.AppendLine('Rift itself: PolyForm Noncommercial 1.0.0 (LICENSE.txt). See also THIRD_PARTY.md.')
[void]$sb.AppendLine('')
[void]$sb.AppendLine('Crates marked "no license file" did not ship one in their package; they')
[void]$sb.AppendLine('are used under the standard text of the license named in brackets, which')
[void]$sb.AppendLine('appears below (MIT, Apache-2.0, Zlib). Their copyright holders are named')
[void]$sb.AppendLine('in the same line, taken from the upstream repository or the crate authors.')
[void]$sb.AppendLine('')
[void]$sb.AppendLine("Crates ($($rows.Count)):")
foreach ($r in $rows) { [void]$sb.AppendLine("  $r") }
$i = 0
foreach ($t in $texts.Keys) {
    $i++
    [void]$sb.AppendLine('')
    [void]$sb.AppendLine(('-' * 78))
    [void]$sb.AppendLine("Text #$i, from: $($texts[$t] -join ', ')")
    [void]$sb.AppendLine(('-' * 78))
    [void]$sb.AppendLine($t)
}
$out = [IO.Path]::GetFullPath($OutFile)
[IO.File]::WriteAllText($out, ($sb.ToString() -replace "`n", "`r`n" -replace "`r`r`n", "`r`n"), [Text.UTF8Encoding]::new($false))
Write-Host "Wrote $out ($($rows.Count) crates, $($texts.Count) texts, $missing without a license file)"
