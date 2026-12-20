#!/usr/bin/env bash
# Builds, into dist/:
#   phosphor-react-<v>-x86_64.tar.gz        binary + data + install.sh
#   phosphor-react-<v>-src-vendored.tar.gz  source with every crate vendored (offline build)
#   SHA256SUMS
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Dennis Walter Godowsky
set -euo pipefail
cd "$(dirname "$0")/.."
ROOT="$PWD"
V="$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)"
ARCH="$(uname -m)"
ID="io.github.the_cate_tech.PhosphorReact"
mkdir -p dist

cargo build --release --locked
B="dist/phosphor-react-$V"
rm -rf "$B"
install -Dm755 target/release/phosphor-react "$B/bin/phosphor-react"
mkdir -p "$B/share/applications" "$B/share/metainfo" "$B/share/icons" "$B/share/licenses/phosphor-react"
cp "data/$ID.desktop" "$B/share/applications/"
cp "data/$ID.metainfo.xml" "$B/share/metainfo/"
cp -r data/icons/hicolor "$B/share/icons/"
cp LICENSE LICENSING.md TRADEMARKS.md README.md "$B/share/licenses/phosphor-react/"
cp build-aux/install.sh "$B/install.sh"
chmod +x "$B/install.sh"
tar -C dist -czf "dist/phosphor-react-$V-$ARCH.tar.gz" "phosphor-react-$V"
rm -rf "$B"

S="dist/phosphor-react-$V-src"
rm -rf "$S"
git archive --format=tar --prefix="phosphor-react-$V-src/" HEAD | tar -x -C dist
( cd "$S" && mkdir -p .cargo && cargo vendor --locked vendor > .cargo/config.toml )
tar -C dist -czf "dist/phosphor-react-$V-src-vendored.tar.gz" "phosphor-react-$V-src"
rm -rf "$S"

( cd dist && sha256sum phosphor-react-"$V"-*.tar.gz Phosphor-React-"$V"-*.AppImage 2>/dev/null > SHA256SUMS || true )
echo "Tarballs in dist/"
