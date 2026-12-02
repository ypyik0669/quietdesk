<#
.SYNOPSIS
    Checks first-encounter dismissal on a dedicated Windows desktop.
.EXAMPLE
    .\Test-AutoDetection.ps1 -PackageDir C:\QuietDesk -FixtureExe C:\test\UnlistedClient.exe
.EXAMPLE
    .\Test-AutoDetection.ps1 -PackageDir .\dist -DedicatedDesktop
.DESCRIPTION
    Run in Windows Sandbox, or pass -DedicatedDesktop from an isolated, unlocked
    test session. Keep the generated fixture in the foreground during the test.
    -FixtureExe accepts a binary compiled from the adjacent UnlistedClient.c.
    Otherwise the script compiles it with a local Visual Studio C or MinGW compiler.
    The core cases use English text so they also run on English-only installations.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)] [string]$PackageDir,
    [string]$FixtureExe,
    [switch]$DedicatedDesktop,
    [switch]$ChinesePainted
)

Set-StrictMode -Version 2.0
$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT' -or -not [Environment]::UserInteractive) {
    throw 'This test requires an interactive Windows desktop.'
}
if (-not $DedicatedDesktop) {
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    try {
        $sandboxAccount = $identity.Name.Split('\')[-1] -ieq 'WDAGUtilityAccount' -and
            $identity.User.Value -match '^S-1-5-21-[\d-]+-504$'
    } finally { $identity.Dispose() }
    $bios = Get-ItemProperty -LiteralPath 'HKLM:\HARDWARE\DESCRIPTION\System\BIOS' -ErrorAction SilentlyContinue
    if (-not ($sandboxAccount -and $bios -and $bios.SystemManufacturer -eq 'Microsoft Corporation' -and $bios.SystemProductName -eq 'Virtual Machine')) {
        throw 'Run in Windows Sandbox, or use -DedicatedDesktop in a separate, unlocked test desktop session. QuietDesk will be allowed to dismiss fixture cards there.'
    }
}
foreach ($name in @('Local\QuietDesk_SingleInstance_Mutex_V1','Local\PopupQuiet.Desktop.1')) {
    $existing = $null
    if ([Threading.Mutex]::TryOpenExisting($name, [ref]$existing)) {
        $existing.Dispose()
        throw 'Another QuietDesk instance is using this desktop session. Use a fresh test session.'
    }
}

if (-not ('QuietDeskTestForeground' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class QuietDeskTestForeground {
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window, out uint process);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr window);
    public static uint ProcessId() {
        uint pid;
        GetWindowThreadProcessId(GetForegroundWindow(), out pid);
        return pid;
    }
}
'@
}
Add-Type -AssemblyName System.Net.Http
$source = (Get-Item -LiteralPath $PackageDir).FullName
if (-not (Test-Path -LiteralPath (Join-Path $source 'QuietDesk.exe'))) {
    $nested = Join-Path $source 'QuietDesk'
    if (Test-Path -LiteralPath (Join-Path $nested 'QuietDesk.exe')) { $source = $nested }
}
$runDir = Join-Path ([IO.Path]::GetTempPath()) ('QuietDesk-AutoTest-' + [guid]::NewGuid().ToString('N'))
$tokenId = [guid]::NewGuid().ToString('N').Substring(0,8)
$app = $null
$currentFixture = $null
$http = $null

