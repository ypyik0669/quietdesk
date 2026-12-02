@echo off
setlocal EnableExtensions DisableDelayedExpansion
pushd "%~dp0..\.." || exit /b 1
set "quietChecksFx=%SystemRoot%\Microsoft.NET\Framework64\v4.0.30319"
if not exist "%quietChecksFx%\csc.exe" set "quietChecksFx=%SystemRoot%\Microsoft.NET\Framework\v4.0.30319"
if not exist "%quietChecksFx%\csc.exe" goto missingCompiler
set "quietChecksResult=1"
:chooseStage
set "quietChecksStage=%TEMP%\PopupQuiet-checks-%RANDOM%-%RANDOM%-%RANDOM%"
if exist "%quietChecksStage%" goto chooseStage
mkdir "%quietChecksStage%" || goto noStage

echo Compiling the isolated visual matcher tests...
"%quietChecksFx%\csc.exe" /nologo /noconfig /nostdlib+ /langversion:5 /optimize+ /codepage:65001 ^
  /platform:anycpu /target:exe /main:VisualMatcherTests /lib:"%quietChecksFx%" ^
  /reference:mscorlib.dll,System.dll,System.Core.dll,System.Drawing.dll,System.Xml.dll ^
  /out:"%quietChecksStage%\VisualTests.exe" "visual\VisualMatcher.cs" "tests\visual-tests\VisualMatcherTests.cs"
if errorlevel 1 goto cleanup
"%quietChecksStage%\VisualTests.exe"
if errorlevel 1 goto cleanup

echo Compiling the monitor and filesystem tests with an in-memory desktop...
"%quietChecksFx%\csc.exe" /nologo /noconfig /nostdlib+ /langversion:5 /optimize+ /codepage:65001 ^
  /platform:anycpu /target:exe /main:LogicTests /lib:"%quietChecksFx%" ^
  /reference:mscorlib.dll,System.dll,System.Core.dll,System.Drawing.dll,System.Xml.dll ^
  /out:"%quietChecksStage%\LogicTests.exe" "visual\VisualMatcher.cs" ^
  "visual\Monitor.cs" "visual\RuleStore.cs" "tests\logic-tests\LogicTests.cs"
if errorlevel 1 goto cleanup
"%quietChecksStage%\LogicTests.exe"
if errorlevel 1 goto cleanup

echo Checking read-only observations and overlapping learned rules...
"%quietChecksFx%\csc.exe" /nologo /noconfig /nostdlib+ /langversion:5 /optimize+ /codepage:65001 ^
  /platform:anycpu /target:exe /main:FusionMonitorTests /lib:"%quietChecksFx%" ^
  /reference:mscorlib.dll,System.dll,System.Core.dll,System.Drawing.dll,System.Xml.dll ^
  /out:"%quietChecksStage%\FusionMonitorTests.exe" "visual\VisualMatcher.cs" ^
  "visual\Monitor.cs" "visual\RuleStore.cs" "tests\logic-tests\LogicTests.cs" ^
  "tests\logic-tests\FusionMonitorTests.cs"
if errorlevel 1 goto cleanup
"%quietChecksStage%\FusionMonitorTests.exe"
if errorlevel 1 goto cleanup
set "quietChecksResult=0"
:cleanup
rd /s /q "%quietChecksStage%"
popd
exit /b %quietChecksResult%

:missingCompiler
echo The Windows .NET Framework 4.8 desktop compiler is required.
popd
exit /b 1
:noStage
echo Cannot create the temporary test directory.
popd
exit /b 1
