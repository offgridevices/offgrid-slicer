@echo off
rem OffGrid Slicer on Windows: the same words as on a Mac.
rem   make install            build OffGrid Slicer, install it for you and open it
rem   make install CHECK=1    the same, after formatting, clippy and every test
rem   make build              build only (target\release\offgrid-slicer.exe)
rem   make package            build, then pack the zip for other PCs (target\dist)
rem   make check              formatting, clippy and every test
rem   make uninstall          remove the installed app (keeps your settings)
rem In PowerShell type .\make install (PowerShell does not look in this folder
rem by itself). The work is done by scripts\install-windows.ps1; the
rem execution policy is bypassed for that one run only, nothing is changed.
setlocal
cd /d "%~dp0"
set "PS=powershell.exe -NoProfile -ExecutionPolicy Bypass -File"
set "EXTRA="
rem Command Prompt splits CHECK=1 into two words, CHECK and 1.
if /i "%~2"=="CHECK" if "%~3"=="1" set "EXTRA=-Check"
if /i "%~1"=="install" goto install
if /i "%~1"=="build" goto build
if /i "%~1"=="package" goto package
if /i "%~1"=="check" goto check
if /i "%~1"=="uninstall" goto uninstall
echo make install            build OffGrid Slicer, install it for you and open it
echo make install CHECK=1    the same, after formatting, clippy and every test
echo make build              build only
echo make package            build, then pack the zip for other PCs
echo make check              formatting, clippy and every test
echo make uninstall          remove the installed app (keeps your settings)
exit /b 0

:install
%PS% scripts\install-windows.ps1 %EXTRA%
exit /b %errorlevel%

:build
%PS% scripts\install-windows.ps1 -BuildOnly %EXTRA%
exit /b %errorlevel%

:package
%PS% scripts\install-windows.ps1 -BuildOnly %EXTRA%
if errorlevel 1 exit /b %errorlevel%
%PS% scripts\package-windows.ps1
exit /b %errorlevel%

:check
%PS% scripts\install-windows.ps1 -CheckOnly
exit /b %errorlevel%

:uninstall
%PS% scripts\uninstall-windows.ps1
exit /b %errorlevel%
