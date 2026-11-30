#!/usr/bin/env bash
# Build the release desktop app and lay it out for the Linux packages, in dist/stage:
#   portable/fedcash  the portable folder: bin/fedcash
#   root              what the .deb and .rpm install: that folder as /opt/fedcash, fedcash in /usr/bin, the menu
#                     entry, icons and AppStream metadata in /usr/share
# Usage: packaging/linux/stage.sh
set -euo pipefail
cd "$(dirname "$0")/../.."
version=$(bash packaging/version.sh)
cargo build --release --locked --bin fedcash
target=$(cargo metadata --format-version 1 --no-deps | python3 -c 'import sys,json; print(json.load(sys.stdin)["target_directory"])')

stage=dist/stage
rm -rf "$stage"
portable=$stage/portable/fedcash
install -Dm755 "$target/release/fedcash" "$portable/bin/fedcash"

root=$stage/root
mkdir -p "$root/opt" "$root/usr/bin"
cp -a "$portable" "$root/opt/fedcash"
ln -s /opt/fedcash/bin/fedcash "$root/usr/bin/fedcash"
install -d "$root/usr/share/applications"
sed 's|^Exec=fedcash |Exec=/opt/fedcash/bin/fedcash |' packaging/linux/fedcash.desktop \
    > "$root/usr/share/applications/dev.fedcash.wallet.desktop"
sed "s|@VERSION@|$version|" packaging/linux/fedcash.metainfo.xml.in \
    > "$root/usr/share/metainfo/dev.fedcash.wallet.metainfo.xml"
for s in 16 24 32 48 64 128 256 512 1024; do
    install -Dm644 "packaging/icons/$s.png" "$root/usr/share/icons/hicolor/${s}x${s}/apps/dev.fedcash.wallet.png"
done
