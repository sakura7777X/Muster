@echo off
setlocal
cd /d "%~dp0"
set "MUSTER_DATA=%LOCALAPPDATA%\Muster\trial-0.2.1"
set "MUSTER_ORIGIN=http://localhost:8787"
if not exist "muster-server.exe" goto missing
if not exist "web\dist\index.html" goto missing
if not exist "%MUSTER_DATA%\muster.sqlite" (
  muster-server.exe init Sakura >nul
  if errorlevel 1 goto failed
  muster-server.exe set-pin Sakura
  if errorlevel 1 goto failed
  echo Browser key:
  muster-server.exe web-key Sakura
  if errorlevel 1 goto failed
)
echo Open http://localhost:8787 in your browser once the server is ready.
echo For a new browser key, run this in a separate terminal in this folder:
echo muster-server.exe --data "%MUSTER_DATA%" web-key Sakura
echo Press Ctrl+C to stop.
muster-server.exe serve
if errorlevel 1 goto failed
exit /b 0
:missing
echo Extract the full Windows trial archive before running this launcher.
:failed
pause
exit /b 1
