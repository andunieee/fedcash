#!/usr/bin/env bash
# Build dist/fedcash-<version>-1.x86_64.rpm from dist/stage/root (run packaging/linux/stage.sh first).
# Needs rpmbuild. Usage: packaging/linux/rpm.sh
set -euo pipefail
cd "$(dirname "$0")/../.."
version=$(bash packaging/version.sh)
top=$(mktemp -d)
root=$(realpath dist/stage/root)
cat > "$top/fedcash.spec" <<SPEC
Name: fedcash
Version: $version
Release: 1
Summary: A Fedimint wallet for desktop and Android
License: MIT OR Apache-2.0
URL: https://github.com/andunieee/fedcash
Requires: libxkbcommon
%define _build_id_links none
%define __strip /bin/true
%description
Fedcash is a Fedimint wallet drawn with Freya. It joins federations, holds their ecash, deposits and
withdraws bitcoin, and pays Cassis orders through the Cassis Order Protocol.
%install
cp -a $root/. %{buildroot}/
%files
/opt/fedcash
/usr/bin/fedcash
/usr/share/applications/dev.fedcash.wallet.desktop
/usr/share/metainfo/dev.fedcash.wallet.metainfo.xml
/usr/share/icons/hicolor/*/apps/dev.fedcash.wallet.png
SPEC
rpmbuild --define "_topdir $top" -bb "$top/fedcash.spec"
mkdir -p dist
cp "$top"/RPMS/x86_64/*.rpm dist/
