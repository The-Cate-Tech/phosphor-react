#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Dennis Walter Godowsky
#
# Installs what you need to BUILD Phosphor React from source.
# Users of the RPM, Flatpak or AppImage need none of this.
#
#   bash build-aux/setup-build-deps.sh            ask before each change
#   bash build-aux/setup-build-deps.sh --dry-run  only print what it would run
#   bash build-aux/setup-build-deps.sh --yes      don't ask (for CI)
#
# What it may change, and only after asking:
#   * Rocky/RHEL/Alma 10: enables the CRB repository, because
#     libadwaita-devel and parts of GStreamer live there, not in AppStream.
#   * Installs the distro's own -devel packages with the distro's
#     package manager. Nothing is downloaded from anywhere else.
#   * Rust is NOT installed for you. If yours is too old it prints the
#     official rustup command for you to run yourself.
#
# See docs/BUILDING.md for the same steps done by hand, and
# docs/DECISIONS.md for why it works this way.
set -euo pipefail

RUST_MIN="1.92"
DRY=0
YES=0
for a in "$@"; do
    case "$a" in
        --dry-run) DRY=1 ;;
        --yes|-y) YES=1 ;;
        -h|--help) sed -n '2,23p' "$0"; exit 0 ;;
        *) echo "Unknown option: $a" >&2; exit 2 ;;
    esac
done

say()  { printf '\033[1m==>\033[0m %s\n' "$*"; }
warn() { printf '\033[33m!!\033[0m %s\n' "$*" >&2; }

run() {
    printf '    $ %s\n' "$*"
    if (( DRY )); then return 0; fi
    "$@"
}

ask() {
    (( DRY )) && return 0
    (( YES )) && return 0
    local reply
    read -r -p "$1 [y/N] " reply
    [[ "$reply" =~ ^[Yy]([Ee][Ss])?$ ]]
}

SUDO=""
if (( EUID != 0 )); then
    if command -v sudo >/dev/null; then SUDO="sudo"; else
        warn "Not root and sudo isn't installed; can't install packages."; exit 1
    fi
fi

if [[ ! -r /etc/os-release ]]; then
    warn "No /etc/os-release; can't tell which distro this is. See docs/BUILDING.md."
    exit 1
fi
# shellcheck disable=SC1091
. /etc/os-release
FAMILY=""
for id in ${ID:-} ${ID_LIKE:-}; do
    case "$id" in
        rhel|rocky|almalinux|centos) FAMILY="el"; break ;;
        fedora) FAMILY="fedora"; break ;;
        debian|ubuntu) FAMILY="debian"; break ;;
        arch) FAMILY="arch"; break ;;
    esac
done
say "Detected: ${PRETTY_NAME:-unknown} (family: ${FAMILY:-unsupported})"

# ---------------------------------------------------------------- packages --
case "$FAMILY" in
    el|fedora)
        PKGS=(gtk4-devel libadwaita-devel gstreamer1-devel gstreamer1-plugins-base-devel pkgconf-pkg-config gcc make wget file)
        installed() { rpm -q "$1" >/dev/null 2>&1; }
        ;;
    debian)
        PKGS=(libgtk-4-dev libadwaita-1-dev libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev pkg-config build-essential wget file)
        installed() { dpkg-query -W -f='${Status}' "$1" 2>/dev/null | grep -q "install ok installed"; }
        ;;
    arch)
        PKGS=(gtk4 libadwaita gstreamer gst-plugins-base pkgconf base-devel wget file)
        installed() { pacman -Q "$1" >/dev/null 2>&1 || pacman -Qg "$1" >/dev/null 2>&1; }
        ;;
    *)
        warn "This distro isn't supported by the script. Install the equivalents of"
        warn "GTK 4.14+ dev files, libadwaita 1.5+ dev files, GStreamer 1.24+ dev files,"
        warn "then see docs/BUILDING.md."
        exit 1
        ;;
esac

MISSING=()
for p in "${PKGS[@]}"; do installed "$p" || MISSING+=("$p"); done

if (( ${#MISSING[@]} == 0 )); then
    say "All system packages are already installed."
else
    say "Missing: ${MISSING[*]}"

    # CRB: only on EL, only if a missing package needs it, only with consent.
    if [[ "$FAMILY" == "el" ]]; then
        if [[ "${ID:-}" == "rhel" ]]; then
            # Real RHEL names the repo differently and manages it through
            # subscription-manager, not dnf config-manager.
            CRB_ON="subscription-manager repos --enable codeready-builder-for-rhel-${VERSION_ID%%.*}-$(uname -m)-rpms"
            if ! dnf -q repolist --enabled 2>/dev/null | grep -qi codeready; then
                say "CodeReady Builder is off. On RHEL, enable it with:"
                echo "      sudo $CRB_ON"
                if ask "Run that now?"; then
                    run $SUDO bash -c "$CRB_ON"
                fi
            fi
        elif ! dnf -q repolist --enabled 2>/dev/null | awk '{print tolower($1)}' | grep -qx "crb"; then
            say "The CRB (CodeReady Builder) repository is off."
            echo "    libadwaita-devel and parts of GStreamer are in CRB on Rocky/RHEL 10."
            echo "    CRB is an official Rocky/RHEL repo of build-time packages; enabling it"
            echo "    adds no third-party source. You can turn it off again with:"
            echo "      sudo dnf config-manager --set-disabled crb"
            if ask "Enable CRB now?"; then
                installed dnf-plugins-core || run $SUDO dnf install -y dnf-plugins-core
                run $SUDO dnf config-manager --set-enabled crb
            else
                warn "Skipped CRB. libadwaita-devel and parts of GStreamer will likely fail to install."
            fi
        else
            say "CRB is already enabled."
        fi
    fi

    if ask "Install ${MISSING[*]} with your package manager?"; then
        case "$FAMILY" in
            el|fedora) run $SUDO dnf install -y "${MISSING[@]}" ;;
            debian)    run $SUDO apt-get update
                       run $SUDO apt-get install -y "${MISSING[@]}" ;;
            arch)      run $SUDO pacman -S --needed "${MISSING[@]}" ;;
        esac
    else
        warn "Skipped package install."
    fi
fi

# -------------------------------------------------------------------- rust --
ver_ge() { [[ "$(printf '%s\n%s\n' "$2" "$1" | sort -V | head -1)" == "$2" ]]; }
if command -v rustc >/dev/null; then
    RV="$(rustc --version | awk '{print $2}')"
    if ver_ge "$RV" "$RUST_MIN"; then
        say "Rust $RV is new enough (needs $RUST_MIN+)."
    else
        warn "Rust $RV is too old (needs $RUST_MIN+)."
        if command -v rustup >/dev/null; then
            echo "    Update it with:  rustup update stable"
        else
            echo "    Distro Rust lags behind. Install the official toolchain for your user:"
            echo "      curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh"
            echo "    (That's rustup.rs's own command. Read it first if you like:"
            echo "     https://rustup.rs). Then open a new terminal."
        fi
    fi
else
    warn "Rust isn't installed (needs $RUST_MIN+). Install it for your user with:"
    echo "      curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh"
    echo "    Then open a new terminal."
fi

say "Done. Next:  make  &&  ./target/release/phosphor-react"
