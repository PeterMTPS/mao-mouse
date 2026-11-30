@echo off
cd /d "%~dp0"
where cargo >nul 2>&1
if errorlevel 1 (
  echo Rust nao encontrado. Instale em https://rustup.rs e tente de novo.
  pause
  exit /b 1
)
rem caminho curto: target\ dentro desta pasta pode passar do limite de caminho do Windows
set "CARGO_TARGET_DIR=%LOCALAPPDATA%\MaoMouse\target"
cargo build --release
if errorlevel 1 (
  pause
  exit /b 1
)
copy /y "%CARGO_TARGET_DIR%\release\MaoMouse.exe" . >nul
copy /y "%CARGO_TARGET_DIR%\release\DirectML.dll" . >nul
echo MaoMouse.exe atualizado.
pause
