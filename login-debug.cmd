@echo off
rem Login with full trace. Usage: login-debug.cmd your@email
if "%~1"=="" (
  echo Uso: login-debug.cmd tua@email
  exit /b 1
)
set AM_DEBUG_AUTH=D:\DeepSeek\tools\traccia.plist
target\release\apple-music-rust.exe --login-password --email %1
echo.
echo Traccia in D:\DeepSeek\tools\traccia.*
