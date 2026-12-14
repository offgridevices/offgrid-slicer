# Pack the built OffGrid Slicer for other Windows PCs: one zip with the app
# folder inside, its fingerprint, and the Windows line of the version list,
# in target\dist as the web site serves them. Uploads nothing.
#
# Usage (after `cargo build --release -p offgrid-slicer`):
#   make package                 from Command Prompt in the repository
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package-windows.ps1
#
# Makes, for release <name> (OFFGRID_SLICER_RELEASE, else the version):
#   target\dist\version.txt                                         <name>
#   target\dist\download\v<name>\OffGrid-Slicer-windows-x86_64.zip  the app
#   target\dist\download\v<name>\OffGrid-Slicer-windows-x86_64.zip.sha256
#   target\dist\download\v<name>\windows.json                       its latest.json line
#   target\dist\download\v<name>\latest-windows.json               a version list of only it
#
# The zip holds one folder, "OffGrid Slicer", laid out as make install puts
# it in %LOCALAPPDATA%\Programs: offgrid-slicer.exe, offgrid-slicer.ico,
# fonts\ (Archivo and its licence), version.txt, LICENSE.txt and
# THIRD-PARTY-NOTICES.txt, uninstall.ps1 (what
# Settings > Apps > Installed apps runs) and install.ps1: the release
# installer the app runs to update itself, site\install.ps1 (or
# the file OFFGRID_SLICER_INSTALLER names) with the releases address
# OFFGRID_SLICER_RELEASES_URL written in, when that is set.
#
# Written for Windows PowerShell 5.1, which every Windows 10 and 11 has.

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2.0
$root = Split-Path -Parent $PSScriptRoot

$cargo = Get-Content (Join-Path $root 'Cargo.toml')
$version = ($cargo | Select-String -Pattern '^version = "(.*)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$name = $env:OFFGRID_SLICER_RELEASE
if (-not $name) { $name = $version }
if ($name -notmatch '^[0-9]+(\.[0-9]+)*(-[0-9]+)?$') {
    throw "OFFGRID_SLICER_RELEASE must look like 0.1.0 or 0.1.0-57, not '$name'"
}
$arch = 'x86_64'
if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64') { $arch = 'arm64' }

$targetDir = $env:CARGO_TARGET_DIR
if (-not $targetDir) { $targetDir = Join-Path $root 'target' }
$exe = Join-Path $targetDir 'release\offgrid-slicer.exe'
if (-not (Test-Path -LiteralPath $exe)) {
    throw "No app at ${exe}: build it first (cargo build --release -p offgrid-slicer)"
}

$dist = Join-Path $targetDir 'dist'
$out = Join-Path $dist "download\v$name"
$work = Join-Path $dist 'work'
$app = Join-Path $work 'OffGrid Slicer'
foreach ($d in @($out, $work)) {
    if (Test-Path -LiteralPath $d) { Remove-Item -Recurse -Force -LiteralPath $d }
}
New-Item -ItemType Directory -Force -Path $out, $app | Out-Null

Copy-Item -LiteralPath $exe -Destination (Join-Path $app 'offgrid-slicer.exe')
Copy-Item -LiteralPath (Join-Path $root 'assets\icon\app.ico') -Destination (Join-Path $app 'offgrid-slicer.ico')
$fonts = Join-Path $app 'fonts'
New-Item -ItemType Directory -Force -Path $fonts | Out-Null
# -LiteralPath: the font's name has brackets, which a plain path reads as a pattern.
foreach ($f in @('Archivo[wdth,wght].ttf', 'OFL-Archivo.txt')) {
    Copy-Item -LiteralPath (Join-Path $root "assets\fonts\$f") -Destination (Join-Path $fonts $f)
}
Set-Content -LiteralPath (Join-Path $app 'version.txt') -Value $name -Encoding ASCII
# The app's license and the notices of the libraries it is built from,
# which their licenses ask every copy to carry.
Copy-Item -LiteralPath (Join-Path $root 'LICENSE') -Destination (Join-Path $app 'LICENSE.txt')
Copy-Item -LiteralPath (Join-Path $root 'assets\licenses\THIRD-PARTY-NOTICES.txt') -Destination (Join-Path $app 'THIRD-PARTY-NOTICES.txt')
Copy-Item -LiteralPath (Join-Path $root 'scripts\uninstall-windows.ps1') -Destination (Join-Path $app 'uninstall.ps1')
$installer = $env:OFFGRID_SLICER_INSTALLER
if (-not $installer) { $installer = Join-Path $root 'site\install.ps1' }
$text = [System.IO.File]::ReadAllText($installer)
$releasesUrl = $env:OFFGRID_SLICER_RELEASES_URL
if ($releasesUrl) {
    if ($releasesUrl -notmatch '^https://[0-9A-Za-z./_-]+$') { throw "OFFGRID_SLICER_RELEASES_URL must be an https:// address, not '$releasesUrl'" }
    $pattern = '(?m)^(\s*\$releases = )''[^'']*''(\r?)$'
    if ($text -notmatch $pattern) { throw "No `$releases line in $installer" }
    $text = [regex]::Replace($text, $pattern, "`${1}'$releasesUrl'`${2}")
}
# With a byte-order mark, so Windows PowerShell 5.1 reads its ✓ and ✗ right.
[System.IO.File]::WriteAllText((Join-Path $app 'install.ps1'), $text, (New-Object System.Text.UTF8Encoding($true)))

$zipName = "OffGrid-Slicer-windows-$arch.zip"
$zip = Join-Path $out $zipName
Add-Type -AssemblyName System.IO.Compression.FileSystem
[System.IO.Compression.ZipFile]::CreateFromDirectory($work, $zip, [System.IO.Compression.CompressionLevel]::Optimal, $false)
Remove-Item -Recurse -Force -LiteralPath $work

$sha = (Get-FileHash -Algorithm SHA256 -LiteralPath $zip).Hash.ToLowerInvariant()
$size = (Get-Item -LiteralPath $zip).Length
# Two spaces, as sha256sum and shasum write it, so either can check it.
[System.IO.File]::WriteAllText("$zip.sha256", "$sha  $zipName`n")
$line = "    `"windows-$arch`": {`"file`": `"$zipName`", `"sha256`": `"$sha`", `"size`": $size}"
[System.IO.File]::WriteAllText((Join-Path $out 'windows.json'), "$line`n")
# A whole version list with only this line, for testing the installer
# (the release joins this line with the Macs' in its latest.json).
[System.IO.File]::WriteAllText((Join-Path $out 'latest-windows.json'),
    "{`"name`": `"OffGrid Slicer`", `"version`": `"$name`", `"tag`": `"v$name`", `"files`": {`n$line`n}}`n")
[System.IO.File]::WriteAllText((Join-Path $dist 'version.txt'), "$name`n")

Write-Host "Packed OffGrid Slicer $name for Windows ($arch):"
Write-Host "  $zip"
Write-Host "  $([math]::Round($size / 1MB, 1)) MB, sha256 $sha"
