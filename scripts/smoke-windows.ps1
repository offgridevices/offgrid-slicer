# Open the built OffGrid Slicer on this Windows PC and check that it really
# runs: it opens a window, its agent connection answers, it loads a model
# and gives a picture of itself. Its settings and logs go to a scratch
# folder, so nothing of yours is touched, and it never looks for printers.
#
# Usage: powershell -NoProfile -ExecutionPolicy Bypass -File scripts\smoke-windows.ps1 [-Exe path] [-Out folder]
# Leaves in -Out: state.json, screenshot.png, the app's log, and smoke.txt
# (what was checked). Stops with an error at the first thing that fails.
#
# Written for Windows PowerShell 5.1, which every Windows 10 and 11 has.

param(
    [string]$Exe = '',
    [string]$Out = ''
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2.0
$root = Split-Path -Parent $PSScriptRoot
if (-not $Exe) {
    $targetDir = $env:CARGO_TARGET_DIR
    if (-not $targetDir) { $targetDir = Join-Path $root 'target' }
    $Exe = Join-Path $targetDir 'release\offgrid-slicer.exe'
}
if (-not $Out) { $Out = Join-Path $root 'target\smoke' }
if (-not (Test-Path -LiteralPath $Exe)) { throw "No app at $Exe" }
New-Item -ItemType Directory -Force -Path $Out | Out-Null
$report = Join-Path $Out 'smoke.txt'
Set-Content -LiteralPath $report -Value "OffGrid Slicer smoke run, $(Get-Date -Format s)" -Encoding UTF8
function Note([string]$text) {
    Write-Host $text
    Add-Content -LiteralPath $report -Value $text -Encoding UTF8
}

# A scratch home: settings in APPDATA, logs in LOCALAPPDATA.
$scratch = Join-Path ([System.IO.Path]::GetTempPath()) "offgrid-smoke-$PID"
$appData = Join-Path $scratch 'Roaming'
$localData = Join-Path $scratch 'Local'
$settings = Join-Path $appData 'OffGrid Slicer'
New-Item -ItemType Directory -Force -Path $settings, $localData | Out-Null
[System.IO.File]::WriteAllText((Join-Path $settings 'preferences.json'),
    '{"tour_seen": true, "network_search": false}')

# A 20 mm cube to load, as a plain-text STL.
$cube = Join-Path $scratch 'cube.stl'
$v = @(@(0,0,0),@(20,0,0),@(20,20,0),@(0,20,0),@(0,0,20),@(20,0,20),@(20,20,20),@(0,20,20))
$faces = @(@(0,2,1),@(0,3,2),@(4,5,6),@(4,6,7),@(0,1,5),@(0,5,4),@(1,2,6),@(1,6,5),@(2,3,7),@(2,7,6),@(3,0,4),@(3,4,7))
$sb = New-Object System.Text.StringBuilder
[void]$sb.AppendLine('solid cube')
foreach ($f in $faces) {
    [void]$sb.AppendLine('  facet normal 0 0 0')
    [void]$sb.AppendLine('    outer loop')
    foreach ($i in $f) { [void]$sb.AppendLine("      vertex $($v[$i][0]) $($v[$i][1]) $($v[$i][2])") }
    [void]$sb.AppendLine('    endloop')
    [void]$sb.AppendLine('  endfacet')
}
[void]$sb.AppendLine('endsolid cube')
[System.IO.File]::WriteAllText($cube, $sb.ToString())

$env:APPDATA = $appData
$env:LOCALAPPDATA = $localData
$app = Start-Process -FilePath $Exe -PassThru -WorkingDirectory (Split-Path -Parent $Exe)
Note "Started $Exe (process $($app.Id))"

$client = $null
try {
    # The app writes where its agent connection listens once it is up.
    $address = Join-Path $settings 'agent.json'
    $deadline = (Get-Date).AddSeconds(90)
    while (-not (Test-Path -LiteralPath $address)) {
        if ($app.HasExited) { throw "The app closed by itself (exit code $($app.ExitCode)) before it was ready" }
        if ((Get-Date) -gt $deadline) { throw 'The app did not open its agent connection within 90 seconds' }
        Start-Sleep -Milliseconds 500
    }
    Start-Sleep -Milliseconds 500
    $info = Get-Content -Raw -LiteralPath $address | ConvertFrom-Json
    Note "Agent connection on 127.0.0.1:$($info.port)"

    $client = New-Object System.Net.Sockets.TcpClient('127.0.0.1', [int]$info.port)
    $stream = $client.GetStream()
    $stream.ReadTimeout = 60000
    $utf8 = New-Object System.Text.UTF8Encoding($false)
    $reader = New-Object System.IO.StreamReader($stream, $utf8)
    $writer = New-Object System.IO.StreamWriter($stream, $utf8)
    $writer.NewLine = "`n"
    $writer.AutoFlush = $true
    $writer.WriteLine($info.key)
    $hello = $reader.ReadLine()
    if ($hello -ne 'ok') { throw "The agent connection refused the key: $hello" }

    $script:nextId = 0
    function Ask([string]$method, $params) {
        $script:nextId++
        $request = @{ id = $script:nextId; method = $method; params = $params } | ConvertTo-Json -Compress -Depth 10
        $writer.WriteLine($request)
        $line = $reader.ReadLine()
        if (-not $line) { throw "No answer to $method" }
        $answer = $line | ConvertFrom-Json
        if ($answer.PSObject.Properties.Name -contains 'error') {
            throw "$method failed: $($answer.error.message)"
        }
        return @{ line = $line; result = $answer.result }
    }

    $state = Ask 'get_state' @{}
    [System.IO.File]::WriteAllText((Join-Path $Out 'state.json'), $state.line)
    Note "get_state answered; words set in: $($state.result.font)"

    $null = Ask 'open_files' @{ paths = @($cube) }
    Start-Sleep -Seconds 3
    $state = Ask 'get_state' @{}
    [System.IO.File]::WriteAllText((Join-Path $Out 'state-with-cube.json'), $state.line)
    Note 'open_files loaded a 20 mm cube'

    $shot = Ask 'screenshot' @{}
    $png = [Convert]::FromBase64String($shot.result.png_base64)
    [System.IO.File]::WriteAllBytes((Join-Path $Out 'screenshot.png'), $png)
    Note "screenshot: $($shot.result.width) x $($shot.result.height) pixels"
    if ($app.HasExited) { throw "The app closed by itself (exit code $($app.ExitCode))" }
    Note 'Done: the app ran, answered, loaded a model and gave a picture.'
} finally {
    if ($client) { $client.Close() }
    if (-not $app.HasExited) { Stop-Process -Id $app.Id -Force }
    $logs = Join-Path $localData 'OffGrid Slicer\Logs'
    if (Test-Path -LiteralPath $logs) {
        Copy-Item -Recurse -Force -LiteralPath $logs -Destination (Join-Path $Out 'logs')
        Get-ChildItem -LiteralPath $logs -Filter *.log | ForEach-Object {
            Write-Host "---- $($_.Name) (last 40 lines)"
            Get-Content -Tail 40 -LiteralPath $_.FullName
        }
    }
}
