@echo off
setlocal
set "PYTHONUTF8=1"
"%~dp0.venv\Scripts\python.exe" "%~dp0voice_samples.py" %*
if not "%~1"=="" exit /b %errorlevel%
pause
