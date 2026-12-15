#Requires -Version 5.1
<#
.SYNOPSIS
  Verify packaged Windows .msi installer and portable .zip artifacts.
.EXAMPLE
  desktop/windows/verify-package.ps1 -ZipPath desktop/dist/toothpaste-0.1.0-windows-x64.zip -MsiPath desktop/dist/toothpaste-0.1.0-windows-x64.msi -ExpectedVersion 0.1.0 -ExpectedSubsystem gui
#>
[CmdletBinding()]
param(
    [string]$ZipPath = "",
    [string]$MsiPath = "",
    [string]$BinaryPath = "",
    [string]$ExpectedVersion = "",
    [ValidateSet("", "gui", "console")]
    [string]$ExpectedSubsystem = "",
    [switch]$StructureOnly
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

if ([string]::IsNullOrWhiteSpace($ZipPath) -and [string]::IsNullOrWhiteSpace($MsiPath) -and [string]::IsNullOrWhiteSpace($BinaryPath)) {
    throw "Provide at least one of -ZipPath, -MsiPath, or -BinaryPath."
}

Add-Type -AssemblyName System.IO.Compression.FileSystem

$TempDir = Join-Path ([System.IO.Path]::GetTempPath()) ("tp-win-verify-" + [System.Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $TempDir -Force | Out-Null

function Test-PeBinary {
    param(
        [string]$Path,
        [string]$WantVersion,
        [string]$WantSubsystem
    )

    $bytes = [System.IO.File]::ReadAllBytes($Path)
    if ($bytes.Length -lt 64 -or $bytes[0] -ne 0x4D -or $bytes[1] -ne 0x5A) {
        throw "Invalid PE executable (missing MZ header): $Path"
    }
    $peOffset = [BitConverter]::ToInt32($bytes, 0x3C)
    if ($peOffset -lt 0 -or ($peOffset + 24) -gt $bytes.Length) {
        throw "Invalid PE header offset in $Path"
    }
    if ($bytes[$peOffset] -ne 0x50 -or $bytes[$peOffset + 1] -ne 0x45 -or $bytes[$peOffset + 2] -ne 0 -or $bytes[$peOffset + 3] -ne 0) {
        throw "Missing PE signature in $Path"
    }

    $machine = [BitConverter]::ToUInt16($bytes, $peOffset + 4)
    if ($machine -ne 0x8664) {
        throw ("Unexpected PE machine architecture: 0x{0:X4} (expected 0x8664 / x64)" -f $machine)
    }

    $optOffset = $peOffset + 24
    $optMagic = [BitConverter]::ToUInt16($bytes, $optOffset)
    if ($optMagic -ne 0x20B) {
        throw ("Unexpected PE optional header magic: 0x{0:X4} (expected 0x020B / PE32+)" -f $optMagic)
    }
    $subsystem = [BitConverter]::ToUInt16($bytes, $optOffset + 68)
    if ($WantSubsystem -eq "gui" -and $subsystem -ne 2) {
        throw "Expected Windows GUI subsystem (2), got $subsystem for $Path"
    }
    if ($WantSubsystem -eq "console" -and $subsystem -ne 3) {
        throw "Expected Windows Console subsystem (3), got $subsystem for $Path"
    }

    $verInfo = [System.Diagnostics.FileVersionInfo]::GetVersionInfo($Path)
    if ($verInfo.ProductName -ne "toothpaste") {
        throw "Unexpected executable ProductName: '$($verInfo.ProductName)' (expected 'toothpaste')"
    }
    if (-not [string]::IsNullOrWhiteSpace($WantVersion)) {
        $cleanWant = $WantVersion.Trim().TrimStart('v')
        if ([string]::IsNullOrWhiteSpace($verInfo.ProductVersion) -or -not $verInfo.ProductVersion.StartsWith($cleanWant)) {
            throw "Unexpected executable ProductVersion: '$($verInfo.ProductVersion)' (expected prefix '$cleanWant')"
        }
    }
}

try {
    $ExeToInspect = $BinaryPath

    if (-not [string]::IsNullOrWhiteSpace($ZipPath)) {
        if (-not (Test-Path -LiteralPath $ZipPath -PathType Leaf)) {
            throw "ZIP archive not found: $ZipPath"
        }
        $zipInfo = Get-Item -LiteralPath $ZipPath
        if ($zipInfo.Length -le 0) {
            throw "ZIP archive is empty: $ZipPath"
        }

        $zip = [System.IO.Compression.ZipFile]::OpenRead($ZipPath)
        try {
            $exeEntry = $zip.Entries | Where-Object { $_.FullName -replace '\\', '/' -eq 'toothpaste/tp-desktop.exe' } | Select-Object -First 1
            if ($null -eq $exeEntry -or $exeEntry.Length -le 0) {
                throw "ZIP archive missing non-empty toothpaste/tp-desktop.exe: $ZipPath"
            }
            $licEntry = $zip.Entries | Where-Object { $_.FullName -replace '\\', '/' -eq 'toothpaste/LICENSE' } | Select-Object -First 1
            if ($null -eq $licEntry -or $licEntry.Length -le 0) {
                throw "ZIP archive missing toothpaste/LICENSE: $ZipPath"
            }
            if ([string]::IsNullOrWhiteSpace($ExeToInspect)) {
                $ExtractedExe = Join-Path $TempDir "tp-desktop.exe"
                [System.IO.Compression.ZipFileExtensions]::ExtractToFile($exeEntry, $ExtractedExe, $true)
                $ExeToInspect = $ExtractedExe
            }
        } finally {
            $zip.Dispose()
        }
    }

    if (-not $StructureOnly -and -not [string]::IsNullOrWhiteSpace($ExeToInspect)) {
        Test-PeBinary -Path $ExeToInspect -WantVersion $ExpectedVersion -WantSubsystem $ExpectedSubsystem
    }

    if (-not [string]::IsNullOrWhiteSpace($MsiPath)) {
        if (-not (Test-Path -LiteralPath $MsiPath -PathType Leaf)) {
            throw "MSI installer not found: $MsiPath"
        }
        $msiInfo = Get-Item -LiteralPath $MsiPath
        if ($msiInfo.Length -lt 8) {
            throw "MSI installer is empty or truncated: $MsiPath"
        }
        $header = New-Object byte[] 8
        $fs = [System.IO.File]::OpenRead($MsiPath)
        try {
            [void]$fs.Read($header, 0, 8)
        } finally {
            $fs.Dispose()
        }
        $oleMagic = [byte[]](0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1)
        for ($i = 0; $i -lt 8; $i++) {
            if ($header[$i] -ne $oleMagic[$i]) {
                throw "MSI file does not have a valid OLE2 compound document header: $MsiPath"
            }
        }

        if (-not $StructureOnly) {
            $installer = $null
            $db = $null
            $view = $null
            $props = @{}
            try {
                $installer = New-Object -ComObject WindowsInstaller.Installer
                $db = $installer.GetType().InvokeMember("OpenDatabase", "InvokeMethod", $null, $installer, @((Resolve-Path -LiteralPath $MsiPath).Path, 0))
                $view = $db.GetType().InvokeMember("OpenView", "InvokeMethod", $null, $db, @("SELECT Property, Value FROM Property"))
                $view.GetType().InvokeMember("Execute", "InvokeMethod", $null, $view, $null)
                while ($true) {
                    $rec = $view.GetType().InvokeMember("Fetch", "InvokeMethod", $null, $view, $null)
                    if ($null -eq $rec) { break }
                    try {
                        $k = $rec.GetType().InvokeMember("StringData", "GetProperty", $null, $rec, @(1))
                        $v = $rec.GetType().InvokeMember("StringData", "GetProperty", $null, $rec, @(2))
                        $props[$k] = $v
                    } finally {
                        [void][System.Runtime.InteropServices.Marshal]::FinalReleaseComObject($rec)
                    }
                }
                $view.GetType().InvokeMember("Close", "InvokeMethod", $null, $view, $null)
            } finally {
                if ($null -ne $view) { [void][System.Runtime.InteropServices.Marshal]::FinalReleaseComObject($view) }
                if ($null -ne $db) { [void][System.Runtime.InteropServices.Marshal]::FinalReleaseComObject($db) }
                if ($null -ne $installer) { [void][System.Runtime.InteropServices.Marshal]::FinalReleaseComObject($installer) }
                [GC]::Collect()
                [GC]::WaitForPendingFinalizers()
            }

            if ($props["ProductName"] -ne "toothpaste") {
                throw "MSI ProductName mismatch: expected 'toothpaste', got '$($props["ProductName"])'"
            }
            if ($props["Manufacturer"] -ne "toothpaste") {
                throw "MSI Manufacturer mismatch: expected 'toothpaste', got '$($props["Manufacturer"])'"
            }
            if (-not [string]::IsNullOrWhiteSpace($ExpectedVersion)) {
                $coreWant = ($ExpectedVersion.Trim().TrimStart('v') -split '[-+]')[0]
                $parts = @($coreWant -split '\.')
                $m0 = if ($parts.Count -ge 1 -and $parts[0] -match '^\d+$') { [int]$parts[0] } else { 0 }
                $m1 = if ($parts.Count -ge 2 -and $parts[1] -match '^\d+$') { [int]$parts[1] } else { 0 }
                $m2 = if ($parts.Count -ge 3 -and $parts[2] -match '^\d+$') { [int]$parts[2] } else { 0 }
                $wantMsiVer = "$m0.$m1.$m2"
                if ($props["ProductVersion"] -ne $wantMsiVer) {
                    throw "MSI ProductVersion mismatch: expected '$wantMsiVer', got '$($props["ProductVersion"])'"
                }
            }
        }
    }

    Write-Host "Verified Windows desktop package(s)."
} finally {
    if (Test-Path -LiteralPath $TempDir) {
        Remove-Item -LiteralPath $TempDir -Recurse -Force -ErrorAction SilentlyContinue
    }
}
