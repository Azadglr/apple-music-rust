@echo off
rem Avvia il client gia' compilato, senza cargo e da qualunque directory.
setlocal
set "APP=%~dp0target\release\apple-music-rust.exe"
if not exist "%APP%" (
  echo Binario non trovato: %APP%
  echo Compila prima con:  cargo build -p am-app --release
  pause
  exit /b 1
)
start "" "%APP%" %*
endlocal
