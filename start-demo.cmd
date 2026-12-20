@echo off
setlocal
rem Windows convenience launcher for the team's RustOS WSL distribution.
wsl.exe --distribution RustOS --cd "%~dp0." --exec bash ./run-demo.sh
if errorlevel 1 (
    echo Check that RustOS is installed in WSL, or run "bash run-demo.sh" from Linux.
    pause
)
