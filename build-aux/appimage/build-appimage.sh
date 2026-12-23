#!/usr/bin/env bash
# Build Phosphor-React-<version>-x86_64.AppImage.
#
# Build ON ROCKY LINUX 10 (the only target). The AppImage carries the app only:
# binary, icon, desktop file and metainfo. GTK 4, libadwaita and GStreamer come
# from the system on purpose: GStreamer's encoder plugins (NVENC, VA-API, x264)
# live on the host and must match the host's GStreamer (docs/DECISIONS.md #12).
#
# Needs: Rust 1.92+, gtk4-devel, libadwaita-devel, gstreamer1-devel,
# gstreamer1-plugins-base-devel, wget, file.
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Dennis Walter Godowsky
set -euo pipefail

cd "$(dirname "$0")/../.."
ROOT="$PWD"
WORK="$ROOT/build-aux/appimage/work"
APPDIR="$WORK/AppDir"
ID="io.github.the_cate_tech.PhosphorReact"
VERSION="$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)"
ARCH="$(uname -m)"
TOOL="$WORK/appimagetool"

if grep -qs 'PLATFORM_ID="platform:el10"' /etc/os-release; then :; else
    echo "Warning: not building on EL10; the AppImage targets Rocky/RHEL 10." >&2
fi

mkdir -p "$WORK"
if [[ ! -x "$TOOL" ]]; then
    echo "Downloading appimagetool…"
    wget -q --show-progress -O "$TOOL" \
        "https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-${ARCH}.AppImage"
    chmod +x "$TOOL"
fi

echo "Building release binary…"
cargo build --release --locked

rm -rf "$APPDIR"
install -Dm755 target/release/phosphor-react "$APPDIR/usr/bin/phosphor-react"
install -Dm644 "data/$ID.desktop" "$APPDIR/usr/share/applications/$ID.desktop"
install -Dm644 "data/$ID.metainfo.xml" "$APPDIR/usr/share/metainfo/$ID.appdata.xml"
install -Dm644 "data/icons/hicolor/scalable/apps/$ID.svg" "$APPDIR/usr/share/icons/hicolor/scalable/apps/$ID.svg"
for z in 16 24 32 48 64 128 256 512; do
    install -Dm644 "data/icons/hicolor/${z}x${z}/apps/$ID.png" "$APPDIR/usr/share/icons/hicolor/${z}x${z}/apps/$ID.png"
done
install -Dm644 LICENSE "$APPDIR/usr/share/licenses/phosphor-react/LICENSE"
install -Dm644 LICENSING.md "$APPDIR/usr/share/licenses/phosphor-react/LICENSING.md"
install -Dm644 TRADEMARKS.md "$APPDIR/usr/share/licenses/phosphor-react/TRADEMARKS.md"

# Top-level entries AppImage tools read: desktop file, icon, and .DirIcon
# (a 256 px PNG, which more file managers read than SVG) so other people see
# the icon too.
cp "data/$ID.desktop" "$APPDIR/$ID.desktop"
cp "data/icons/hicolor/256x256/apps/$ID.png" "$APPDIR/$ID.png"
cp "data/icons/hicolor/256x256/apps/$ID.png" "$APPDIR/.DirIcon"
cat > "$APPDIR/AppRun" <<'RUN'
#!/bin/sh
HERE="$(dirname "$(readlink -f "$0")")"
export XDG_DATA_DIRS="$HERE/usr/share:${XDG_DATA_DIRS:-/usr/local/share:/usr/share}"
if ldd "$HERE/usr/bin/phosphor-react" 2>/dev/null | grep -q "not found"; then
    echo "Phosphor React needs these from your system (Rocky / RHEL 10):" >&2
    echo "  sudo dnf install gtk4 libadwaita gstreamer1-plugins-base gstreamer1-plugins-good gstreamer1-plugins-bad-free pipewire-gstreamer" >&2
fi
exec "$HERE/usr/bin/phosphor-react" "$@"
RUN
chmod +x "$APPDIR/AppRun"

mkdir -p "$ROOT/dist"
OUT="$ROOT/dist/Phosphor-React-$VERSION-$ARCH.AppImage"
APPIMAGE_EXTRACT_AND_RUN=1 ARCH="$ARCH" "$TOOL" -n "$APPDIR" "$OUT"
( cd "$ROOT/dist" && sha256sum "$(basename "$OUT")" > "$(basename "$OUT").sha256" )
echo "Built $OUT"
