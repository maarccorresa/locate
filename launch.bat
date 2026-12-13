@echo off
cd /d "%~dp0"
set EXE=target\x86_64-pc-windows-gnu\release\locate.exe

if not exist "%EXE%" (
    echo Building everything-rs...
    cargo build --release
    if errorlevel 1 (
        echo BUILD FAILED
        pause
        exit /b 1
    )
)

"%EXE%"
if errorlevel 1 (
    echo App exited with error.
    pause
)