function Ensure([bool]$condition, [string]$message) {
    if (-not $condition) { throw $message }
}
function Stop-OwnedProcess($process) {
    if (-not $process) { return }
    try {
        if (-not $process.HasExited) {
            $null = $process.CloseMainWindow()
            if (-not $process.WaitForExit(1200)) {
                $process.Kill()
                $null = $process.WaitForExit(4000)
            }
        }
    } finally { $process.Dispose() }
}
function Check-Foreground($process) {
    if ($process.HasExited -or [QuietDeskTestForeground]::ProcessId() -ne $process.Id) {
        # Quit our isolated engine immediately if the foreground guard is lost.
        if ($app -and -not $app.HasExited) { $app.Kill() }
        throw 'The fixture exited or lost the foreground. Keep the dedicated test desktop visible and unlocked.'
    }
}
function Panel([string]$path, $payload) {
    if ($null -eq $payload) {
        $reply = $http.GetAsync($path).GetAwaiter().GetResult()
    } else {
        $json = ConvertTo-Json -InputObject $payload -Compress
        $body = [Net.Http.StringContent]::new($json,[Text.Encoding]::UTF8,'application/json')
        try { $reply = $http.PostAsync($path,$body).GetAwaiter().GetResult() }
        finally { $body.Dispose() }
    }
    try {
        if (-not $reply.IsSuccessStatusCode) { throw "Private control request $path returned $([int]$reply.StatusCode)." }
        return (ConvertFrom-Json -InputObject ($reply.Content.ReadAsStringAsync().GetAwaiter().GetResult()))
    } finally { $reply.Dispose() }
}
function Compile-Fixture([string]$output) {
    $inputFile = Join-Path $PSScriptRoot 'UnlistedClient.c'
    $approved = $FixtureExe
    if (-not $approved -and (Test-Path -LiteralPath (Join-Path $PSScriptRoot 'UnlistedClient.exe'))) {
        $approved = Join-Path $PSScriptRoot 'UnlistedClient.exe'
    }
    if ($approved) { Copy-Item -LiteralPath $approved -Destination $output; return }
    $cl = Get-Command 'cl.exe' -CommandType Application -ErrorAction SilentlyContinue
    $gcc = Get-Command 'x86_64-w64-mingw32-gcc.exe','gcc.exe' -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    Push-Location -LiteralPath $runDir
    try {
        if ($cl) {
            & $cl.Source /nologo /TC /std:c11 /utf-8 /O2 "/Fe$output" $inputFile user32.lib gdi32.lib /link /SUBSYSTEM:WINDOWS | Out-Host
        } elseif ($gcc) {
            & $gcc.Source '-std=c11' '-O2' '-municode' '-mwindows' '-finput-charset=UTF-8' $inputFile '-luser32' '-lgdi32' '-o' $output | Out-Host
        } else {
            throw 'Supply -FixtureExe built from UnlistedClient.c or run with a local cl.exe or MinGW-w64 gcc.exe on PATH.'
        }
        Ensure ($LASTEXITCODE -eq 0 -and (Test-Path -LiteralPath $output)) 'Could not compile UnlistedClient.c.'
    } finally { Pop-Location }
}
function Launch-Fixture([string]$path, [string]$flags) {
    $start = [Diagnostics.ProcessStartInfo]::new()
    $start.FileName = $path
    $start.WorkingDirectory = $runDir
    $start.Arguments = $flags
    $start.UseShellExecute = $false
    $proc = [Diagnostics.Process]::Start($start)
    try {
        $until = [DateTime]::UtcNow.AddSeconds(8)
        do {
            $proc.Refresh()
            if ($proc.HasExited) { throw 'The test fixture exited during startup.' }
            if ($proc.MainWindowHandle -ne [IntPtr]::Zero) {
                if ([QuietDeskTestForeground]::ProcessId() -ne $proc.Id) {
                    $null = [QuietDeskTestForeground]::SetForegroundWindow($proc.MainWindowHandle)
                }
                if ([QuietDeskTestForeground]::ProcessId() -eq $proc.Id) { return $proc }
            }
            Start-Sleep -Milliseconds 80
        } while ([DateTime]::UtcNow -lt $until)
        throw 'Could not activate the fixture window on this test desktop.'
    } catch { Stop-OwnedProcess $proc; throw }
}

