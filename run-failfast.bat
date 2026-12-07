@echo off
setlocal
chcp 65001 >nul
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0SteamLoginBooster.ps1" -FastFail -RestartSteam %*
set "CODE=%ERRORLEVEL%"
if "%~1"=="" pause
exit /b %CODE%