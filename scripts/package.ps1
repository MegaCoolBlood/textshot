<#
.SYNOPSIS
    Builds the release binary and packs it into a zip file in dist\.

.DESCRIPTION
    The zip contains textshot.exe, README.md, LICENSE and an empty portable.flag (settings are then stored next
    to the executable; delete the file to store them in %APPDATA%\TextShot instead). A SHA-256 file is written
    next to the zip.

    For the automatic update the script also writes dist\textshot.exe and dist\update.toml, the manifest that
    installed copies download from the latest GitHub release: the version, the address of textshot.exe in the
    release of tag v<version>, and its SHA-256.

    The build honours CARGO_TARGET_DIR (default: target).

.PARAMETER SkipBuild
    Pack the existing release textshot.exe without building.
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
$repositoryLine = Select-String -Path (Join-Path $root 'Cargo.toml') -Pattern '^repository\s*=\s*"([^"]+)"' | Select-Object -First 1
if (-not $repositoryLine) { throw 'Cannot read the repository from Cargo.toml' }
$repository = $repositoryLine.Matches[0].Groups[1].Value.TrimEnd('/')
$targetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }

Push-Location $root
try {
    if (-not $SkipBuild) {
        # rustup adds this folder to the PATH of new shells only; a shell opened before the
        # installation (or an editor terminal) does not have it yet.
        if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
            $cargoBin = Join-Path $env:USERPROFILE '.cargo\bin'
            if (Test-Path (Join-Path $cargoBin 'cargo.exe')) {
                $env:Path = "$cargoBin;$env:Path"
            }
            else {
                throw 'cargo was not found. Install Rust from https://rustup.rs and open a new shell.'
            }
        }
        cargo build --release
        if ($LASTEXITCODE -ne 0) { throw "cargo build failed with exit code $LASTEXITCODE" }
    }
    $exe = Join-Path $targetDir 'release\textshot.exe'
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

    $releaseExe = Join-Path $dist 'textshot.exe'
    Copy-Item $exe $releaseExe -Force
    $exeHash = (Get-FileHash -Algorithm SHA256 $releaseExe).Hash.ToLowerInvariant()
    $manifest = @(
        "version = `"$version`""
        "url = `"$repository/releases/download/v$version/textshot.exe`""
        "sha256 = `"$exeHash`""
    )
    Set-Content -Path (Join-Path $dist 'update.toml') -Value $manifest -Encoding ascii

    Write-Host "Created $zip"
    Write-Host "SHA-256 $hash"
    Write-Host "Created $releaseExe and update.toml (SHA-256 $exeHash)"
}
finally {
    Pop-Location
}
