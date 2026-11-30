#!/usr/bin/env bash
# Build the release app as dist/Fedcash.app, and dist/fedcash-<version>.dmg with it (and a link to /Applications to
# drag it to). On macOS, with the Xcode command line tools. Usage: packaging/macos/dmg.sh
set -euo pipefail
cd "$(dirname "$0")/../.."
version=$(bash packaging/version.sh)
# macOS versions need a major of at least 1
IFS=. read -r major minor patch <<<"$version"
bundle_version="$(( major < 1 ? 1 : major )).$minor.$patch"
cargo build --release --locked --bin fedcash
target=$(cargo metadata --format-version 1 --no-deps | python3 -c 'import sys,json; print(json.load(sys.stdin)["target_directory"])')

app=dist/Fedcash.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$target/release/fedcash" "$app/Contents/MacOS/fedcash"
cp packaging/macos/fedcash.icns "$app/Contents/Resources/"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>Fedcash</string>
    <key>CFBundleDisplayName</key><string>Fedcash</string>
    <key>CFBundleIdentifier</key><string>dev.fedcash.wallet</string>
    <key>CFBundleExecutable</key><string>fedcash</string>
    <key>CFBundleIconFile</key><string>fedcash.icns</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleVersion</key><string>$bundle_version</string>
    <key>CFBundleShortVersionString</key><string>$bundle_version</string>
    <key>LSApplicationCategoryType</key><string>public.app-category.finance</string>
    <key>LSMinimumSystemVersion</key><string>11.0</string>
    <key>NSHighResolutionCapable</key><true/>
    <key>NSLocalNetworkUsageDescription</key><string>To reach federations, Cassis servers and peers on this network.</string>
</dict>
</plist>
PLIST

# hdiutil's -srcfolder auto-sizing intermittently under-sizes the temporary image on CI and fails
# with "No space left on device", so make an explicitly sized read-write image, fill it, and
# compress that.
staging=$(mktemp -d)
mkdir -p "$staging/mnt"
cleanup() {
    hdiutil detach "$staging/mnt" -quiet 2>/dev/null || true
    rm -rf "$staging"
}
trap cleanup EXIT
hdiutil create -quiet -size 512m -fs HFS+ -volname Fedcash "$staging/fedcash.dmg"
hdiutil attach -quiet -nobrowse -readwrite -mountpoint "$staging/mnt" "$staging/fedcash.dmg"
cp -a "$app" "$staging/mnt/"
ln -s /Applications "$staging/mnt/Applications"
hdiutil detach -quiet "$staging/mnt"
mkdir -p dist
rm -f "dist/fedcash-$version.dmg"
hdiutil convert -quiet "$staging/fedcash.dmg" -format UDZO -o "dist/fedcash-$version.dmg"
