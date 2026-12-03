@echo off
rem ============================================================================
rem  Package FS5D Data Viewer as FS5D_Viewer.exe (runs on a PC WITHOUT Python)
rem
rem  Run this file on a PC WITH Python (only needed once after each change to the program).
rem  Result: dist\FS5D_Viewer.exe  -> copy it to the other PC and double-click to run.
rem
rem  Options (can be combined, e.g. build_exe.bat folder window):
rem    (none)      = a single .exe file, UI opens in the BROWSER, with a black console window (terminal)
rem    folder      = a dist\FS5D_Viewer\ folder (starts faster,
rem                  no unpacking to %TEMP% on every start)
rem    noconsole   = NO console window. Quit with the "Thoat" (Quit) button in the UI,
rem                  or it stops by itself ~45 s after the last browser tab is closed.
rem    window      = UI in its OWN WINDOW (no browser needed), no console window.
rem                  Closing the window quits the program. Needs Microsoft Edge WebView2 Runtime
rem                  (built into Windows 11 and most Windows 10). Adds pywebview (a few MB).
rem                  FS5D_Viewer.exe --browser  = still opens in the browser as before.
rem ============================================================================
setlocal
cd /d "%~dp0"

where python >nul 2>nul || (echo Python not found. Install Python from python.org and run this again. & pause & exit /b 1)

set MODE=--onefile
set WIN=--console
set FOLDER=
set APPWIN=
for %%A in (%*) do (
  if /i "%%~A"=="folder" (set MODE=--onedir& set FOLDER=1)
  if /i "%%~A"=="noconsole" set WIN=--noconsole
  if /i "%%~A"=="window" (set WIN=--noconsole& set APPWIN=1)
)

echo [1/2] Installing / updating PyInstaller ...
python -m pip install --upgrade pyinstaller || (echo Installing PyInstaller failed. & pause & exit /b 1)

rem window: bundle pywebview; otherwise keep it OUT of the .exe (else the .exe would open its own window)
if defined APPWIN (
  python -m pip install --upgrade pywebview || (echo Installing pywebview failed. & pause & exit /b 1)
  set WV=--hidden-import webview --hidden-import clr --collect-all webview
) else (
  set WV=--exclude-module webview --exclude-module clr --exclude-module pythonnet
)

set UI=browser
if defined APPWIN set UI=own window
echo [2/2] Packaging (%MODE% %WIN%, UI: %UI%) ...
python -m PyInstaller --noconfirm --clean %MODE% %WIN% %WV% ^
  --name FS5D_Viewer ^
  --icon "static\fs5d.ico" ^
  --add-data "static;static" ^
  --hidden-import tkinter --hidden-import tkinter.filedialog ^
  fs5d_viewer.py || (echo Packaging failed. & pause & exit /b 1)

echo.
if defined FOLDER (echo Done: dist\FS5D_Viewer\FS5D_Viewer.exe  - copy the WHOLE dist\FS5D_Viewer folder to the other PC.) else (echo Done: dist\FS5D_Viewer.exe)
echo The build\ folder and FS5D_Viewer.spec are only used while packaging and can be deleted.
pause
