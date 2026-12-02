@echo off
setlocal EnableExtensions
pushd "%~dp0" || exit /b 1
call "visual\build.cmd"
if errorlevel 1 goto fail
cargo build --locked --release --target-dir target
if errorlevel 1 goto fail
if not exist "ocr\dist\OcrWorker.exe" (
    echo Run python ocr\build_ocr.py --output ocr\dist to prepare the offline OCR component.
    goto fail
)
if not exist "dist\components" mkdir "dist\components"
if errorlevel 1 goto fail
copy /y "target\release\quietdesk.exe" "dist\QuietDesk.exe" >nul || goto fail
copy /y "visual\build\VisualWorker.exe" "dist\components\VisualWorker.exe" >nul || goto fail
copy /y "ocr\dist\OcrWorker.exe" "dist\components\OcrWorker.exe" >nul || goto fail
if not exist "dist\components\tessdata" mkdir "dist\components\tessdata"
for %%L in (chi_sim eng) do copy /y "ocr\dist\tessdata\%%L.traineddata" "dist\components\tessdata\%%L.traineddata" >nul || goto fail
copy /y "ocr\THIRD-PARTY.txt" "dist\THIRD-PARTY.txt" >nul || goto fail
xcopy /i /q /y "ocr\licenses\*" "dist\licenses\" >nul || goto fail
for %%F in (*.txt) do copy /y "%%F" "dist\" >nul || goto fail
echo Built dist\QuietDesk.exe with the offline OCR and manual capture components.
popd
exit /b 0
:fail
popd
exit /b 1
