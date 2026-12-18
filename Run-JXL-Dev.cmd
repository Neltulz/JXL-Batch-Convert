@echo off
rem Always run the development launcher from this checkout.
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0Run-JXL-Dev.ps1" %*
if errorlevel 1 pause
