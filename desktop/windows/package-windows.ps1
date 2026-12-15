#Requires -Version 5.1
<#
.SYNOPSIS
  Package desktop/ as a Windows .msi installer and portable .zip archive.
.EXAMPLE
  desktop/windows/package-windows.ps1 -Version v0.1.0 -OutDir desktop/dist
#>
[CmdletBinding()]
param(
    [string]$Version = "",
    [string]$Target = "x86_64-pc-windows-msvc",
    [ValidateSet("release", "dev")]
    [string]$Profile = "release",
    [string]$Binary = "",
    [string]$Icon = "",
    [string]$OutDir = "",
    [switch]$SkipMsi,
    [switch]$SkipZip
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$Root = (Resolve-Path (Join-Path $ScriptDir "..\..")).Path
if ([string]::IsNullOrWhiteSpace($OutDir)) {
    $OutDir = Join-Path $Root "desktop\dist"
}

if ([string]::IsNullOrWhiteSpace($Version)) {
    $CargoToml = Get-Content -Raw -Encoding UTF8 (Join-Path $Root "desktop\Cargo.toml")
    if ($CargoToml -match '(?ms)^\[workspace\.package\]\s*(?:^[^\[]*?\r?\n)*?^version\s*=\s*"([^"]+)"') {
        $Version = $Matches[1]
    } else {
        throw "Could not find [workspace.package] version in desktop/Cargo.toml"
    }
}

$CleanVersion = $Version.Trim().TrimStart('v')
if ([string]::IsNullOrWhiteSpace($CleanVersion)) {
    throw "Invalid -Version: '$Version'"
}

$CoreVersion = ($CleanVersion -split '[-+]')[0]
$VerParts = @($CoreVersion -split '\.')
$Major = if ($VerParts.Count -ge 1 -and $VerParts[0] -match '^\d+$') { [int]$VerParts[0] } else { 0 }
$Minor = if ($VerParts.Count -ge 2 -and $VerParts[1] -match '^\d+$') { [int]$VerParts[1] } else { 0 }
$Patch = if ($VerParts.Count -ge 3 -and $VerParts[2] -match '^\d+$') { [int]$VerParts[2] } else { 0 }
$MsiVersion = "$Major.$Minor.$Patch"

$ArchLabel = switch ($Target) {
    "x86_64-pc-windows-msvc"  { "x64" }
    "aarch64-pc-windows-msvc" { "arm64" }
    default                   { $Target }
}

$WixArch = switch ($Target) {
    "x86_64-pc-windows-msvc"  { "x64" }
    "aarch64-pc-windows-msvc" { "arm64" }
    default                   { "x64" }
}

$BinSubdir = if ($Profile -eq "release") { "release" } else { "debug" }
$StageRoot = Join-Path ([System.IO.Path]::GetTempPath()) ("tp-win-stage-" + [System.Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $StageRoot -Force | Out-Null

try {
    $GeneratedIcon = Join-Path $StageRoot "AppIcon.ico"

    if ([string]::IsNullOrWhiteSpace($Binary)) {
        Write-Host "Building tp-desktop ($Profile, target=$Target, TP_RELEASE_VERSION=$Version)..."
        $CargoArgs = @(
            "build",
            "--manifest-path", (Join-Path $Root "desktop\Cargo.toml"),
            "-p", "tp-desktop",
            "--target", $Target
        )
        if ($Profile -eq "release") {
            $CargoArgs += "--release"
        }

        $prevReleaseVer = $env:TP_RELEASE_VERSION
        $prevAppVer = $env:TP_APP_VERSION
        $prevIconOut = $env:TP_WRITE_ICON_PATH
        try {
            $env:TP_RELEASE_VERSION = $Version
            $env:TP_APP_VERSION = $Version
            $env:TP_WRITE_ICON_PATH = $GeneratedIcon
            & cargo @CargoArgs
            if ($LASTEXITCODE -ne 0) {
                throw "cargo build failed with exit code $LASTEXITCODE"
            }
        } finally {
            $env:TP_RELEASE_VERSION = $prevReleaseVer
            $env:TP_APP_VERSION = $prevAppVer
            $env:TP_WRITE_ICON_PATH = $prevIconOut
        }

        $Binary = Join-Path $Root "desktop\target\$Target\$BinSubdir\tp-desktop.exe"
    }

    if (-not (Test-Path -LiteralPath $Binary -PathType Leaf)) {
        throw "Built binary not found: $Binary"
    }
    $Binary = (Resolve-Path -LiteralPath $Binary).Path

    New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
    $OutDir = (Resolve-Path -LiteralPath $OutDir).Path

    $LicensePath = Join-Path $Root "LICENSE"
    if (-not (Test-Path -LiteralPath $LicensePath -PathType Leaf)) {
        throw "LICENSE file not found: $LicensePath"
    }

    if (-not $SkipZip) {
        $ZipStage = Join-Path $StageRoot "zip\toothpaste"
        New-Item -ItemType Directory -Path $ZipStage -Force | Out-Null
        Copy-Item -LiteralPath $Binary -Destination (Join-Path $ZipStage "tp-desktop.exe") -Force
        Copy-Item -LiteralPath $LicensePath -Destination (Join-Path $ZipStage "LICENSE") -Force

        $ZipPath = Join-Path $OutDir "toothpaste-$Version-windows-$ArchLabel.zip"
        if (Test-Path -LiteralPath $ZipPath) {
            Remove-Item -LiteralPath $ZipPath -Force
        }
        Compress-Archive -Path $ZipStage -DestinationPath $ZipPath -Force
        Write-Host "Packaged portable ZIP: $ZipPath"
    }

    if (-not $SkipMsi) {
        if ([string]::IsNullOrWhiteSpace($Icon)) {
            if (Test-Path -LiteralPath $GeneratedIcon -PathType Leaf) {
                $Icon = $GeneratedIcon
            } else {
                $Candidate = Get-ChildItem -Path (Join-Path $Root "desktop\target\$Target\$BinSubdir\build") `
                    -Filter "AppIcon.ico" -Recurse -ErrorAction SilentlyContinue |
                    Sort-Object LastWriteTime -Descending |
                    Select-Object -First 1
                if ($null -ne $Candidate) {
                    $Icon = $Candidate.FullName
                } else {
                    throw "AppIcon.ico not found. Build with cargo (which generates AppIcon.ico via build.rs) or pass -Icon <path>."
                }
            }
        }
        $Icon = (Resolve-Path -LiteralPath $Icon).Path

        $Candle = Get-Command "candle.exe" -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source -First 1
        $Light = Get-Command "light.exe" -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source -First 1

        if (-not $Candle -or -not $Light) {
            $WixDirs = @()
            if (-not [string]::IsNullOrWhiteSpace($env:WIX)) {
                $WixDirs += (Join-Path $env:WIX "bin")
            }
            $WixDirs += @(
                "${env:ProgramFiles(x86)}\WiX Toolset v3.14\bin",
                "${env:ProgramFiles(x86)}\WiX Toolset v3.11\bin",
                "$env:ProgramFiles\WiX Toolset v3.14\bin"
            )
            foreach ($dir in $WixDirs) {
                $c = Join-Path $dir "candle.exe"
                $l = Join-Path $dir "light.exe"
                if ((Test-Path -LiteralPath $c) -and (Test-Path -LiteralPath $l)) {
                    $Candle = $c
                    $Light = $l
                    break
                }
            }
        }

        if (-not $Candle -or -not $Light) {
            throw "WiX Toolset v3 (candle.exe / light.exe) not found. Install WiX Toolset v3.14 or pass -SkipMsi."
        }

        $WxsPath = Join-Path $ScriptDir "toothpaste.wxs"
        $WixObj = Join-Path $StageRoot "toothpaste.wixobj"
        $MsiPath = Join-Path $OutDir "toothpaste-$Version-windows-$ArchLabel.msi"
        if (Test-Path -LiteralPath $MsiPath) {
            Remove-Item -LiteralPath $MsiPath -Force
        }

        & $Candle -nologo -arch $WixArch `
            "-dProductVersion=$MsiVersion" `
            "-dBinaryPath=$Binary" `
            "-dIconPath=$Icon" `
            "-dLicensePath=$LicensePath" `
            -o $WixObj `
            $WxsPath
        if ($LASTEXITCODE -ne 0) {
            throw "candle.exe failed with exit code $LASTEXITCODE"
        }

        & $Light -nologo -o $MsiPath $WixObj
        if ($LASTEXITCODE -ne 0) {
            throw "light.exe failed with exit code $LASTEXITCODE"
        }

        Write-Host "Packaged MSI installer: $MsiPath"
    }
} finally {
    if (Test-Path -LiteralPath $StageRoot) {
        Remove-Item -LiteralPath $StageRoot -Recurse -Force -ErrorAction SilentlyContinue
    }
}
