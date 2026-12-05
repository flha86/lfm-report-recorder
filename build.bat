@echo off
cargo build --release
if errorlevel 1 (
    echo.
    echo Build fehlgeschlagen - siehe Meldungen oben.
    pause
    exit /b 1
)
exit
