<p align="center">
  <img src="data/icons/hicolor/256x256/apps/io.github.the_cate_tech.PhosphorReact.png" width="128" alt="Phosphor React icon">
</p>

# Phosphor React

**Hop on and record.** You on camera next to what you're showing: slides,
documents, websites, a demo, or a video you're reacting to. Four fixed 1080p
layouts, anamorphic desqueeze, audio cleaned by Phosphor Mic, and a test take
that plays straight back so you know it sounds right before you hit Record.

Part of the [Phosphor suite](https://github.com/The-Cate-Tech). 100% local,
zero telemetry, no accounts, no network code.

![Phosphor React: the camera beside a slide, with the layouts and the Record button below](docs/screenshots/main.png)

**Target:** Rocky Linux / RHEL 10 and newer, GNOME or KDE on Wayland.

## What it does

- **Four layouts, one click** (Alt+1…4), switchable mid-recording:
  **React** (camera ¼ left, screen ¾ right), **Demo** (screen full, camera in a
  corner), **Cam** (camera only), **Split** (50/50). No sliders, no dragging.
- **Camera or capture card:** any V4L2 device (USB webcams, UVC HDMI dongles,
  PCIe capture cards with a V4L2 driver; not Blackmagic DeckLink). Hot-plug
  aware, and a camera switched on later is picked up by itself. Mirror switch.
- **Anamorphic lenses:** a 1.00–2.00× squeeze slider with snap points (1.25,
  1.33, 1.5, 1.6, 1.8, 2.0) that still takes odd factors, saved as named lens
  profiles. Handles S35 lenses on a full-frame body (crops the vignette) and
  cameras that already desqueeze their HDMI output.
- **Screen:** the desktop's own picker (whole monitor or one window). Pick a
  window and you can keep working on one monitor without the hall-of-mirrors.
- **Audio baked in:** Phosphor Mic's cleaned mic is picked automatically when
  it's running, plus desktop audio. One mixed track, or separate tracks for
  editing.
- **Test button:** 10-second take, instant playback, and clap sync: clap once
  and React measures the camera's lag and offers to fix the A/V offset.
- **Ready light:** camera signal, mic, clipping, encoder and disk space checked
  before you record, in plain words.
- **Records on any PC.** Where there is no H.264 or AV1 encoder, as on a fresh
  Rocky Linux without a graphics driver, the take is VP8. **Recording hardware**
  in the menu shows your graphics cards and what would make it better, with a
  button to Phosphor Drivers for an NVIDIA card.
- **H.264 or AV1** using the encoders already on your system (NVENC, VA-API,
  x264, OpenH264, SVT-AV1…). The status bar shows the real encoder, encode
  fps, dropped frames, CPU and GPU load, so you can compare them.
- **Crash-safe recording** to MKV with PCM audio. Optional lossless MOV master
  (for editors that won't take MKV) and MP4 copy (for phones and browsers).
  Nothing is ever re-encoded.

Recordings go to `~/Videos/PhosphorReact/`, named like
`React_2026-12-20_16-05-10_AV1-SVT_Balanced.mkv`.

## Install

### RPM (Rocky / RHEL 10, recommended)

Download `phosphor-react-<version>-1.el10.x86_64.rpm` from Releases, then:

```bash
sudo dnf install ./phosphor-react-*.el10.x86_64.rpm
```

This brings in everything it needs except codecs, which stay your choice
(below).

### Flatpak

```bash
flatpak install --user ./phosphor-react-*.flatpak
flatpak run io.github.the_cate_tech.PhosphorReact
```

The Flatpak uses the GNOME runtime's GStreamer and codecs instead of the ones
installed on your PC, and needs access to all devices to open cameras and
capture cards (Flatpak has no narrower permission). It has no network access.
If you can use the RPM, use the RPM.

### AppImage

Download `Phosphor-React-<version>-x86_64.AppImage` from Releases, then:

```bash
chmod +x Phosphor-React-*-x86_64.AppImage
./Phosphor-React-*-x86_64.AppImage
```

It uses Rocky 10's own GTK 4, libadwaita and GStreamer (nothing heavy is
bundled), so install the runtime pieces first:

```bash
sudo dnf install gtk4 libadwaita gstreamer1 gstreamer1-plugins-base \
    gstreamer1-plugins-good gstreamer1-plugins-bad-free pipewire-gstreamer
```

### Tarball

```bash
tar xf phosphor-react-<version>-x86_64.tar.gz
cd phosphor-react-<version>
./install.sh            # installs to ~/.local; ./install.sh --prefix /usr/local as root for everyone
```

### Encoders and decoders (your choice, never bundled)

Open **Recording hardware** (menu) for what this PC can use and what would help.
Run **Diagnostics** (menu) or `phosphor-react --diagnostics` to see what you
have. Phosphor React doesn't ship or download codecs (see
[LICENSING.md](LICENSING.md)). Common choices on EL10:

