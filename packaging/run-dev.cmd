@echo off
if /i "%~nx1"=="HexNotch.exe" goto launch
%*
exit /b %errorlevel%

:launch
powershell.exe -NoProfile -File "%~dp0register-dev.ps1" -ExecutablePath "%~f1" -Launch
exit /b %errorlevel%
