@echo off
cd /d "%~dp0"
if not exist MaoMouse.exe (
  echo MaoMouse.exe nao encontrado. Rode compilar.bat primeiro.
  pause
  exit /b 1
)
"%~dp0MaoMouse.exe" %*
set "ERRO=%errorlevel%"
rem devolve o cursor do Windows mesmo se o app tiver travado
"%~dp0MaoMouse.exe" --restaurar-cursor
if not "%ERRO%"=="0" pause
exit /b %ERRO%
