# Imposta lo storefront e prepara la configurazione, poi avvia l'app.
# Uso: .\scripts\setup.ps1 -Storefront it

param(
    [string]$Storefront = "it"
)

$ErrorActionPreference = "Stop"

$configDir = Join-Path $env:APPDATA "apple-music-rust\AppleMusicRust"
$configFile = Join-Path $configDir "config.toml"
New-Item -ItemType Directory -Force -Path $configDir | Out-Null

$example = Join-Path $PSScriptRoot "..\docs\config.example.toml"
$text = Get-Content $example -Raw
$text = $text -replace '#? ?storefront = "it"', "storefront = `"$Storefront`""
Set-Content -Path $configFile -Value $text -Encoding UTF8

Write-Host "Configurazione scritta in $configFile"
Write-Host "Passi successivi:"
Write-Host "  1. accedi con: cargo run -p am-app --release -- --login-password --email <email>"
Write-Host "  2. oppure importa i cookie con: cargo run -p am-app --release -- --login --cookie-file cookies.txt"
Write-Host "  3. avvia l'app: cargo run -p am-app --release"
