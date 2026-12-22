# Changelog

## 0.1.0 (unreleased)

First version.

- Four fixed 1080p layouts (React, Demo, Cam, Split), switchable mid-recording
- V4L2 cameras and capture cards with hot-plug; mirror
- Anamorphic lens profiles: 1.00–2.00× squeeze with snap points, S35-on-full-frame crop, "already desqueezed"
- Screen or window capture through xdg-desktop-portal (GNOME and KDE), restore token
- Phosphor Mic picked automatically; desktop audio; mixed or separate tracks; meters
- Test take with instant playback and clap sync; says so when this PC has no decoder to show it
- Ready light (camera signal, mic, clipping, encoder, disk space)
- H.264 and AV1 with system encoders only; encoder, fps, drops, CPU and GPU in the status bar
- Crash-safe MKV + PCM master; optional MOV master and MP4 copy (lossless remux)
- Diagnostics, `--selftest`, `--engine-test`, `--layout-shots`
- Packages: RPM for Rocky/RHEL 10 (recommended), AppImage, tarball
- Phosphor Modern look; camcorder "React" icon
