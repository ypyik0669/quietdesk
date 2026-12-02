@echo off
setlocal
pushd "%~dp0" || exit /b 1
set "fx=%SystemRoot%\Microsoft.NET\Framework64\v4.0.30319"
if not exist "%fx%\csc.exe" set "fx=%SystemRoot%\Microsoft.NET\Framework\v4.0.30319"
if not exist "%fx%\csc.exe" (
    echo Microsoft .NET Framework 4.8 with the desktop C# compiler is required.
    popd
    exit /b 1
)
if not exist "build" mkdir "build" || exit /b 1
set "icon="
if exist "app.ico" set "icon=/win32icon:app.ico"
"%fx%\csc.exe" /nologo /noconfig /nostdlib+ /langversion:5 /platform:anycpu ^
    /target:winexe /optimize+ /codepage:65001 /out:"build\VisualWorker.exe" ^
    /win32manifest:app.manifest %icon% /lib:"%fx%" /lib:"%fx%\WPF" ^
    /reference:mscorlib.dll,System.dll,System.Core.dll,System.Drawing.dll,System.Windows.Forms.dll ^
    /reference:System.Xml.dll,System.Xml.Linq.dll,System.Runtime.Serialization.dll,Accessibility.dll ^
    /reference:WindowsBase.dll,UIAutomationClient.dll,UIAutomationTypes.dll,System.Configuration.dll *.cs
set "result=%errorlevel%"
if "%result%"=="0" echo Built "%CD%\build\VisualWorker.exe"
popd
exit /b %result%
