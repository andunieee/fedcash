#!/usr/bin/env bash
# Build dist/fedcash_<version>_amd64.deb from dist/stage/root (run packaging/linux/stage.sh first).
# Needs dpkg-deb. Usage: packaging/linux/deb.sh
set -euo pipefail
cd "$(dirname "$0")/../.."
version=$(bash packaging/version.sh)
dir=$(mktemp -d)/fedcash
cp -a dist/stage/root "$dir"
mkdir -p "$dir/DEBIAN"
cat > "$dir/DEBIAN/control" <<CONTROL
Package: fedcash
Version: $version
Architecture: amd64
Maintainer: andunie <andunie@cassis.cash>
Installed-Size: $(du -sk "$dir" | cut -f1)
Depends: libc6 (>= 2.35), libstdc++6, libgcc-s1, libfontconfig1, libfreetype6, libegl1, libgl1, libxkbcommon0
Recommends: libwayland-client0, libwayland-egl1, libx11-xcb1, libxcursor1, libxi6, libxrandr2
Section: net
Priority: optional
Homepage: https://github.com/andunieee/fedcash
Description: A Fedimint wallet for desktop and Android
 Fedcash joins federations with their invite codes, holds their ecash, deposits and withdraws
 bitcoin, and pays Cassis orders through the Cassis Order Protocol.
CONTROL
cat > "$dir/DEBIAN/postinst" <<'SCRIPT'
#!/bin/sh
set -e
command -v update-desktop-database >/dev/null && update-desktop-database -q /usr/share/applications || true
command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q -t /usr/share/icons/hicolor || true
SCRIPT
chmod 755 "$dir/DEBIAN/postinst"
cp "$dir/DEBIAN/postinst" "$dir/DEBIAN/postrm"
mkdir -p dist
dpkg-deb --root-owner-group --build "$dir" "dist/fedcash_${version}_amd64.deb"
