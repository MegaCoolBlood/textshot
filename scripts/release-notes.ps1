<#
.SYNOPSIS
    Prints the CHANGELOG.md section of a version, used as the text of its GitHub release.

.DESCRIPTION
    Returns the lines between "## [<Version>]" and the next "## [" heading. Fails when the section is missing
    or empty, so a release cannot be published without its notes.

.PARAMETER Version
    The version without the leading v, e.g. 0.2.0.

.PARAMETER OutFile
    Write the notes to this file (UTF-8 without BOM) instead of the output.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Version,
    [string]$OutFile
)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$lines = Get-Content -Path (Join-Path $root 'CHANGELOG.md') -Encoding utf8

$heading = '^## \[' + [regex]::Escape($Version) + '\]'
$start = -1
for ($i = 0; $i -lt $lines.Count; $i++) {
    if ($lines[$i] -match $heading) { $start = $i + 1; break }
}
if ($start -lt 0) { throw "CHANGELOG.md has no section '## [$Version]'" }

$end = $lines.Count
for ($i = $start; $i -lt $lines.Count; $i++) {
    if ($lines[$i] -match '^## \[') { $end = $i; break }
}
if ($end -le $start) { throw "The section '## [$Version]' of CHANGELOG.md is empty" }
$notes = ($lines[$start..($end - 1)] -join "`n").Trim()
if (-not $notes) { throw "The section '## [$Version]' of CHANGELOG.md is empty" }

if ($OutFile) {
    [System.IO.File]::WriteAllText($OutFile, "$notes`n", (New-Object System.Text.UTF8Encoding $false))
}
else {
    $notes
}
