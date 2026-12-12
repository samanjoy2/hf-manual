@echo off
setlocal
cd /d "%~dp0"
if exist "target\release\hf-access-desk.exe" (
  start "" "%~dp0target\release\hf-access-desk.exe"
  exit /b 0
)
where cargo >nul 2>&1
if errorlevel 1 (
  echo Install the Rust MSVC toolchain to launch from source.
  pause
  exit /b 1
)
cargo run --locked --release
if errorlevel 1 pause
