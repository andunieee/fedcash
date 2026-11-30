#!/usr/bin/env bash
# Build fedcash-<version>-x86_64.AppImage from the portable folder (dist/stage, see stage.sh, which this runs).
# Needs cargo, and appimagetool in PATH (or it is downloaded). Usage: packaging/linux/appimage.sh   -> dist/
set -euo pipefail
cd "$(dirname "$0")/../.."
version=$(bash packaging/version.sh)
[ -x dist/stage/portable/fedcash/bin/fedcash ] || packaging/linux/stage.sh

app=dist/stage/portable/fedcash
dir=$(mktemp -d)/fedcash.AppDir
mkdir -p "$dir/usr/lib" "$dir/usr/share/applications" "$dir/usr/share/metainfo"
cp -r "$app" "$dir/usr/lib/fedcash"
cp packaging/linux/fedcash.desktop "$dir/usr/share/applications/dev.fedcash.wallet.desktop"
cp packaging/linux/fedcash.desktop "$dir/dev.fedcash.wallet.desktop"
sed "s|@VERSION@|$version|" packaging/linux/fedcash.metainfo.xml.in \
    > "$dir/usr/share/metainfo/dev.fedcash.wallet.metainfo.xml"
cp packaging/icons/512.png "$dir/dev.fedcash.wallet.png"
for s in 16 24 32 48 64 128 256 512 1024; do
    mkdir -p "$dir/usr/share/icons/hicolor/${s}x${s}/apps"
    cp "packaging/icons/$s.png" "$dir/usr/share/icons/hicolor/${s}x${s}/apps/dev.fedcash.wallet.png"
done
cat > "$dir/AppRun" <<'RUN'
#!/bin/sh
HERE="$(dirname "$(readlink -f "$0")")"
exec "$HERE/usr/lib/fedcash/bin/fedcash" "$@"
RUN
chmod +x "$dir/AppRun"

if ! command -v appimagetool >/dev/null; then
    curl -fsSL -o "${TMPDIR:-/tmp}/appimagetool" https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage
    chmod +x "${TMPDIR:-/tmp}/appimagetool"
    export PATH="${TMPDIR:-/tmp}:$PATH"
fi
mkdir -p dist
ARCH=x86_64 APPIMAGE_EXTRACT_AND_RUN=1 appimagetool "$dir" "dist/fedcash-$version-x86_64.AppImage"
