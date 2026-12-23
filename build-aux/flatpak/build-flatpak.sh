#!/usr/bin/env bash
# Build dist/Phosphor-React-<version>-x86_64.flatpak (a single-file bundle).
# Needs flatpak-builder and, from Flathub: org.gnome.Sdk//50,
# org.gnome.Platform//50, org.freedesktop.Sdk.Extension.rust-stable//25.08.
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Dennis Walter Godowsky
set -euo pipefail
cd "$(dirname "$0")/../.."
ID=io.github.the_cate_tech.PhosphorReact
V="$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)"
W=build-aux/flatpak/work
mkdir -p dist "$W"
flatpak-builder --force-clean --state-dir="$W/state" --repo="$W/repo" "$W/build" "build-aux/flatpak/$ID.yml"
flatpak build-bundle "$W/repo" "dist/Phosphor-React-$V-x86_64.flatpak" "$ID" \
    --runtime-repo=https://dl.flathub.org/repo/flathub.flatpakrepo
( cd dist && sha256sum "Phosphor-React-$V-x86_64.flatpak" > "Phosphor-React-$V-x86_64.flatpak.sha256" )
echo "Built dist/Phosphor-React-$V-x86_64.flatpak"
