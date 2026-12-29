#!/usr/bin/env bash
# Builds a Linux package: a tar.gz with the program, its desktop file and the documentation.
# Usage: ./scripts/package-linux.sh [version]
set -euo pipefail

VERSION="${1:-0.1.0}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="$ROOT/dist/apple-music-rust-$VERSION-linux"
BIN="$ROOT/target/release/apple-music-rust"

cd "$ROOT"
cargo build --release -p am-app

if [[ ! -x "$BIN" ]]; then
  echo "missing binary: $BIN" >&2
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
Comment=Lossless Apple Music player for Linux
Exec=apple-music-rust
Terminal=false
Categories=AudioVideo;Audio;Player;
DESKTOP

tar -C "$ROOT/dist" -czf "$ROOT/dist/apple-music-rust-$VERSION-linux.tar.gz" "apple-music-rust-$VERSION-linux"
echo "package: $ROOT/dist/apple-music-rust-$VERSION-linux.tar.gz"
