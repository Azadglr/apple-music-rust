#!/usr/bin/env bash
# Moves the PKGBUILD and .SRCINFO to a version already released on GitHub.
# Usage: bash packaging/aur/update.sh 0.2.4
set -euo pipefail

VERSION="${1:?the version, such as 0.2.4}"
cd "$(dirname "$0")"
SUMS="$(curl -fsSL "https://github.com/cheditx/apple-music-rust/releases/download/v$VERSION/SHA256SUMS.txt")"
sum() {
  awk -v name="apple-music-rust-linux-$1.deb" '$2 == name { print $1; found = 1 } END { exit !found }' <<<"$SUMS"
}
X64="$(sum x64)"
ARM64="$(sum arm64)"
OLD="$(sed -n 's/^pkgver=//p' PKGBUILD)"

sed -i -e "s/^pkgver=.*/pkgver=$VERSION/" -e "s/^pkgrel=.*/pkgrel=1/" \
  -e "s/^sha256sums_x86_64=.*/sha256sums_x86_64=('$X64')/" \
  -e "s/^sha256sums_aarch64=.*/sha256sums_aarch64=('$ARM64')/" PKGBUILD
sed -i -e "s/${OLD//./\\.}/$VERSION/g" -e "s/^\(\tpkgrel = \).*/\11/" \
  -e "s/^\(\tsha256sums_x86_64 = \).*/\1$X64/" \
  -e "s/^\(\tsha256sums_aarch64 = \).*/\1$ARM64/" .SRCINFO
echo "PKGBUILD and .SRCINFO are at $VERSION."
