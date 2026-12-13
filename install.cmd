@echo off
rem Double-click this file to install OffGrid Slicer on Windows (the same as
rem typing "make install" in this folder). The window stays open at the end
rem so you can read what happened.
cd /d "%~dp0"
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\install-windows.ps1
echo.
pause
