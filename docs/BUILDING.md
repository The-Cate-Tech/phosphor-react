# Building and packaging

Rocky Linux / RHEL 10 is the only target, so build there (a clean Rocky 10
container is fine).

`bash build-aux/setup-build-deps.sh` checks for everything needed and asks
before installing. Or by hand:

```bash
sudo dnf install dnf-plugins-core && sudo dnf config-manager --set-enabled crb
sudo dnf install rust cargo gcc gtk4-devel libadwaita-devel gstreamer1-devel \
    gstreamer1-plugins-base-devel python3-fonttools librsvg2-tools
make check      # build, unit tests, offline selftest + engine test
make appimage   # dist/Phosphor-React-<v>-x86_64.AppImage (+ .sha256)
make flatpak    # dist/phosphor-react-<v>.flatpak (needs flatpak-builder and Flathub)
make tarballs   # dist/ binary tarball, vendored source tarball, SHA256SUMS
```

## Icon

`make icon` redraws `data/icons/` from `scripts/make-icon.py` (needs Inter
Bold, fontTools and rsvg-convert). The generated SVG and PNGs are committed, so
a normal build doesn't need them.

## Licences

After changing dependencies run `make licensing`. It regenerates the crate
tables in LICENSING.md and stops if any crate's licence isn't on the
GPL-3.0-compatible allow-list.

## What the AppImage contains

Only the app: binary, desktop file, metainfo, icons, licence files. GTK 4,
libadwaita and GStreamer come from the system (DECISIONS.md #12). It needs a
glibc at least as new as the build machine's, which is why it's built on EL10.

## Offline proof

`unshare -rn` runs a command with no network at all. CI runs `--selftest` and
`--engine-test` that way on every push.
