@echo off
setlocal
cd /d "%~dp0"
if exist "target\release\hf-access-desk.exe" (
  start "" "%~dp0target\release\hf-access-desk.exe"
  exit /b 0
)
powershell -ExecutionPolicy Bypass -File "%~dp0scripts\build-renderer.ps1"
if errorlevel 1 (
  pause
  exit /b 1
)
cargo run --locked --release
if errorlevel 1 pause
