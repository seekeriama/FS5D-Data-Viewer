@echo off
rem Start FS5D Data Viewer. A fs5d_YYYYMMDD_HHMM folder can be dragged and dropped onto this file.
cd /d "%~dp0"
python fs5d_viewer.py %1
if errorlevel 1 pause
