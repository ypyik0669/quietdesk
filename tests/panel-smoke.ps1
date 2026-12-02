# From a source checkout: .\tests\panel-smoke.ps1 -PackageDir .\dist
# Windows PowerShell 5.1 or PowerShell 7. The app runs from a fresh portable copy.
param([string]$PackageDir)

Set-StrictMode -Version 2.0
$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT') { throw 'This test needs a Windows desktop session.' }
if (-not $PackageDir) {
    $PackageDir = Split-Path -Parent $PSScriptRoot
    if (Test-Path -LiteralPath (Join-Path $PackageDir 'dist\QuietDesk.exe')) {
        $PackageDir = Join-Path $PackageDir 'dist'
    }
}
$mainFile = (Get-Item -LiteralPath (Join-Path $PackageDir 'QuietDesk.exe')).FullName
$workerFile = (Get-Item -LiteralPath (Join-Path $PackageDir 'components\VisualWorker.exe')).FullName

# A second QuietDesk instance would activate the existing user's window.
foreach ($name in @('Local\QuietDesk_SingleInstance_Mutex_V1', 'Local\PopupQuiet.Desktop.1')) {
    $existing = $null
    if ([Threading.Mutex]::TryOpenExisting($name, [ref]$existing)) {
        $existing.Dispose()
        throw 'QuietDesk or its visual worker is already running. Use a separate Windows session for this test.'
    }
}

function Assert-Check([bool]$Condition, [string]$Message) {
    if (-not $Condition) { throw $Message }
}

function Invoke-PanelApi([string]$Method, [string]$Route, $Body = @{}, [int]$TimeoutMs = 10000) {
    $deadline = [Threading.CancellationTokenSource]::new($TimeoutMs)
    $content = $null
    $response = $null
    try {
        if ($Method -eq 'GET') {
            $response = $client.GetAsync($Route, $deadline.Token).GetAwaiter().GetResult()
        } else {
            $json = ConvertTo-Json -InputObject $Body -Compress
            $content = [Net.Http.StringContent]::new($json, [Text.Encoding]::UTF8, 'application/json')
            $response = $client.PostAsync($Route, $content, $deadline.Token).GetAwaiter().GetResult()
        }
        $raw = $response.Content.ReadAsStringAsync().GetAwaiter().GetResult()
        if (-not $response.IsSuccessStatusCode) {
            throw ('{0} {1} returned {2}: {3}' -f $Method, $Route, [int]$response.StatusCode, $raw)
        }
        $result = ConvertFrom-Json -InputObject $raw
        if ($result.PSObject.Properties['ok'] -and -not $result.ok) { throw "$Method $Route failed: $raw" }
        return $result
    } finally {
        if ($response) { $response.Dispose() }
        if ($content) { $content.Dispose() }
        $deadline.Dispose()
    }
}

