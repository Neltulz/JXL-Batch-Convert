@echo off
setlocal
set "JXL_POWERSHELL=pwsh.exe"
where /q pwsh.exe
if errorlevel 1 set "JXL_POWERSHELL=powershell.exe"

"%JXL_POWERSHELL%" -NoProfile -ExecutionPolicy Bypass -File "%~dp0Run-JXL.ps1" %*
set "JXL_EXIT_CODE=%ERRORLEVEL%"
if not "%JXL_EXIT_CODE%"=="0" pause
exit /b %JXL_EXIT_CODE%
