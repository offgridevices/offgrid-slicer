# Install OffGrid Slicer on Windows, from this folder, and open it.
# Usage (Command Prompt, in this folder):  make install
#                                          make install CHECK=1
# or double-click install.cmd. make.cmd runs this script with
# "powershell -NoProfile -ExecutionPolicy Bypass -File", which applies to
# this one run only.
#
# Steps: which PC this is; Microsoft's C++ build tools (installed with
# winget only after you say yes); the project's own Rust in .tools\rust
# (fetched from the official Rust site the first time, after you say yes,
# and checked against the fingerprint in scripts\rustup-checksums.txt); the
# libraries the app uses (downloaded once, each checked against Cargo.lock);
# the app is built, installed for you (no administrator needed) and opened.
# If a step fails, it stops there, shows what went wrong and saves it, with
# how to copy it (the clipboard is left alone).
#
# Written for Windows PowerShell 5.1, which every Windows 10 and 11 has.
#
# Switches, for testing this script:
#   $env:OFFGRID_SLICER_YES = "1"            answer yes to every question
#   $env:OFFGRID_SLICER_TOOLS_DIR = "dir"    keep the project's Rust in dir
#   $env:OFFGRID_SLICER_APPS_DIR = "dir"     install into dir
#   $env:OFFGRID_SLICER_NO_OPEN = "1"        do not open the app at the end

