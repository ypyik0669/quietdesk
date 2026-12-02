param([string]$SourceDir)

$ErrorActionPreference = 'Stop'
if (-not $SourceDir) {
    $parent = (Get-Item $PSScriptRoot).Parent
    while ($parent -and -not $SourceDir) {
        foreach ($candidate in @($parent.FullName, (Join-Path $parent.FullName 'visual'))) {
            if (Test-Path (Join-Path $candidate 'Desktop.cs')) { $SourceDir = $candidate; break }
        }
        $parent = $parent.Parent
    }
}
if (-not $SourceDir -or -not (Test-Path (Join-Path $SourceDir 'Desktop.cs'))) {
    throw 'Pass -SourceDir with the directory that contains Desktop.cs and app.manifest.'
}
$source = (Resolve-Path $SourceDir).Path
$compilerDir = Join-Path $env:SystemRoot 'Microsoft.NET\Framework64\v4.0.30319'
if (-not (Test-Path (Join-Path $compilerDir 'csc.exe'))) {
    $compilerDir = Join-Path $env:SystemRoot 'Microsoft.NET\Framework\v4.0.30319'
}
$compiler = Join-Path $compilerDir 'csc.exe'
if (-not (Test-Path $compiler)) { throw 'The .NET Framework 4.8 desktop compiler was not found.' }

$run = Join-Path ([IO.Path]::GetTempPath()) ('PopupQuiet-Test-' + [guid]::NewGuid().ToString('N'))
$inputDir = Join-Path $run 'input'
$resultDir = Join-Path $run 'result'
$null = New-Item -ItemType Directory -Path $inputDir, $resultDir -Force
$options = @('/nologo', '/noconfig', '/nostdlib+', '/langversion:5', '/codepage:65001',
    '/target:exe', '/platform:anycpu', '/main:PopupQuiet.WindowsAcceptance',
    ('/out:' + (Join-Path $inputDir 'WindowsAcceptance.exe')), ('/win32manifest:' + (Join-Path $source 'app.manifest')),
    ('/lib:' + $compilerDir + ',' + $compilerDir + '\WPF'),
    '/r:mscorlib.dll,System.dll,System.Core.dll,System.Windows.Forms.dll,System.Drawing.dll',
    '/r:System.Xml.dll,System.Xml.Linq.dll,System.Runtime.Serialization.dll,Accessibility.dll',
    '/r:WindowsBase.dll,UIAutomationTypes.dll,UIAutomationClient.dll,System.Configuration.dll')
foreach ($name in @('VisualMatcher.cs', 'Desktop.cs', 'RuleStore.cs', 'Monitor.cs')) {
    $options += Join-Path $source $name
}
$options += Join-Path $PSScriptRoot 'WindowsAcceptance.cs'
& $compiler @options
if ($LASTEXITCODE -ne 0) { throw 'The Windows acceptance executable did not compile.' }

$guestCommand = @'
@echo off
if /i not "%USERNAME%"=="WDAGUtilityAccount" exit /b 2
chcp 65001 >nul
C:\PopupQuietTest\Input\WindowsAcceptance.exe --acceptance > C:\PopupQuietTest\Result\acceptance.txt 2>&1
set "testStatus=%errorlevel%"
> C:\PopupQuietTest\Result\done.tmp echo %testStatus%
move /y C:\PopupQuietTest\Result\done.tmp C:\PopupQuietTest\Result\done.txt >nul
type C:\PopupQuietTest\Result\acceptance.txt
'@
[IO.File]::WriteAllText((Join-Path $inputDir 'run.cmd'), $guestCommand.Replace("`r`n", "`n").Replace("`n", "`r`n"), [Text.Encoding]::ASCII)
$xmlInput = [Security.SecurityElement]::Escape($inputDir)
$xmlResult = [Security.SecurityElement]::Escape($resultDir)
$configuration = @"
<Configuration>
  <Networking>Disable</Networking><ClipboardRedirection>Disable</ClipboardRedirection><AudioInput>Disable</AudioInput>
  <MappedFolders>
    <MappedFolder><HostFolder>$xmlInput</HostFolder><SandboxFolder>C:\PopupQuietTest\Input</SandboxFolder><ReadOnly>true</ReadOnly></MappedFolder>
    <MappedFolder><HostFolder>$xmlResult</HostFolder><SandboxFolder>C:\PopupQuietTest\Result</SandboxFolder><ReadOnly>false</ReadOnly></MappedFolder>
  </MappedFolders>
  <LogonCommand><Command>cmd.exe /k C:\PopupQuietTest\Input\run.cmd</Command></LogonCommand>
</Configuration>
"@
$configPath = Join-Path $run 'Acceptance.wsb'
[IO.File]::WriteAllText($configPath, $configuration, [Text.UTF8Encoding]::new($false))
Write-Host "Opening Windows Sandbox. Results will be written under $resultDir"
Start-Process -FilePath $configPath
$done = Join-Path $resultDir 'done.txt'
$deadline = [DateTime]::UtcNow.AddMinutes(4)
while (-not (Test-Path $done) -and [DateTime]::UtcNow -lt $deadline) { Start-Sleep -Seconds 1 }
if (-not (Test-Path $done)) { throw "No result yet. Check the Sandbox window and $resultDir" }
Get-Content (Join-Path $resultDir 'acceptance.txt') -Raw -Encoding UTF8
if ([int](Get-Content $done -Raw) -ne 0) { throw 'Windows desktop acceptance tests failed.' }
Write-Host 'Finished. You can close Windows Sandbox.'
