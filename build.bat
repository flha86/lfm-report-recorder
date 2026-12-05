@echo off
cargo build --release
if errorlevel 1 pause & exit /b 1
echo.
echo Fertig: target\release\lfm-report-recorder.exe
pause
