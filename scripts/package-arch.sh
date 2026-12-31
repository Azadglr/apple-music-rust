#!/usr/bin/env bash
# Makes the package for Arch Linux from the .deb already in dist/, with the
# PKGBUILD kept for AUR. Needs makepkg, so it runs on Arch, not as root.
# Usage: bash scripts/package-arch.sh
set -euo pipefail

cd "$(dirname "$0")/.."
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
DEB="$PWD/dist/apple-music-rust-linux-x64.deb"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

# The .deb is there under the name the PKGBUILD downloads it as: nothing is fetched.
cp "$DEB" "$WORK/apple-music-rust-$VERSION-x86_64.deb"
SUM="$(sha256sum "$DEB" | cut -d' ' -f1)"
sed -e "s/^pkgver=.*/pkgver=$VERSION/" -e "s/^pkgrel=.*/pkgrel=1/" \
  -e "s/^sha256sums_x86_64=.*/sha256sums_x86_64=('$SUM')/" \
  packaging/aur/PKGBUILD > "$WORK/PKGBUILD"

# The libraries it needs are for the computer that installs it, not for this one.
(cd "$WORK" && PKGDEST="$WORK/out" makepkg --nodeps)
cp "$WORK"/out/*.pkg.tar.zst dist/apple-music-rust-linux-x64.pkg.tar.zst
ls -l dist
