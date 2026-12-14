# Imposta lo storefront e il servizio di chiavi, poi avvia l'app.
# Uso: .\scripts\setup.ps1 -Storefront it -Wrapper http://127.0.0.1:12340

param(
    [string]$Storefront = "it",
    [string]$Wrapper = "http://127.0.0.1:12340"
)

$ErrorActionPreference = "Stop"

$configDir = Join-Path $env:APPDATA "apple-music-rust\AppleMusicRust"
$configFile = Join-Path $configDir "config.toml"
New-Item -ItemType Directory -Force -Path $configDir | Out-Null

$example = Join-Path $PSScriptRoot "..\docs\config.example.toml"
$text = Get-Content $example -Raw
$text = $text -replace 'storefront = "it"', "storefront = `"$Storefront`""
$text = $text -replace 'wrapper_url = "http://127.0.0.1:12340"', "wrapper_url = `"$Wrapper`""
Set-Content -Path $configFile -Value $text -Encoding UTF8

Write-Host "Configurazione scritta in $configFile"
Write-Host "Passi successivi:"
Write-Host "  1. esporta i cookie di music.apple.com in cookies.txt"
Write-Host "  2. avvia il servizio wrapper"
Write-Host "  3. esegui: cargo run -p am-app --release"
