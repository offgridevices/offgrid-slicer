# OffGrid Slicer installer for Windows: the Windows twin of site/install.sh.
#
#   powershell -ExecutionPolicy Bypass -c "irm https://offgridevices.com/slicer/install.ps1 | iex"
#
# (The policy is bypassed for that one run only; nothing is changed.)
#
# What it does, in order:
#   1. Checks this is a PC it can install on (Windows 10 or 11, 64-bit).
#   2. Reads the version list (latest.json) of the newest release on
#      GitHub, where every build of OffGrid Slicer is published.
#   3. Downloads the app, and refuses it unless its size and SHA-256
#      fingerprint match the version list.
#   4. Puts it in %LOCALAPPDATA%\Programs\OffGrid Slicer, for you only (no
#      administrator needed), with a Start menu entry and an entry under
#      Settings > Apps > Installed apps to remove it. An older OffGrid
#      Slicer is replaced only after you say yes (or with -Yes); if anything
#      goes wrong on the way, the old one is put back.
#   5. Opens OffGrid Slicer.
# Your settings and projects are never touched, and nothing else is
# installed.
#
# Options (with -File, or as OFFGRID_SLICER_* settings when piped to iex):
#   -Yes              replace an older OffGrid Slicer without asking   (OFFGRID_SLICER_YES=1)
#   -Prefix DIR       install into DIR\OffGrid Slicer instead          (OFFGRID_SLICER_PREFIX)
#   -Version X        install version X instead of the newest          (OFFGRID_SLICER_VERSION)
#   -NoOpen           don't open the app at the end                    (OFFGRID_SLICER_NO_OPEN=1)
#   -WaitFor PID      wait (up to 2 minutes) for process PID to end first:
#                     OffGrid Slicer's own Update button starts this
#                     script and then quits
#   -BaseUrl URL      download from these releases instead of the
#                     project's on GitHub (https only; plain http only on
#                     this computer, for testing)               (OFFGRID_SLICER_BASE_URL)
#
# Everything is inside Install-OffGridSlicer, which runs on the very last
# line: if the download of this script is cut short, nothing at all runs.
# Written for Windows PowerShell 5.1, which every Windows 10 and 11 has.

param(
    [switch]$Yes,
    [string]$Prefix = '',
    [string]$Version = '',
    [switch]$NoOpen,
    [string]$WaitFor = '',
    [string]$BaseUrl = '',
    [switch]$Help
)

