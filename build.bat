@echo off
setlocal

echo Building everything-rs (release)...
cd /d "%~dp0"
cargo build --release

if errorlevel 1 (
    echo.
    echo BUILD FAILED.
    pause
    exit /b 1
) else (
    echo.
    echo BUILD SUCCEEDED.
    echo Binary: %~dp0target\release\everything-rs.exe
    pause
)