try {
    $visual = Join-Path $runDir 'quietdesk-data\visual'
    $null = [IO.Directory]::CreateDirectory($visual)
    [IO.File]::WriteAllText((Join-Path $visual 'rules.xml'),'<PopupQuiet><Rules /></PopupQuiet>')
    foreach ($file in @('QuietDesk.exe','components\VisualWorker.exe','components\OcrWorker.exe',
                         'components\tessdata\eng.traineddata','components\tessdata\chi_sim.traineddata')) {
        $dest = Join-Path $runDir $file
        $null = [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($dest))
        Copy-Item -LiteralPath (Join-Path $source $file) -Destination $dest
    }
    $template = Join-Path $runDir 'UnlistedClient.exe'
    Compile-Fixture $template
    $cases = @(
        @{name='native'; flags='--controls --english'; via='auto:uia'},
        @{name='painted'; flags='--english --light'; via='auto:ocr'},
        @{name='ordinary'; flags='--english --ordinary'; via=''},
        @{name='payment'; flags='--english --payment'; via=''},
        @{name='late'; flags='--english --late --motion'; via='auto:ocr'},
        @{name='repeat'; flags='--english --repeat'; via='auto:ocr'},
        @{name='sticky'; flags='--english --sticky'; via='auto:ocr'}
    )
    if ($ChinesePainted) { $cases += @{name='chinese'; flags=''; via='auto:ocr'} }

    foreach ($case in $cases) {
        $basename = 'UnlistedCloud' + $tokenId + $case.name + '.exe'
        $fixturePath = Join-Path $runDir $basename
        Copy-Item -LiteralPath $template -Destination $fixturePath
        $currentFixture = Launch-Fixture $fixturePath $case.flags
        $fixtureHwnd = $currentFixture.MainWindowHandle
        Check-Foreground $currentFixture
        if (-not $app) {
            $info = [Diagnostics.ProcessStartInfo]::new()
            $info.FileName = Join-Path $runDir 'QuietDesk.exe'
            $info.WorkingDirectory = $runDir
            $info.Arguments = '--portable --silent --print-url'
            $info.UseShellExecute = $false
            $info.CreateNoWindow = $true
            $info.RedirectStandardOutput = $true
            $app = [Diagnostics.Process]::Start($info)
            $line = $app.StandardOutput.ReadLineAsync()
            $deadline = [DateTime]::UtcNow.AddSeconds(15)
            while (-not $line.IsCompleted -and [DateTime]::UtcNow -lt $deadline) {
                Check-Foreground $currentFixture
                Start-Sleep -Milliseconds 70
            }
            Ensure $line.IsCompleted 'Timed out waiting for the private dashboard URL.'
            $match = [regex]::Match([string]$line.Result,'^QuietDesk Dashboard: (http://127\.0\.0\.1:[0-9]{1,5}/)\?token=([a-fA-F0-9]{32})$')
            Ensure $match.Success 'The private test process returned an unexpected dashboard URL.'
            $handler = [Net.Http.HttpClientHandler]::new()
            $handler.UseProxy = $false
            $handler.AllowAutoRedirect = $false
            $http = [Net.Http.HttpClient]::new($handler)
            $http.BaseAddress = [uri]$match.Groups[1].Value
            $http.Timeout = [TimeSpan]::FromSeconds(4)
            $http.DefaultRequestHeaders.ExpectContinue = $false
            $http.DefaultRequestHeaders.Add('X-QuietDesk-Token',$match.Groups[2].Value)
            $state = Panel '/api/state' $null
            Ensure ($state.config.enabled -and $state.config.autoDetect -and -not $state.config.dryRun -and
                -not $state.status.simulationMode -and $state.status.ocrAvailable) 'The packaged, default-on automatic engine and OCR are required.'
        } else {
            $null = Panel '/api/config' @{enabled=$true}
        }

        $expectedTitle = 'Cloud files - offer dismissed'
        $expectedAttempts = 1
        $holdSeconds = 0
        if (-not $case.via) {
            $expectedTitle = 'Cloud files'
            $expectedAttempts = 0
            $holdSeconds = 8
        } elseif ($case.name -eq 'repeat') {
            $expectedTitle = 'Cloud files - dismissed twice'
            $expectedAttempts = 2
        } elseif ($case.name -eq 'sticky') {
            $expectedTitle = 'Cloud files - decline received once'
            $holdSeconds = 10
        }
        $stopwatch = [Diagnostics.Stopwatch]::StartNew()
        $stable = $null
        $passed = $false
        $sawFirstDismissal = $false
        do {
            Check-Foreground $currentFixture
            $currentFixture.Refresh()
            Ensure ($currentFixture.MainWindowHandle -eq $fixtureHwnd) ('The main window was replaced in ' + $case.name)
            $title = $currentFixture.MainWindowTitle
            Ensure ($title -ne 'Fixture purchase touched') ('The purchase action was touched in ' + $case.name)
            Ensure ($title -ne 'Fixture duplicate decline touched') 'The same visible card received more than one decline.'
            $state = Panel '/api/state' $null
            $events = @($state.auditLogs | Where-Object { $_.processName -ieq $basename -and $_.ruleId -like 'auto:*' -and $_.outcome -eq 'attempted' })
            Ensure ($events.Count -le $expectedAttempts) ('Unexpected extra automatic click in ' + $case.name)
            Ensure (@($events | Where-Object { $_.ruleId -ne $case.via }).Count -eq 0) ('Unexpected detection method in ' + $case.name)
            if (-not $case.via) { Ensure ($title -eq $expectedTitle) ('Expected to preserve ' + $case.name) }
            if ($case.name -eq 'repeat' -and $title -eq 'Cloud files - offer dismissed') { $sawFirstDismissal = $true }
            if ($title -eq $expectedTitle -and $events.Count -eq $expectedAttempts) {
                if (-not $stable) { $stable = [Diagnostics.Stopwatch]::StartNew() }
                if ($stable.Elapsed.TotalSeconds -ge $holdSeconds) {
                    $passed = $true
                    break
                }
            } else { $stable = $null }
            Start-Sleep -Milliseconds 120
        } while ($stopwatch.Elapsed.TotalSeconds -lt 36)
        Ensure $passed ("{0} ended with title '{1}' and {2} automatic clicks. Expected '{3}' and {4}." -f $case.name,$title,$events.Count,$expectedTitle,$expectedAttempts)
        if ($case.name -eq 'repeat') { Ensure $sawFirstDismissal 'The first dismissal was never observed.' }
        Check-Foreground $currentFixture
        $null = Panel '/api/config' @{enabled=$false}
        Write-Host ("PASS {0} kept the same window with title '{1}' and {2} automatic clicks." -f $case.name,$title,$expectedAttempts)
        Stop-OwnedProcess $currentFixture
        $currentFixture = $null
    }
    $null = Panel '/api/quit' @{}
    Ensure ($app.WaitForExit(10000) -and $app.ExitCode -eq 0) 'The test instance did not shut down cleanly.'
} finally {
    if ($app) {
        if (-not $app.HasExited -and $http) { try { $null = Panel '/api/quit' @{} } catch {} }
        if (-not $app.WaitForExit(2000)) { $app.Kill(); $null = $app.WaitForExit(4000) }
        $app.Dispose()
    }
    if ($http) { $http.Dispose() }
    if ($currentFixture) { Stop-OwnedProcess $currentFixture }
    # Recover only helpers whose executable is inside our unique temporary copy.
    foreach ($name in @('OcrWorker','VisualWorker')) {
        $expected = Join-Path $runDir ('components\' + $name + '.exe')
        foreach ($p in @(Get-Process -Name $name -ErrorAction SilentlyContinue)) {
            try {
                if ($p.MainModule.FileName -ieq $expected -and -not $p.HasExited) {
                    if (-not $p.WaitForExit(800)) { $p.Kill(); $null = $p.WaitForExit(4000) }
                }
            } catch [ComponentModel.Win32Exception] {
                # A different session's protected helper is outside this test.
            } catch [InvalidOperationException] {
                # The helper already exited.
            } finally { $p.Dispose() }
        }
    }
    if (Test-Path -LiteralPath $runDir) { Remove-Item -LiteralPath $runDir -Recurse -Force }
}