param(
    [switch]$Check,      # formatting, clippy and every test before building
    [switch]$CheckOnly,  # only those checks
    [switch]$BuildOnly   # build, do not install
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2.0
$ProgressPreference = 'SilentlyContinue'  # downloads are much faster without the bar

$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
Set-Location $root
$logs = Join-Path $root 'target\install'
New-Item -ItemType Directory -Force -Path $logs | Out-Null
$appName = 'OffGrid Slicer'
$exeName = 'offgrid-slicer.exe'
$built = Join-Path $root "target\release\$exeName"
if ($CheckOnly) { $Check = $true }
$steps = 7
if ($Check) { $steps += 1 }
if ($CheckOnly) { $steps = 5 }
if ($BuildOnly) { $steps -= 2 }
$script:n = 0

function Step([string]$title) {
    $script:n += 1
    Write-Host ''
    Write-Host "[$($script:n)/$steps] $title" -ForegroundColor White
}

function Ok([string]$text) {
    Write-Host ([char]0x2713) -ForegroundColor Green -NoNewline
    Write-Host " $text"
}

# Show the error, save it, say how to copy it, stop. The clipboard is the
# person's: this never writes to it.
function Fail([string]$name, [string]$log) {
    $report = Join-Path $logs 'error.txt'
    $lines = @("make install stopped at: $name", "Folder: $root", "When: $(Get-Date)", '')
    if (Test-Path $log) {
        $all = @(Get-Content $log)
        $hits = @($all | Select-String -Pattern '^(error|warning)(\[|:)|panicked at|^test .* FAILED|^---- .* stdout ----|^Diff in ' -Context 0, 12)
        if ($hits.Count -gt 0) {
            foreach ($h in ($hits | Select-Object -First 15)) {
                $lines += $h.Line
                $lines += $h.Context.PostContext
            }
        } else {
            $lines += ($all | Select-Object -Last 60)
        }
    }
    Set-Content -Path $report -Value $lines -Encoding UTF8
    Write-Host ''
    Write-Host "X make install stopped at: $name" -ForegroundColor Red
    Write-Host '------------------------------- copy from here -------------------------------' -ForegroundColor DarkGray
    $lines | ForEach-Object { Write-Host $_ }
    Write-Host '-------------------------------- copy to here --------------------------------' -ForegroundColor DarkGray
    Write-Host 'To copy it for Claude, select the lines between the two markers, or run:'
    Write-Host "  Get-Content '$report' | Set-Clipboard"
    Write-Host "Full output: $log"
    exit 1
}

function StopWith([string]$name, [string]$log, [string[]]$message) {
    Set-Content -Path $log -Value $message -Encoding UTF8
    Fail $name $log
}

# Run a program quietly into the log; stop on failure.
function Run([string]$name, [string]$log, [string]$program, [string[]]$arguments) {
    $old = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'  # programs write progress to stderr
    & $program @arguments *> $log
    $code = $LASTEXITCODE
    $ErrorActionPreference = $old
    if ($code -ne 0) { Fail $name $log }
    Ok $name
}

# Yes or no from the person at the keyboard.
function Ask([string]$question) {
    if ($env:OFFGRID_SLICER_YES -eq '1') {
        Write-Host "$question yes (OFFGRID_SLICER_YES=1)"
        return $true
    }
    if (-not [Environment]::UserInteractive -or [Console]::IsInputRedirected) {
        Write-Host $question
        Write-Host '(No keyboard to answer: run make install yourself, or set OFFGRID_SLICER_YES=1.)'
        return $false
    }
    $answer = Read-Host "$question [y/N]"
    return ($answer -match '^(y|yes)$')
}

function Sha256([string]$path) {
    return (Get-FileHash -Algorithm SHA256 -Path $path).Hash.ToLowerInvariant()
}

# ---------------------------------------------------------------------------
Step 'Looking at this PC'
$arch = $env:PROCESSOR_ARCHITEW6432
if (-not $arch) { $arch = $env:PROCESSOR_ARCHITECTURE }
switch ($arch) {
    'AMD64' { $platform = 'x86_64-pc-windows-msvc'; $chip = 'Intel or AMD (64-bit)' }
    'ARM64' { $platform = 'aarch64-pc-windows-msvc'; $chip = 'ARM (64-bit)' }
    default { StopWith 'Looking at this PC' "$logs\1-pc.log" @("This PC's processor ($arch) is not one OffGrid Slicer is built for: it needs 64-bit Intel, AMD or ARM.") }
}
$os = [Environment]::OSVersion.Version
if ($os.Major -lt 10 -or ($os.Major -eq 10 -and $os.Build -lt 17763)) {
    StopWith 'Looking at this PC' "$logs\1-pc.log" @(
        "This PC runs Windows $os. OffGrid Slicer needs Windows 10 (version 1809 or newer) or Windows 11.",
        'Update Windows in Settings > Windows Update, then run make install again.')
}
$tools = $env:OFFGRID_SLICER_TOOLS_DIR
if (-not $tools) { $tools = Join-Path $root '.tools' }
$firstBuild = -not ((Test-Path (Join-Path $tools 'rust\cargo\bin\cargo.exe')) -and (Test-Path $built))
$needGb = 2
if ($firstBuild) { $needGb = 10 }
$drive = (Get-Item $root).PSDrive
$freeGb = [math]::Floor($drive.Free / 1GB)
Ok "Windows $($os.Major).$($os.Minor) build $($os.Build) on $chip, $freeGb GB free on $($drive.Name):"
if ($freeGb -lt $needGb) {
    StopWith 'Looking at this PC' "$logs\1-pc.log" @(
        "Building OffGrid Slicer needs about $needGb GB of free space; drive $($drive.Name): has $freeGb GB.",
        'Free some space (Settings > System > Storage), then run make install again.')
}

# ---------------------------------------------------------------------------
Step "Checking Microsoft's C++ build tools"
# Rust on Windows links programs with Microsoft's linker and the Windows
# SDK; the auto-orient library also assembles code with them. ARM PCs also
# need Microsoft's copy of clang.
$vcComponent = 'Microsoft.VisualStudio.Component.VC.Tools.x86.x64'
$wanted = @('Microsoft.VisualStudio.Workload.VCTools')
if ($platform -like 'aarch64*') {
    $vcComponent = 'Microsoft.VisualStudio.Component.VC.Tools.ARM64'
    $wanted += @($vcComponent, 'Microsoft.VisualStudio.Component.VC.Llvm.Clang')
}
$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
function FindBuildTools {
    if (-not (Test-Path $vswhere)) { return $null }
    $ErrorActionPreference = 'Continue'
    $found = & $vswhere -latest -products * -requires $vcComponent -property installationPath 2>$null
    if ($LASTEXITCODE -ne 0 -or -not $found) { return $null }
    return @($found)[0]
}
$vs = FindBuildTools
if (-not $vs) {
    Write-Host 'OffGrid Slicer is built with Microsoft''s C++ build tools (the linker and'
    Write-Host 'the Windows SDK). They are missing. They are free, from Microsoft, and'
    Write-Host 'take 3 to 6 GB. Windows will ask you to allow the installer.'
    $winget = Get-Command winget.exe -ErrorAction SilentlyContinue
    if (-not $winget) {
        StopWith "Checking Microsoft's C++ build tools" "$logs\2-msvc.log" @(
            'Install "Build Tools for Visual Studio 2022" from https://visualstudio.microsoft.com/downloads/',
            'and tick "Desktop development with C++" (on an ARM PC also "C++ Clang Compiler for Windows").',
            'Then run make install again.')
    }
    if (-not (Ask 'Install them now with winget (Microsoft''s package manager)?')) {
        StopWith "Checking Microsoft's C++ build tools" "$logs\2-msvc.log" @(
            'The C++ build tools are needed and were not installed.',
            'Run make install again and answer y, or install "Build Tools for Visual Studio 2022" yourself.')
    }
    $override = '--wait --passive --includeRecommended'
    foreach ($w in $wanted) { $override += " --add $w" }
    Write-Host 'Installing (this can take 10 minutes or more)...'
    $ErrorActionPreference = 'Continue'
    & winget.exe install --id Microsoft.VisualStudio.2022.BuildTools --exact --source winget `
        --accept-source-agreements --accept-package-agreements --override $override *> "$logs\2-msvc.log"
    $ErrorActionPreference = 'Stop'
    $vs = FindBuildTools
    if (-not $vs) { Fail "Installing Microsoft's C++ build tools" "$logs\2-msvc.log" }
}
Ok "C++ build tools: $vs"
if ($platform -like 'aarch64*') {
    $clang = Join-Path $vs 'VC\Tools\Llvm\ARM64\bin'
    if (-not (Test-Path (Join-Path $clang 'clang.exe'))) {
        StopWith "Checking Microsoft's C++ build tools" "$logs\2-msvc.log" @(
            'On an ARM PC the build also needs "C++ Clang Compiler for Windows".',
            'Open Visual Studio Installer, choose Modify on the Build Tools, tick it, then run make install again.')
    }
    $env:PATH = "$clang;$env:PATH"
}

# ---------------------------------------------------------------------------
Step "Checking the project's own Rust"
$env:RUSTUP_HOME = Join-Path $tools 'rust\rustup'
$env:CARGO_HOME = Join-Path $tools 'rust\cargo'
$env:PATH = "$(Join-Path $env:CARGO_HOME 'bin');$env:PATH"
$rustup = Join-Path $env:CARGO_HOME 'bin\rustup.exe'
if (-not (Test-Path $rustup)) {
    Write-Host 'OffGrid Slicer is written in Rust. The project keeps its own copy of Rust'
    Write-Host "in $tools (about 1.5 GB), so nothing else on the PC is changed."
    if (Test-Path (Join-Path $env:USERPROFILE '.cargo\bin\rustup.exe')) {
        Write-Host 'Your own Rust (in your user folder) is left alone and not used.'
    }
    Write-Host 'It comes from the official Rust site, static.rust-lang.org, and the'
    Write-Host 'download is checked against the fingerprint saved in this project.'
    if (-not (Ask 'Download Rust into the project now?')) {
        StopWith "Checking the project's own Rust" "$logs\3-rust.log" @(
            'Rust is needed to build OffGrid Slicer and was not downloaded.',
            'Run make install again and answer y to download it.')
    }
    $sums = Get-Content (Join-Path $root 'scripts\rustup-checksums.txt') | Where-Object { $_ -notmatch '^\s*(#|$)' }
    $version = ($sums | Where-Object { $_ -match '^version ' } | ForEach-Object { ($_ -split '\s+')[1] }) | Select-Object -First 1
    $want = ($sums | Where-Object { $_ -match "^$([regex]::Escape($platform)) rustup-init\.exe " } | ForEach-Object { ($_ -split '\s+')[2] }) | Select-Object -First 1
    if (-not $version -or -not $want) {
        StopWith "Checking the project's own Rust" "$logs\3-rust.log" @("scripts\rustup-checksums.txt has no fingerprint for $platform.")
    }
    $download = Join-Path $tools 'download'
    New-Item -ItemType Directory -Force -Path $download | Out-Null
    $init = Join-Path $download 'rustup-init.exe'
    Remove-Item -Force -ErrorAction SilentlyContinue $init
    $url = "https://static.rust-lang.org/rustup/archive/$version/$platform/rustup-init.exe"
    Write-Host "Downloading $url"
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
    try {
        Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $init
    } catch {
        Remove-Item -Force -ErrorAction SilentlyContinue $init
        StopWith 'Downloading Rust (is the PC online?)' "$logs\3-rust.log" @("$_")
    }
    $got = Sha256 $init
    if ($got -ne $want) {
        Remove-Item -Force $init
        StopWith 'Checking the Rust download' "$logs\3-rust.log" @(
            'The downloaded Rust installer is not the expected file, so it was deleted and not run.',
            "Expected fingerprint: $want", "Downloaded file:      $got",
            'Try again later; if it keeps happening, do not install, and ask for help.')
    }
    Ok "Rust installer $version downloaded and its fingerprint matches"
    Run "Setting up the project's own Rust" "$logs\3-rust.log" $init @(
        '-y', '--no-modify-path', '--profile', 'minimal', '--default-toolchain', 'none')
    Remove-Item -Force -ErrorAction SilentlyContinue $init
}
# The version rust-toolchain.toml names (rustup checks each download
# against Rust's release list).
Run 'Rust is ready' "$logs\3-rust.log" $rustup @('toolchain', 'install')

# ---------------------------------------------------------------------------
Step 'Getting the libraries OffGrid Slicer uses'
$old = $ErrorActionPreference
$ErrorActionPreference = 'Continue'
& cargo fetch --locked --offline *> "$logs\4-fetch.log"
$here = ($LASTEXITCODE -eq 0)
$ErrorActionPreference = $old
if ($here) {
    Ok 'Already here'
} else {
    Write-Host 'Downloading them once from crates.io (Rust''s official library site);'
    Write-Host 'each is checked against the fingerprint in Cargo.lock.'
    Run 'Libraries downloaded and checked' "$logs\4-fetch.log" 'cargo' @('fetch', '--locked')
}

# ---------------------------------------------------------------------------
if ($Check) {
    Step 'Checking the code (formatting, clippy, every test: a few minutes)'
    Run 'Code formatting' "$logs\5-format.log" 'cargo' @('fmt', '--all', '--check')
    Run 'No mistakes found by clippy' "$logs\5-clippy.log" 'cargo' @(
        'clippy', '--offline', '--locked', '--workspace', '--all-targets', '--', '-D', 'warnings')
    Run 'All tests pass' "$logs\5-tests.log" 'cargo' @(
        'test', '--offline', '--locked', '--workspace', '--no-fail-fast')
    if ($CheckOnly) {
        Write-Host ''
        Write-Host 'Done: every check passed.' -ForegroundColor Green
        exit 0
    }
}

# ---------------------------------------------------------------------------
if ($firstBuild) {
    Step 'Building the app (the first time takes 10 to 30 minutes)'
    Write-Host 'Windows Security scans every file the build writes, which makes the'
    Write-Host 'first build slow. This is normal; nothing is changed in its settings.'
} else {
    Step 'Building the app'
}
Run 'App built' "$logs\6-build.log" 'cargo' @(
    'build', '--offline', '--locked', '--release', '-p', 'offgrid-slicer')
if ($BuildOnly) {
    Write-Host ''
    Write-Host "Done: built $built" -ForegroundColor Green
    exit 0
}

# ---------------------------------------------------------------------------
Step 'Installing for you'
$destDir = $env:OFFGRID_SLICER_APPS_DIR
if (-not $destDir) { $destDir = Join-Path $env:LOCALAPPDATA 'Programs' }
$dest = Join-Path $destDir $appName
$destExe = Join-Path $dest $exeName
$firstInstall = -not (Test-Path $destExe)
$running = @(Get-Process -Name 'offgrid-slicer' -ErrorAction SilentlyContinue |
    Where-Object { $_.Path -and ($_.Path -eq $destExe) })
if ($running.Count -gt 0) {
    StopWith 'Installing for you' "$logs\7-install.log" @(
        "OffGrid Slicer is open from $dest.",
        'Close it, then run make install again.')
}
# Copy beside, then swap, so a failed copy leaves the old app working.
try {
    $new = "$dest.new"
    if (Test-Path $new) { Remove-Item -Recurse -Force $new }
    New-Item -ItemType Directory -Force -Path $new | Out-Null
    Copy-Item $built (Join-Path $new $exeName)
    Copy-Item (Join-Path $root 'assets\icon\app.ico') (Join-Path $new 'offgrid-slicer.ico')
    $fonts = Join-Path $root 'assets\fonts'
    # -LiteralPath: the file's name has brackets, which a plain path reads as a pattern.
    if (Test-Path -LiteralPath (Join-Path $fonts 'Archivo[wdth,wght].ttf')) {
        Copy-Item -Recurse $fonts (Join-Path $new 'fonts')
    }
    if (Test-Path $dest) { Remove-Item -Recurse -Force $dest }
    Move-Item $new $dest
} catch {
    StopWith 'Installing for you' "$logs\7-install.log" @("$_")
}
Ok "Installed: $dest"

# The Start menu entry (and, the first time, a desktop one if wanted).
$shell = New-Object -ComObject WScript.Shell
function Shortcut([string]$path) {
    $s = $shell.CreateShortcut($path)
    $s.TargetPath = $destExe
    $s.WorkingDirectory = $dest
    $s.IconLocation = (Join-Path $dest 'offgrid-slicer.ico')
    $s.Description = 'Prepare, slice and send resin prints'
    $s.Save()
}
$programs = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs'
Shortcut (Join-Path $programs "$appName.lnk")
Ok 'In the Start menu'
$desktopLink = Join-Path ([Environment]::GetFolderPath('Desktop')) "$appName.lnk"
if (Test-Path $desktopLink) {
    Shortcut $desktopLink
} elseif ($firstInstall -and (Ask 'Put OffGrid Slicer on the desktop too?')) {
    Shortcut $desktopLink
    Ok 'On the desktop'
}

# "Open with OffGrid Slicer" for models and projects: entries for this user
# only, which add OffGrid Slicer to the Open with list without taking over
# what already opens these files.
$progId = 'OffGridSlicer.Model'
$classes = 'HKCU:\Software\Classes'
$types = @('.stl', '.obj', '.3mf', '.rsproj')
$registered = Test-Path "$classes\$progId\shell\open\command"
if ($registered -or (Ask 'Add "Open with OffGrid Slicer" for 3D models and projects (.stl .obj .3mf .rsproj)?')) {
    New-Item -Force -Path "$classes\$progId" -Value '3D model or project' | Out-Null
    New-Item -Force -Path "$classes\$progId\DefaultIcon" -Value "`"$(Join-Path $dest 'offgrid-slicer.ico')`"" | Out-Null
    New-Item -Force -Path "$classes\$progId\shell\open\command" -Value "`"$destExe`" `"%1`"" | Out-Null
    foreach ($t in $types) {
        # Only made when missing: New-Item -Force on a key that exists
        # would empty it, and other apps list themselves there too.
        if (-not (Test-Path "$classes\$t\OpenWithProgids")) {
            New-Item -Path "$classes\$t\OpenWithProgids" -Force | Out-Null
        }
        New-ItemProperty -Force -Path "$classes\$t\OpenWithProgids" -Name $progId -Value '' -PropertyType String | Out-Null
    }
    Ok 'Open with OffGrid Slicer is set up'
}

# ---------------------------------------------------------------------------
Step 'Opening OffGrid Slicer'
if ($env:OFFGRID_SLICER_NO_OPEN -eq '1') {
    Write-Host 'Not opened (OFFGRID_SLICER_NO_OPEN is set).'
} else {
    Start-Process -FilePath $destExe -WorkingDirectory $dest
    Ok 'OffGrid Slicer opened'
}
Write-Host ''
Write-Host "Done. OffGrid Slicer is installed for you in $dest." -ForegroundColor Green
Write-Host 'If something goes wrong while you use it: Help > Show log files.'
Write-Host 'To remove it: make uninstall'
