#Requires -Version 5.1
<#
.SYNOPSIS
    Sets Rust Explorer as the default folder handler under HKCU (zero Winlogon/WSL changes)
    and creates a Start Menu shortcut ("Rust Explorer") so you can pin it to the Taskbar.
    Fully reversible with -Restore.
#>
[CmdletBinding()]
param(
    [switch]$Restore
)

$ErrorActionPreference = 'Stop'

$RootDir = Split-Path -Parent $PSScriptRoot
$SuiteDir = Split-Path -Parent $RootDir
$ExePath = Join-Path $SuiteDir 'bin\rust-explorer.exe'
$BackupDir = Join-Path $SuiteDir 'backup'
$StartMenuLnk = Join-Path ([Environment]::GetFolderPath('Programs')) 'Rust Explorer.lnk'

function Notify-ShellChange {
    Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class RustExplorerShellNotify {
    [DllImport("shell32.dll")]
    public static extern void SHChangeNotify(uint wEventId, uint uFlags, IntPtr dwItem1, IntPtr dwItem2);
}
"@ -ErrorAction SilentlyContinue
    [RustExplorerShellNotify]::SHChangeNotify(0x08000000, 0x0000, [IntPtr]::Zero, [IntPtr]::Zero)
}

if ($Restore) {
    Remove-Item -Path 'HKCU:\Software\Classes\Folder\shell\open' -Recurse -Force -ErrorAction SilentlyContinue
    Remove-Item -Path 'HKCU:\Software\Classes\Directory\shell\open' -Recurse -Force -ErrorAction SilentlyContinue
    if (Test-Path -LiteralPath $StartMenuLnk) {
        Remove-Item -LiteralPath $StartMenuLnk -Force -ErrorAction SilentlyContinue
    }
    foreach ($f in @('hkcu_folder.reg', 'hkcu_directory.reg')) {
        $bak = Join-Path $BackupDir $f
        if (Test-Path -LiteralPath $bak) {
            & reg.exe import $bak | Out-Null
        }
    }
    Notify-ShellChange
    Write-Host "Restored default Windows File Explorer folder associations."
    exit 0
}

if (-not (Test-Path -LiteralPath $ExePath)) {
    throw "Missing binary: $ExePath. Run scripts/build.sh first."
}

New-Item -ItemType Directory -Path $BackupDir -Force | Out-Null
$bakFolder = Join-Path $BackupDir 'hkcu_folder.reg'
$bakDir = Join-Path $BackupDir 'hkcu_directory.reg'
if ((-not (Test-Path -LiteralPath $bakFolder)) -and (Test-Path 'HKCU:\Software\Classes\Folder')) {
    & reg.exe export 'HKCU\Software\Classes\Folder' $bakFolder /y 2>$null | Out-Null
}
if ((-not (Test-Path -LiteralPath $bakDir)) -and (Test-Path 'HKCU:\Software\Classes\Directory')) {
    & reg.exe export 'HKCU\Software\Classes\Directory' $bakDir /y 2>$null | Out-Null
}

foreach ($base in @('HKCU:\Software\Classes\Folder\shell\open\command', 'HKCU:\Software\Classes\Directory\shell\open\command')) {
    New-Item -Path $base -Force | Out-Null
    Set-ItemProperty -Path $base -Name '(Default)' -Value "`"$ExePath`" `"%1`""
    # Override HKLM's DelegateExecute CLSID so Windows invokes Rust Explorer instead of explorer.exe
    Set-ItemProperty -Path $base -Name 'DelegateExecute' -Value ''
}

$wsh = New-Object -ComObject WScript.Shell
$sc = $wsh.CreateShortcut($StartMenuLnk)
$sc.TargetPath = $ExePath
$sc.WorkingDirectory = Split-Path -Parent $ExePath
$sc.Description = 'Rust Explorer - Lightweight Windows 11-styled File Explorer'
$sc.IconLocation = "$ExePath,0"
$sc.Save()

Notify-ShellChange
Write-Host "Registered Rust Explorer as HKCU folder handler and created Start Menu shortcut."
Write-Host "Pin 'Rust Explorer' to your Taskbar or run: Start-Process '$ExePath'"
