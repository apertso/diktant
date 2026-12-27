@echo off
setlocal
set "PYTHONUTF8=1"
cd /d "%~dp0.." || exit /b 1
if not exist ".venv\Scripts\python.exe" (
  echo Run the setup steps in docs\BUILD.md first.
  exit /b 1
)
".venv\Scripts\python.exe" -u -m evals.golden %*
