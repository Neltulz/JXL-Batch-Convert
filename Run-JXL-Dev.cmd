@echo off
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0Run-JXL-Dev.ps1" %*
if errorlevel 1 pause
