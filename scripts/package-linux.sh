#!/usr/bin/env bash
# Costruisce un pacchetto Linux (tar.gz con binario, desktop file e documentazione).
# Uso: ./scripts/package-linux.sh [versione]
set -euo pipefail

VERSION="${1:-0.1.0}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="$ROOT/dist/apple-music-rust-$VERSION-linux"
BIN="$ROOT/target/release/apple-music-rust"

cd "$ROOT"
cargo build --release -p am-app

if [[ ! -x "$BIN" ]]; then
  echo "binario mancante: $BIN" >&2
  exit 1
fi

rm -rf "$OUT"
mkdir -p "$OUT/usr/bin" "$OUT/usr/share/applications" "$OUT/usr/share/doc/apple-music-rust"

install -m755 "$BIN" "$OUT/usr/bin/apple-music-rust"
cp README.md docs/DEVELOPMENT.md LICENSE-MIT LICENSE-THIRD-PARTY.md "$OUT/usr/share/doc/apple-music-rust/"
cp docs/config.example.toml "$OUT/usr/share/doc/apple-music-rust/"

cat > "$OUT/usr/share/applications/apple-music-rust.desktop" <<'DESKTOP'
[Desktop Entry]
Type=Application
Name=Apple Music Rust
Comment=Client Apple Music lossless per Linux
Exec=apple-music-rust
Terminal=false
Categories=AudioVideo;Audio;Player;
DESKTOP

tar -C "$ROOT/dist" -czf "$ROOT/dist/apple-music-rust-$VERSION-linux.tar.gz" "apple-music-rust-$VERSION-linux"
echo "pacchetto: $ROOT/dist/apple-music-rust-$VERSION-linux.tar.gz"
