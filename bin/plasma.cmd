@echo off
setlocal
set "root=%~dp0.."
set "cli=%root%\packages\cli\dist\plasma.exe"
if not exist "%cli%" (
  echo plasma is not built yet; run %root%\install.ps1 1>&2
  exit /b 1
)
set "PLASMA_SELF_RELOAD_STATE=%TEMP%\plasma-reload-%RANDOM%%RANDOM%"
type nul > "%PLASMA_SELF_RELOAD_STATE%"
:run
"%cli%" %*
set "status=%ERRORLEVEL%"
rem Exit code 75 asks for a relaunch after the installed binary was replaced.
if "%status%"=="75" goto run
del /q "%PLASMA_SELF_RELOAD_STATE%" 2>nul
exit /b %status%
