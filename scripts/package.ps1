<#
.SYNOPSIS
    Builds the release binary and packs it into a zip file in dist\.

.DESCRIPTION
    The zip contains textshot.exe, README.md, LICENSE and an empty portable.flag (settings are then stored next
    to the executable; delete the file to store them in %APPDATA%\TextShot instead). A SHA-256 file is written
    next to the zip.

.PARAMETER SkipBuild
    Pack the existing target\release\textshot.exe without building.
#>
[CmdletBinding()]
param(
    [switch]$SkipBuild
)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path

$versionLine = Select-String -Path (Join-Path $root 'Cargo.toml') -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1
if (-not $versionLine) { throw 'Cannot read the version from Cargo.toml' }
$version = $versionLine.Matches[0].Groups[1].Value

Push-Location $root
try {
    if (-not $SkipBuild) {
        cargo build --release
        if ($LASTEXITCODE -ne 0) { throw "cargo build failed with exit code $LASTEXITCODE" }
    }
    $exe = Join-Path $root 'target\release\textshot.exe'
    if (-not (Test-Path $exe)) { throw "$exe does not exist; run without -SkipBuild" }

    $name = "textshot-$version-windows-x64"
    $dist = Join-Path $root 'dist'
    $stage = Join-Path $dist $name
    if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
    New-Item -ItemType Directory -Force -Path $stage | Out-Null

    Copy-Item $exe (Join-Path $stage 'textshot.exe')
    Copy-Item (Join-Path $root 'README.md') $stage
    Copy-Item (Join-Path $root 'LICENSE') $stage
    New-Item -ItemType File -Path (Join-Path $stage 'portable.flag') | Out-Null

    $zip = Join-Path $dist "$name.zip"
    if (Test-Path $zip) { Remove-Item -Force $zip }
    Compress-Archive -Path (Join-Path $stage '*') -DestinationPath $zip
    Remove-Item -Recurse -Force $stage

    $hash = (Get-FileHash -Algorithm SHA256 $zip).Hash.ToLowerInvariant()
    Set-Content -Path "$zip.sha256" -Value "$hash  $name.zip" -Encoding ascii

    Write-Host "Created $zip"
    Write-Host "SHA-256 $hash"
}
finally {
    Pop-Location
}
