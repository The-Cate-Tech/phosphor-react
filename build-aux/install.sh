#!/usr/bin/env bash
# Install Phosphor React from the binary tarball.
#   ./install.sh                 -> ~/.local
#   sudo ./install.sh --prefix /usr/local
#   ./install.sh --uninstall [--prefix P]
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Dennis Walter Godowsky
set -euo pipefail
cd "$(dirname "$0")"
PREFIX="$HOME/.local"
UNINSTALL=0
while [[ $# -gt 0 ]]; do
    case "$1" in
        --prefix) PREFIX="$2"; shift 2 ;;
        --uninstall) UNINSTALL=1; shift ;;
        *) echo "unknown option $1"; exit 1 ;;
    esac
done
ID="io.github.the_cate_tech.PhosphorReact"
files=(bin/phosphor-react "share/applications/$ID.desktop" "share/metainfo/$ID.metainfo.xml")
while IFS= read -r f; do files+=("$f"); done < <(cd share && find icons -type f | sed 's|^|share/|')
if (( UNINSTALL )); then
    for f in "${files[@]}"; do rm -f "$PREFIX/$f"; done
    rm -rf "$PREFIX/share/licenses/phosphor-react"
    echo "Removed Phosphor React from $PREFIX"
    exit 0
fi
for f in "${files[@]}"; do install -Dm644 "$f" "$PREFIX/$f"; done
chmod 755 "$PREFIX/bin/phosphor-react"
mkdir -p "$PREFIX/share/licenses/phosphor-react"
cp share/licenses/phosphor-react/* "$PREFIX/share/licenses/phosphor-react/"
command -v gtk4-update-icon-cache >/dev/null && gtk4-update-icon-cache -q -t -f "$PREFIX/share/icons/hicolor" || true
command -v update-desktop-database >/dev/null && update-desktop-database -q "$PREFIX/share/applications" || true
echo "Installed to $PREFIX. Run: phosphor-react"
if ldd "$PREFIX/bin/phosphor-react" 2>/dev/null | grep -q "not found"; then
    echo
    echo "Some system libraries are missing. On Rocky / RHEL 10 install them with:"
    echo "  sudo dnf install gtk4 libadwaita gstreamer1-plugins-base gstreamer1-plugins-good gstreamer1-plugins-bad-free pipewire-gstreamer"
fi
case ":$PATH:" in *":$PREFIX/bin:"*) ;; *) echo "Note: $PREFIX/bin is not on your PATH." ;; esac
