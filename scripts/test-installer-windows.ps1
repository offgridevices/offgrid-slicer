# Check the Windows installer (scripts\install-release.ps1) against the zip
# scripts\package-windows.ps1 packed, served from a pretend web site on this
# PC: a first install, an update over it, a download with a wrong
# fingerprint (refused, the installed app left alone), and removal with
# the app's own uninstall.ps1. Installs into a scratch folder, but adds and
# then removes a Start menu entry and an Installed apps entry for this user:
# meant for the CI machine.
#
# Usage: powershell -NoProfile -ExecutionPolicy Bypass -File scripts\test-installer-windows.ps1
# Needs Python (for the pretend web site), which GitHub's Windows runners have.

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2.0
$root = Split-Path -Parent $PSScriptRoot
$targetDir = $env:CARGO_TARGET_DIR
if (-not $targetDir) { $targetDir = Join-Path $root 'target' }
$dist = Join-Path $targetDir 'dist'
$name = (Get-Content -LiteralPath (Join-Path $dist 'version.txt') -TotalCount 1).Trim()
$packed = Join-Path $dist "download\v$name"

$work = Join-Path ([System.IO.Path]::GetTempPath()) "offgrid-installer-test-$PID"
$site = Join-Path $work 'site'
$apps = Join-Path $work 'apps'
New-Item -ItemType Directory -Force -Path (Join-Path $site "download\v$name"), (Join-Path $site 'latest\download'), $apps | Out-Null
Copy-Item -Path (Join-Path $packed '*') -Destination (Join-Path $site "download\v$name")
$list = Join-Path $site 'latest\download\latest.json'
Copy-Item -LiteralPath (Join-Path $packed 'latest-windows.json') -Destination $list

$port = 8000 + (Get-Random -Maximum 900)
$server = Start-Process -FilePath 'python' -ArgumentList @('-m', 'http.server', "$port", '--bind', '127.0.0.1', '--directory', $site) -PassThru -WindowStyle Hidden
$base = "http://127.0.0.1:$port"
$installer = Join-Path $root 'scripts\install-release.ps1'
$dest = Join-Path $apps 'OffGrid Slicer'
$key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\OffGridSlicer'

function Check([bool]$ok, [string]$what) {
    if (-not $ok) { throw "FAILED: $what" }
    Write-Host "ok: $what"
}
function Install([string]$label) {
    Write-Host "---- $label"
    & powershell.exe -NoProfile -ExecutionPolicy Bypass -File $installer -Yes -NoOpen -BaseUrl $base -Prefix $apps | Out-Host
    return $LASTEXITCODE
}

try {
    # Wait for the pretend site.
    for ($i = 0; $i -lt 50; $i++) {
        try { Invoke-WebRequest -UseBasicParsing "$base/latest/download/latest.json" | Out-Null; break } catch { Start-Sleep -Milliseconds 200 }
    }

    Check ((Install 'first install') -eq 0) 'the first install works'
    Check (Test-Path -LiteralPath (Join-Path $dest 'offgrid-slicer.exe')) 'the program is in place'
    Check ((Get-Content -LiteralPath (Join-Path $dest 'version.txt') -TotalCount 1).Trim() -eq $name) "it is version $name"
    foreach ($f in @('install.ps1', 'uninstall.ps1', 'offgrid-slicer.ico', 'fonts\OFL-Archivo.txt')) {
        Check (Test-Path -LiteralPath (Join-Path $dest $f)) "it carries $f"
    }
    Check ((Get-ItemProperty -Path $key).DisplayVersion -eq $name) 'Installed apps lists it with its version'
    $link = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\OffGrid Slicer.lnk'
    Check (Test-Path -LiteralPath $link) 'the Start menu has it'

    # An update over it: a marker file in the old folder must be gone after.
    Set-Content -LiteralPath (Join-Path $dest 'old-marker') -Value 'old'
    Check ((Install 'update over it') -eq 0) 'installing again replaces it'
    Check (-not (Test-Path -LiteralPath (Join-Path $dest 'old-marker'))) 'the old copy was replaced'
    Check (-not (Test-Path -LiteralPath "$dest.old")) 'no old copy is left beside it'

    # A wrong fingerprint: refused, and the installed app stays as it was.
    $good = Get-Content -Raw -LiteralPath $list
    $bad = $good -replace '"sha256": "[0-9a-f]{64}"', ('"sha256": "' + ('0' * 64) + '"')
    [System.IO.File]::WriteAllText($list, $bad)
    Set-Content -LiteralPath (Join-Path $dest 'still-here') -Value 'yes'
    Check ((Install 'wrong fingerprint') -ne 0) 'a download with the wrong fingerprint is refused'
    Check (Test-Path -LiteralPath (Join-Path $dest 'still-here')) 'the installed app was left alone'
    [System.IO.File]::WriteAllText($list, $good)

    # Removal, as Settings > Apps runs it (OFFGRID_SLICER_APPS_DIR points the
    # dev uninstaller at the scratch folder; the copy finds its own folder).
    Write-Host '---- uninstall'
    & powershell.exe -NoProfile -ExecutionPolicy Bypass -File (Join-Path $dest 'uninstall.ps1') | Out-Host
    Check ($LASTEXITCODE -eq 0) 'uninstall.ps1 runs'
    Check (-not (Test-Path -LiteralPath $dest)) 'the app folder is gone'
    Check (-not (Test-Path -LiteralPath $key)) 'Installed apps no longer lists it'
    Check (-not (Test-Path -LiteralPath $link)) 'the Start menu entry is gone'
    Write-Host 'Done: the Windows installer installs, updates, refuses a bad download and uninstalls.'
} finally {
    if ($server -and -not $server.HasExited) { Stop-Process -Id $server.Id -Force }
    if (Test-Path -LiteralPath $key) { Remove-Item -Recurse -Force -LiteralPath $key }
    Remove-Item -Recurse -Force -LiteralPath $work -ErrorAction SilentlyContinue
}