function Install-OffGridSlicer {
    param([switch]$Yes, [string]$Prefix, [string]$Version, [switch]$NoOpen,
        [string]$WaitFor, [string]$BaseUrl, [switch]$Help)

    $ErrorActionPreference = 'Stop'
    Set-StrictMode -Version 2.0
    $ProgressPreference = 'SilentlyContinue'   # Invoke-WebRequest is far slower with its bar

    $site = 'https://offgridevices.com/slicer'
    # Where every build is published (GitHub Releases). The release build
    # writes the repository's own address here when it packs this script.
    $releases = 'https://github.com/offgridevices/offgrid-slicer/releases'
    $appName = 'OffGrid Slicer'
    $exeName = 'offgrid-slicer.exe'
    $uninstallKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\OffGridSlicer'
    $steps = 5
    $script:n = 0

    function Say([string]$text) { Write-Host $text }
    function Step([string]$title) {
        $script:n++
        Write-Host ''
        Write-Host "[$($script:n)/$steps] $title" -ForegroundColor White
    }
    function Ok([string]$text) { Write-Host "$([char]0x2713) $text" -ForegroundColor Green }
    # Say what went wrong and what to try, then stop. Nothing half-installed
    # is left behind (see the finally block below).
    function Stop-Install([string[]]$lines) {
        Write-Host ''
        Write-Host "$([char]0x2717) OffGrid Slicer was not installed." -ForegroundColor Red
        foreach ($l in $lines) { Write-Host "  $l" -ForegroundColor Red }
        Write-Host ''
        Write-Host "  You can also download the app from $site" -ForegroundColor DarkGray
        throw [System.OperationCanceledException]::new('not installed')
    }
    # Yes or no from the person at the keyboard; no keyboard means no.
    function Ask([string]$question) {
        if ($Yes) { Say "$question yes (-Yes)"; return $true }
        if (-not [Environment]::UserInteractive -or $env:OFFGRID_SLICER_NO_TTY) {
            Say $question
            Say '(No keyboard to answer here, so: no.)'
            return $false
        }
        $answer = Read-Host "$question [y/N]"
        return ($answer -match '^(y|yes)$')
    }
    function Fetch([string]$url, [string]$file) {
        $tries = 0
        while ($true) {
            try {
                Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $file -TimeoutSec 60 -MaximumRedirection 10
                return
            } catch {
                $tries++
                $status = 0
                if ($_.Exception.PSObject.Properties.Name -contains 'Response' -and $_.Exception.Response) {
                    $status = [int]$_.Exception.Response.StatusCode
                }
                # A missing file stays missing: no point trying again.
                if ($status -eq 404 -or $tries -ge 4) { throw }
                Start-Sleep -Seconds 2
            }
        }
    }

    if ($Help) {
        Say "Usage: powershell -ExecutionPolicy Bypass -File install.ps1 [-Yes] [-Prefix DIR] [-Version X] [-NoOpen] [-WaitFor PID] [-BaseUrl URL]"
        return
    }
    # Settings for the piped form (irm ... | iex), which takes no options.
    if (-not $Yes -and $env:OFFGRID_SLICER_YES -eq '1') { $Yes = [switch]::Present }
    if (-not $NoOpen -and $env:OFFGRID_SLICER_NO_OPEN -eq '1') { $NoOpen = [switch]::Present }
    if (-not $Prefix) { $Prefix = "$env:OFFGRID_SLICER_PREFIX" }
    if (-not $Version) { $Version = "$env:OFFGRID_SLICER_VERSION" }
    if (-not $BaseUrl) { $BaseUrl = "$env:OFFGRID_SLICER_BASE_URL" }
    if (-not $BaseUrl) { $BaseUrl = $releases }
    $BaseUrl = $BaseUrl.TrimEnd('/')

    $tmp = $null
    $staging = $null
    $aside = $null
    $dest = $null
    try {
        Write-Host 'OffGrid Slicer installer' -ForegroundColor White
        # HTTPS always, so nobody on the network can swap the files; plain
        # HTTP only for a test server on this same computer.
        if ($BaseUrl -notmatch '^https://' -and $BaseUrl -notmatch '^http://(127\.0\.0\.1|localhost)(:[0-9]+)?(/|$)') {
            Stop-Install @("The download address must start with https:// (got: $BaseUrl).")
        }
        if ($WaitFor -and $WaitFor -notmatch '^[0-9]+$') {
            Stop-Install @("-WaitFor needs a process number, not: $WaitFor")
        }
        $Version = $Version.TrimStart('v')
        if ($Version -and $Version -notmatch '^[0-9A-Za-z.+-]+$') {
            Stop-Install @("That doesn't look like a version: $Version")
        }
        # Windows PowerShell 5.1 may not offer TLS 1.2 by itself.
        [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

        # ---------------------------------------------------------------
        Step 'Checking this PC'
        $os = [Environment]::OSVersion.Version
        if ($os.Major -lt 10) {
            Stop-Install @("OffGrid Slicer needs Windows 10 or 11; this PC has Windows $($os.Major).$($os.Minor).")
        }
        if (-not [Environment]::Is64BitOperatingSystem) {
            Stop-Install @('OffGrid Slicer needs 64-bit Windows.')
        }
        $arch = 'x86_64'
        $kind = 'Intel or AMD'
        # The machine's own chip, even from an emulated (x64) PowerShell.
        $machine = "$env:PROCESSOR_ARCHITEW6432"
        if (-not $machine) { $machine = "$env:PROCESSOR_ARCHITECTURE" }
        if ($machine -eq 'ARM64') { $arch = 'arm64'; $kind = 'ARM' }
        Ok "Windows $($os.Major) (build $($os.Build)), $kind"
        $tmp = Join-Path ([System.IO.Path]::GetTempPath()) ("offgrid-slicer-install-" + [guid]::NewGuid().ToString('N').Substring(0, 8))
        New-Item -ItemType Directory -Force -Path $tmp | Out-Null

        # ---------------------------------------------------------------
        Step 'Finding the newest version'
        if ($Version) { $listUrl = "$BaseUrl/download/v$Version/manifest.json" }
        else { $listUrl = "$BaseUrl/latest/download/latest.json" }
        $listFile = Join-Path $tmp 'list.json'
        try { Fetch $listUrl $listFile } catch {
            if ($Version -and "$_" -match '404') {
                Stop-Install @("There is no OffGrid Slicer version $Version.", 'Leave out -Version to get the newest one.')
            }
            $hostName = ([uri]$BaseUrl).Host
            Stop-Install @("Couldn't reach $hostName to find the newest version.",
                'Check this PC is online, then run the command again.', "(Windows said: $($_.Exception.Message))")
        }
        try { $list = Get-Content -Raw -LiteralPath $listFile | ConvertFrom-Json } catch {
            Stop-Install @("The version list from $(([uri]$BaseUrl).Host) couldn't be read.", 'Try again in a few minutes.')
        }
        $newVersion = "$($list.version)"
        if (-not $newVersion) { Stop-Install @('The version list has no version in it.', 'Try again in a few minutes.') }
        $entry = $null
        foreach ($key in @("windows-$arch", 'windows-x86_64')) {
            if ($list.files.PSObject.Properties.Name -contains $key) { $entry = $list.files.$key; break }
        }
        if (-not $entry) { Stop-Install @("OffGrid Slicer $newVersion isn't available for Windows yet.") }
        $file = "$($entry.file)"; $sha = "$($entry.sha256)".ToLowerInvariant(); $size = "$($entry.size)"
        if ($sha -notmatch '^[0-9a-f]{64}$') {
            Stop-Install @("The version list has no proper fingerprint for this PC's download.", 'Try again later.')
        }
        if ($size -notmatch '^[0-9]+$') { Stop-Install @("The version list has no download size for this PC.") }
        # A name in this release, or a full https:// address; either way the
        # fingerprint decides whether it is accepted.
        if ($file -match '^https://') { $fileUrl = $file; $rest = $file.Substring(8) }
        else { $fileUrl = "$BaseUrl/download/v$newVersion/$file"; $rest = $file }
        if (-not $rest -or $rest.StartsWith('/') -or $rest.Contains('..') -or $rest -notmatch '^[0-9A-Za-z./_+-]+$') {
            Stop-Install @("The version list names an odd download file: $file")
        }
        $mb = [math]::Round([double]$size / 1MB)
        Ok "OffGrid Slicer $newVersion ($mb MB)"

        # ---------------------------------------------------------------
        Step 'Downloading and checking it'
        $zip = Join-Path $tmp 'download.zip'
        try { Fetch $fileUrl $zip } catch {
            Stop-Install @("The download didn't work.", 'Check this PC is online, then run the command again.',
                "(Windows said: $($_.Exception.Message))")
        }
        $got = (Get-Item -LiteralPath $zip).Length
        if ("$got" -ne $size) {
            Stop-Install @("The download was cut off: $got of $size bytes arrived.", "Check this PC's connection, then run the command again.")
        }
        $gotSha = (Get-FileHash -Algorithm SHA256 -LiteralPath $zip).Hash.ToLowerInvariant()
        if ($gotSha -ne $sha) {
            Stop-Install @("The download's fingerprint is wrong, so it was thrown away unopened.",
                'It may have been damaged on the way, or changed by someone.',
                "  expected: $sha", "  got:      $gotSha",
                'Try again in a few minutes. If it happens again, please tell us.')
        }
        Ok "Fingerprint matches (SHA-256 $($sha.Substring(0, 12))...)"
        $unpacked = Join-Path $tmp 'unpacked'
        try {
            Add-Type -AssemblyName System.IO.Compression.FileSystem
            [System.IO.Compression.ZipFile]::ExtractToDirectory($zip, $unpacked)
        } catch { Stop-Install @("The download couldn't be unpacked.", "(Windows said: $($_.Exception.Message))") }
        $new = Join-Path $unpacked $appName
        if (-not (Test-Path -LiteralPath (Join-Path $new $exeName))) {
            Stop-Install @("The download doesn't hold OffGrid Slicer as expected.", 'Please tell us; try again later.')
        }
        # Downloaded files carry a "from the internet" mark that makes
        # Windows warn before each start; this copy was just checked.
        Get-ChildItem -LiteralPath $new -Recurse -File | Unblock-File
        Ok 'Unpacked and checked'

        # ---------------------------------------------------------------
        Step 'Installing it for you'
        if ($Prefix) { $destDir = $Prefix } else { $destDir = Join-Path $env:LOCALAPPDATA 'Programs' }
        try { New-Item -ItemType Directory -Force -Path $destDir | Out-Null } catch {
            Stop-Install @("Can't write into $destDir.", 'Pick a folder you can write to, or leave out -Prefix.')
        }
        $dest = Join-Path $destDir $appName
        $destExe = Join-Path $dest $exeName
        if ($WaitFor) {
            $p = Get-Process -Id ([int]$WaitFor) -ErrorAction SilentlyContinue
            if ($p) {
                Say '  Waiting for OffGrid Slicer to close...'
                if (-not $p.WaitForExit(120000)) {
                    Stop-Install @('OffGrid Slicer did not close within 2 minutes.', 'Close it, then run the command again.')
                }
            }
        }
        $oldVersion = ''
        if (Test-Path -LiteralPath $dest) {
            if (-not (Test-Path -LiteralPath $destExe)) {
                Stop-Install @("There is already a folder called `"$appName`" in $destDir that isn't OffGrid Slicer.",
                    'Nothing was changed. Rename or move it, then run the command again.')
            }
            $running = @(Get-Process -Name 'offgrid-slicer' -ErrorAction SilentlyContinue |
                Where-Object { $_.Path -and ($_.Path -eq $destExe) })
            if ($running.Count -gt 0) {
                Stop-Install @("OffGrid Slicer is open from $dest.", 'Close it, then run the command again.')
            }
            $vf = Join-Path $dest 'version.txt'
            if (Test-Path -LiteralPath $vf) { $oldVersion = (Get-Content -LiteralPath $vf -TotalCount 1).Trim() }
            if (-not $oldVersion) { $oldVersion = 'an older version' }
            if (-not (Ask "Replace OffGrid Slicer $oldVersion with ${newVersion}?")) {
                Stop-Install @('You chose to keep the version you have. Nothing was changed.')
            }
        }
        # Copy beside, then swap: the old copy is moved aside and only
        # removed once the new one is in place.
        $staging = "$dest.new"
        if (Test-Path -LiteralPath $staging) { Remove-Item -Recurse -Force -LiteralPath $staging }
        Move-Item -LiteralPath $new -Destination $staging
        if (Test-Path -LiteralPath $dest) {
            $aside = "$dest.old"
            if (Test-Path -LiteralPath $aside) { Remove-Item -Recurse -Force -LiteralPath $aside }
            Move-Item -LiteralPath $dest -Destination $aside
        }
        Move-Item -LiteralPath $staging -Destination $dest
        $staging = $null
        if ($aside) {
            Remove-Item -Recurse -Force -LiteralPath $aside -ErrorAction SilentlyContinue
            $aside = $null
        }
        Ok "In $dest"

        # The Start menu entry.
        $shell = New-Object -ComObject WScript.Shell
        $programs = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs'
        $link = $shell.CreateShortcut((Join-Path $programs "$appName.lnk"))
        $link.TargetPath = $destExe
        $link.WorkingDirectory = $dest
        $link.IconLocation = (Join-Path $dest 'offgrid-slicer.ico')
        $link.Description = 'Prepare, slice and send resin prints'
        $link.Save()
        # Settings > Apps > Installed apps: its name, version and a way to
        # remove it (the bundled uninstall.ps1).
        $uninstaller = Join-Path $dest 'uninstall.ps1'
        New-Item -Force -Path $uninstallKey | Out-Null
        $values = @{
            DisplayName     = $appName
            DisplayVersion  = $newVersion
            Publisher       = 'OffGrid Devices'
            InstallLocation = $dest
            DisplayIcon     = (Join-Path $dest 'offgrid-slicer.ico')
            URLInfoAbout    = $site
            UninstallString = "powershell.exe -NoProfile -ExecutionPolicy Bypass -File `"$uninstaller`""
        }
        foreach ($k in $values.Keys) {
            New-ItemProperty -Force -Path $uninstallKey -Name $k -Value $values[$k] -PropertyType String | Out-Null
        }
        foreach ($k in @('NoModify', 'NoRepair')) {
            New-ItemProperty -Force -Path $uninstallKey -Name $k -Value 1 -PropertyType DWord | Out-Null
        }
        Ok 'In the Start menu and in Installed apps'

        # ---------------------------------------------------------------
        Step 'Opening OffGrid Slicer'
        if ($NoOpen) { Say 'Not opened (-NoOpen).' }
        else {
            Start-Process -FilePath $destExe -WorkingDirectory $dest
            Ok 'OffGrid Slicer opened'
        }
        Write-Host ''
        if ($oldVersion) { Write-Host "Done. OffGrid Slicer is updated to $newVersion." -ForegroundColor Green }
        else { Write-Host "Done. OffGrid Slicer $newVersion is installed for you." -ForegroundColor Green }
        Write-Host 'To remove it: Settings > Apps > Installed apps > OffGrid Slicer.'
    } catch [System.OperationCanceledException] {
        # Already said why. Run as a file, end with 1; piped to iex, only
        # set it, so the person's PowerShell window stays open.
        $global:LASTEXITCODE = 1
        if ($PSCommandPath) { exit 1 }
    } catch {
        Write-Host ''
        Write-Host "$([char]0x2717) OffGrid Slicer was not installed." -ForegroundColor Red
        Write-Host "  $($_.Exception.Message)" -ForegroundColor Red
        Write-Host "  You can also download the app from $site" -ForegroundColor DarkGray
        $global:LASTEXITCODE = 1
        if ($PSCommandPath) { exit 1 }
    } finally {
        # Stopped half-way: take the partial copy away, put the old one back.
        if ($staging -and (Test-Path -LiteralPath $staging)) { Remove-Item -Recurse -Force -LiteralPath $staging -ErrorAction SilentlyContinue }
        if ($aside -and (Test-Path -LiteralPath $aside) -and $dest -and -not (Test-Path -LiteralPath $dest)) {
            Move-Item -LiteralPath $aside -Destination $dest -ErrorAction SilentlyContinue
        }
        if ($tmp -and (Test-Path -LiteralPath $tmp)) { Remove-Item -Recurse -Force -LiteralPath $tmp -ErrorAction SilentlyContinue }
    }
}

Install-OffGridSlicer -Yes:$Yes -Prefix $Prefix -Version $Version -NoOpen:$NoOpen -WaitFor $WaitFor -BaseUrl $BaseUrl -Help:$Help
