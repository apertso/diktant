@echo off
setlocal
set "PYTHONUTF8=1"
cd /d "%~dp0.." || exit /b 1
".venv\Scripts\python.exe" -m evals.voice_samples %*
if not "%~1"=="" exit /b %errorlevel%
pause