| You want | Install |
|---|---|
| H.264 or AV1 on the GPU: NVIDIA (NVENC) or AMD/Intel (VA-API) | `gstreamer1-plugins-bad-free` (Rocky's own), plus the graphics driver |
| H.264 on the CPU | RPM Fusion: `gstreamer1-plugins-ugly` (x264) |
| AV1 on the CPU | EPEL: `gstreamer1-svt-av1` |
| VP8 on the CPU, when there is nothing else | `gstreamer1-plugins-good`, which React already needs |
| To see test takes played back without a GPU decoder | EPEL and RPM Fusion: `gstreamer1-plugin-libav ffmpeg-libs` (add `--allowerasing`) |

Recording needs an *encoder*; watching the test take needs a *decoder*. Without
a decoder, recordings are still fine: the test plays sound only and says so.

## Using it

1. Pick your **camera** and **lens** (add a profile once per anamorphic lens).
2. **Choose…** a screen or window.
3. Check the **mic** is Phosphor Mic and watch the meters.
4. Press **Test**, talk, clap once. Listen to the playback; accept the sync fix.
5. Press **Record** (Ctrl+R). Switch layouts as you go. **Stop** saves.

Mini mode (header button or Ctrl+M) shrinks React to its controls while you work.
Wayland doesn't let apps keep themselves on top; use your window menu's
"Always on Top" if you want that.

## Command line

```text
phosphor-react                 open the app
phosphor-react --diagnostics   list GStreamer elements and encoders found
phosphor-react --selftest      offline check: encoders, a synthetic recording, remux
phosphor-react --engine-test   offline check of the real pipeline with test sources
phosphor-react --layout-shots DIR   write preview snapshots of the four layouts
```

## Build from source

```bash
sudo dnf install cargo rust gtk4-devel libadwaita-devel gstreamer1-devel \
    gstreamer1-plugins-base-devel
cargo build --release
./target/release/phosphor-react
```

Rust 1.92+. See [docs/BUILDING.md](docs/BUILDING.md) for packaging.

## Roadmap

Streaming (AV1), pause/resume, global hotkeys (when EL10's GNOME has the
portal), Phosphor bus hooks, a GPU compositor for lighter CPU use. Details:
[docs/ROADMAP.md](docs/ROADMAP.md).

## Docs

- [docs/DECISIONS.md](docs/DECISIONS.md): every choice, with the reason
- [LICENSING.md](LICENSING.md): every dependency, its licence and how it's used
- [docs/TESTING.md](docs/TESTING.md): manual checklist
- [docs/ROADMAP.md](docs/ROADMAP.md): what's next, and what's not planned
- [CHANGELOG.md](CHANGELOG.md)
- [TRADEMARKS.md](TRADEMARKS.md)

## AI assistance

Written with AI assistance (Claude, by Anthropic). Dennis Godowsky decides what it does and answers for it. Details: [AI-POLICY.md](AI-POLICY.md).

## Licence

GPL-3.0-or-later. Copyright © 2026 Dennis Walter Godowsky. The name and icon
are covered by [TRADEMARKS.md](TRADEMARKS.md): forks rename.
