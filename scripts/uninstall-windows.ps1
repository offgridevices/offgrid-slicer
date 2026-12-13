# Remove OffGrid Slicer from Windows: what scripts\install-windows.ps1 put
# there, and nothing else. Your settings, profiles and logs stay, unless
# you add -RemoveSettings.
# Usage (Command Prompt, in this folder): make uninstall

param([switch]$RemoveSettings)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2.0

$appName = 'OffGrid Slicer'
$destDir = $env:OFFGRID_SLICER_APPS_DIR
if (-not $destDir) { $destDir = Join-Path $env:LOCALAPPDATA 'Programs' }
$dest = Join-Path $destDir $appName
$destExe = Join-Path $dest 'offgrid-slicer.exe'

$running = @(Get-Process -Name 'offgrid-slicer' -ErrorAction SilentlyContinue |
    Where-Object { $_.Path -and ($_.Path -eq $destExe) })
if ($running.Count -gt 0) {
    Write-Host 'OffGrid Slicer is open. Close it, then run make uninstall again.' -ForegroundColor Red
    exit 1
}

function Gone([string]$path, [string]$what) {
    if (Test-Path $path) {
        Remove-Item -Recurse -Force $path
        Write-Host "Removed $what"
    }
}

Gone $dest "the app ($dest)"
Gone "$dest.new" 'a half-finished install'
Gone (Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\$appName.lnk") 'the Start menu entry'
Gone (Join-Path ([Environment]::GetFolderPath('Desktop')) "$appName.lnk") 'the desktop shortcut'

# "Open with OffGrid Slicer": our own entry, and our name in each file type's
# Open with list (other apps' names there stay).
$progId = 'OffGridSlicer.Model'
$classes = 'HKCU:\Software\Classes'
Gone "$classes\$progId" '"Open with OffGrid Slicer"'
foreach ($t in @('.stl', '.obj', '.3mf', '.rsproj')) {
    $list = "$classes\$t\OpenWithProgids"
    if ((Test-Path $list) -and (Get-ItemProperty -Path $list -Name $progId -ErrorAction SilentlyContinue)) {
        Remove-ItemProperty -Path $list -Name $progId
    }
}

if ($RemoveSettings) {
    Gone (Join-Path $env:APPDATA $appName) 'your settings and profiles'
    Gone (Join-Path $env:LOCALAPPDATA "$appName\Logs") 'the log files'
} else {
    Write-Host "Your settings and profiles stay in $(Join-Path $env:APPDATA $appName)."
}
Write-Host 'Done.' -ForegroundColor Green
