@echo off
setlocal
set "PYTHONUTF8=1"
if not exist "%~dp0.venv\Scripts\python.exe" (
  echo Run the setup steps in README.md first.
  exit /b 1
)
"%~dp0.venv\Scripts\python.exe" -u "%~dp0golden.py" %*
