#Requires -Version 5.1
<#
.SYNOPSIS
    Integrates Rust Taskbar into Windows 11 (HKCU-only, zero admin, zero WSL changes):
      - Adds Rust Taskbar auto-start on login (HKCU Run + Startup folder shortcut)
      - Creates a Start Menu shortcut ("Rust Taskbar") with embedded icon
    Fully reversible with -Restore (stops rust-taskbar.exe, restores native taskbar & shell hosts,
    and removes all HKCU startup entries).
#>
[CmdletBinding()]
param(
    [switch]$Restore
)

$ErrorActionPreference = 'Stop'

$RootDir = Split-Path -Parent $PSScriptRoot
$SuiteDir = Split-Path -Parent $RootDir
$ExePath = Join-Path $SuiteDir 'bin\rust-taskbar.exe'
$StartMenuLnk = Join-Path ([Environment]::GetFolderPath('Programs')) 'Rust Taskbar.lnk'
$StartupLnk = Join-Path ([Environment]::GetFolderPath('Startup')) 'Rust Taskbar.lnk'
$RunKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'

if ($Restore) {
    Get-Process -Name 'rust-taskbar' -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
    if (Test-Path -LiteralPath $ExePath) {
        try {
            & $ExePath --restore-native | Out-Null
        } catch {}
    }
    Remove-ItemProperty -Path $RunKey -Name 'RustTaskbar' -ErrorAction SilentlyContinue
    foreach ($lnk in @($StartMenuLnk, $StartupLnk)) {
        if (Test-Path -LiteralPath $lnk) {
            Remove-Item -LiteralPath $lnk -Force -ErrorAction SilentlyContinue
        }
    }
    Write-Host "Restored native Windows Taskbar and removed Rust Taskbar auto-start."
    exit 0
}

if (-not (Test-Path -LiteralPath $ExePath)) {
    throw "Missing binary: $ExePath. Run scripts/build.sh first."
}

New-Item -Path $RunKey -Force | Out-Null
Set-ItemProperty -Path $RunKey -Name 'RustTaskbar' -Value "`"$ExePath`""

$wsh = New-Object -ComObject WScript.Shell
foreach ($lnkPath in @($StartMenuLnk, $StartupLnk)) {
    $sc = $wsh.CreateShortcut($lnkPath)
    $sc.TargetPath = $ExePath
    $sc.WorkingDirectory = Split-Path -Parent $ExePath
    $sc.Description = 'Rust Taskbar - Lightweight Windows 11 Taskbar & Shell Flyouts'
    $sc.IconLocation = "$ExePath,0"
    $sc.Save()
}

Write-Host "Rust Taskbar integrated cleanly (HKCU-only). Launch now with: Start-Process '$ExePath'"
