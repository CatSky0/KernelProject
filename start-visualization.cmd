@echo off
setlocal
where py >nul 2>&1
if not errorlevel 1 (
    py -3 -B "%~dp0visualization\serve.py" %*
    exit /b
)
where python >nul 2>&1
if errorlevel 1 (
    echo Python 3.10+ is required. Run bash run-visualization.sh in WSL if Python is available there.
    exit /b 1
)
python -B "%~dp0visualization\serve.py" %*
exit /b