Add-Type -AssemblyName System.Net.Http
$runDir = Join-Path ([IO.Path]::GetTempPath()) ('QuietDesk-Smoke-' + [guid]::NewGuid().ToString('N'))
$app = $null
$client = $null
try {
    $components = Join-Path $runDir 'components'
    $visualData = Join-Path $runDir 'quietdesk-data\visual'
    $null = [IO.Directory]::CreateDirectory($components)
    $null = [IO.Directory]::CreateDirectory($visualData)
    $exe = Join-Path $runDir 'QuietDesk.exe'
    Copy-Item -LiteralPath $mainFile -Destination $exe
    Copy-Item -LiteralPath $workerFile -Destination (Join-Path $components 'VisualWorker.exe')
    # A local empty store keeps the worker from importing personal screenshot rules.
    [IO.File]::WriteAllText((Join-Path $visualData 'rules.xml'), '<PopupQuiet><Rules /></PopupQuiet>')

    $start = [Diagnostics.ProcessStartInfo]::new()
    $start.FileName = $exe
    $start.WorkingDirectory = $runDir
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $start.Arguments = '--portable --silent --print-url --dry-run'
    $app = [Diagnostics.Process]::Start($start)
    $line = $app.StandardOutput.ReadLineAsync()
    if (-not $line.Wait(15000)) { throw 'Timed out waiting for the private dashboard URL.' }
    $pattern = '^QuietDesk Dashboard: (http://127\.0\.0\.1:[0-9]{1,5}/)\?token=([a-zA-Z0-9]+)$'
    $address = [regex]::Match([string]$line.Result, $pattern)
    if (-not $address.Success) { throw 'The test process did not report a private loopback URL.' }
    $handler = [Net.Http.HttpClientHandler]::new()
    $handler.UseProxy = $false
    $handler.AllowAutoRedirect = $false
    $client = [Net.Http.HttpClient]::new($handler)
    $client.BaseAddress = [uri]$address.Groups[1].Value
    $client.DefaultRequestHeaders.ExpectContinue = $false
    $client.DefaultRequestHeaders.Add('X-QuietDesk-Token', $address.Groups[2].Value)

    $state = Invoke-PanelApi GET '/api/state'
    $defaults = @($state.rules | Where-Object { $_.source.kind -eq 'builtin' })
    Assert-Check ($defaults.Count -ge 8) 'Fewer than eight built-in rules loaded.'
    Assert-Check (-not $state.status.simulationMode) 'The application reported simulation mode.'
    Assert-Check ($state.status.enabled -and $state.status.dryRun) 'Observation mode was not active at startup.'
    Assert-Check (Test-Path -LiteralPath (Join-Path $runDir 'quietdesk-data\config.json')) 'Portable config was not created.'
    $total = @($state.rules).Count
    $enabled = @($state.rules | Where-Object { $_.enabled }).Count
    Assert-Check ($state.status.totalRules -eq $total -and $state.status.enabledRules -eq $enabled) 'The initial rule counts disagree.'
    Write-Host "PASS loaded $($defaults.Count) default rules from the portable package"

    $null = Invoke-PanelApi POST '/api/config' @{enabled = $false}
    $state = Invoke-PanelApi GET '/api/state'
    Assert-Check (-not $state.status.enabled -and -not $state.config.enabled) 'The master switch did not pause.'
    foreach ($wanted in @($false, $true)) {
        $null = Invoke-PanelApi POST '/api/config' @{dryRun = $wanted}
        $state = Invoke-PanelApi GET '/api/state'
        Assert-Check (-not $state.status.enabled -and $state.status.dryRun -eq $wanted -and $state.config.dryRun -eq $wanted) 'The dry-run round trip failed.'
    }

    $group = $defaults | Group-Object -Property appName | Where-Object {
        @($_.Group | Where-Object { -not $_.enabled }).Count -eq 0
    } | Select-Object -First 1
    Assert-Check ($null -ne $group) 'No initially enabled application group was found.'
    foreach ($wanted in @($false, $true)) {
        $null = Invoke-PanelApi POST '/api/rules/toggle-app' @{appName = $group.Name; enabled = $wanted}
        $state = Invoke-PanelApi GET '/api/state'
        $members = @($state.rules | Where-Object { $_.appName -eq $group.Name })
        $wrong = @($members | Where-Object { $_.enabled -ne $wanted })
        $expected = $enabled
        if (-not $wanted) { $expected -= $group.Count }
        Assert-Check ($members.Count -eq $group.Count -and $wrong.Count -eq 0) 'An application rule did not follow its group switch.'
        Assert-Check ($state.status.totalRules -eq $total -and $state.status.enabledRules -eq $expected) 'The counts did not follow the group switch.'
    }
    $null = Invoke-PanelApi POST '/api/config' @{enabled = $true}
    $state = Invoke-PanelApi GET '/api/state'
    Assert-Check ($state.status.enabled -and $state.config.enabled -and $state.status.dryRun) 'The master switch did not resume in observation mode.'
    Write-Host 'PASS master switch, per-app switch, rule counts and dry-run round trips'

    $until = [DateTime]::UtcNow.AddSeconds(20)
    do {
        $visual = Invoke-PanelApi GET '/api/visual/state'
        if ($visual.available) { break }
        Start-Sleep -Milliseconds 200
    } while ([DateTime]::UtcNow -lt $until)
    Assert-Check ([bool]$visual.available) ("The bundled screenshot worker is unavailable. " + $visual.message)
    Assert-Check (-not $visual.learning -and @($visual.rules).Count -eq 0) 'The empty visual store did not start idle.'
    # A five-second sample is cancelled as soon as the armed-state read returns.
    try {
        $null = Invoke-PanelApi POST '/api/visual/learn' @{mode = 'timer'} 1200
        $armed = Invoke-PanelApi GET '/api/visual/state' @{} 700
    } finally {
        $null = Invoke-PanelApi POST '/api/visual/cancel'
    }
    $idle = Invoke-PanelApi GET '/api/visual/state'
    Assert-Check ($armed.learning -and $idle.available -and -not $idle.learning) 'The timer did not arm and cancel.'
    Assert-Check (@($idle.rules).Count -eq 0) 'The cancellation unexpectedly created a rule.'
    Write-Host 'PASS visual worker, timed sample arming and cancellation'

    $null = Invoke-PanelApi POST '/api/quit'
    Assert-Check ($app.WaitForExit(10000)) 'QuietDesk did not exit after the quit request.'
    Assert-Check ($app.ExitCode -eq 0) 'QuietDesk returned a nonzero exit code.'
    Write-Host 'PASS orderly shutdown'
} finally {
    if ($app) {
        if (-not $app.HasExited) {
            if ($client) { try { $null = Invoke-PanelApi POST '/api/quit' @{} 1500 } catch {} }
            if (-not $app.WaitForExit(3500)) { $app.Kill(); $app.WaitForExit() }
        }
        $app.Dispose()
    }
    if ($client) { $client.Dispose() }
    if (Test-Path -LiteralPath $runDir) { Remove-Item -LiteralPath $runDir -Recurse -Force }
}
