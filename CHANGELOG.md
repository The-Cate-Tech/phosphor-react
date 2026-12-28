# Changelog

## 0.1.1 — 2026-12-27

- **If the sound server or a mic died during a recording, the picture after that moment was lost.** React said it was still recording, but the file ended there. Now the picture goes on
- "Clipping: turn the mic down" watches the mic only. Loud music on the desktop set it off too
- A new or renamed lens can't silently replace another one with the same name
- A recording stops by itself, with the file closed properly, when the disk is almost full (300 MB left)
- Clap sync stays quiet when there's no mic or camera to compare, and when the two already match
- Messages about files and folders with `&` or `<` in their names no longer come up blank
- What to install for encoders and decoders is given for Debian, Ubuntu and Arch too, not only Rocky
- Icons instead of the ● and ■ characters, which Rocky's own fonts don't have
- The RPM asks for the OpenGL ES library GTK needs to start
- `tests/desktop`: a script that runs the real window through ten situations

## 0.1.0 — 2026-12-23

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
- Packages: RPM for Rocky/RHEL 10 (recommended), AppImage, Flatpak, tarball
- Phosphor Modern look; camcorder "React" icon
- Title bar shows the name, version and "By Dennis Godowsky, a.k.a. Cate-Tech"

Fixed before release (the 2026-12-23 test pass on Rocky 10, RHEL 10, Debian 13 and Arch; what was run where is in docs/TESTING.md):

- A camera, screen or mic that fails no longer stops a recording or blanks the preview; it is named and the rest carries on
- Closing the window, logging out or Ctrl+C while recording now finishes the file first
- The PC is kept awake while recording
- "Choose…" always opens the picker (it used to hand back the same screen); "Last one" reuses the previous screen
- Cancelling the picker keeps the screen you had; old screen shares are closed, so the sharing indicator goes away
- The desktop's own "Stop sharing" is noticed and reported
- Starting React twice shows the window that's open instead of a second one fighting for the camera
- Webcams that offer 1080p only as MJPEG no longer open at 5 fps; the camera row shows the signal it found
- Capture cards' extra device nodes no longer show up as cameras
- A camera that returns as a different /dev/video number is found by name; an unplugged camera or mic stays selected and comes back by itself
- Choosing "None" for the mic stays None; "Automatic" follows Phosphor Mic when it starts
- **Switching layouts in the first second or two of a recording could freeze the recording for good**
- **On a PC that couldn't keep up, the picture fell behind and Stop cut off the end** (a 14-second take could hold 4 seconds of picture). It now skips frames, stays in step with the sound, and counts them as dropped
- A capture card whose camera is switched on later is picked up by itself; messages say what to check in plain words
- Memory no longer grows with every take (it could reach several GB)
- Record and Test work even if the desktop's screen picker is still open or never answers
- More room for sound to wait on slow encoders (a precaution)
- A late camera frame could freeze the camera box; the mixers now wait up to 120 ms
- If an encoder is installed but won't start (e.g. NVENC after a driver update), Auto moves to the next one
- The MOV master is checked before the MKV is deleted; the MP4 copy no longer uses RAM-backed /tmp for scratch space
- Stop no longer gives up after 8 seconds while a slow encoder is still writing
- The ready light says when the PC can't keep up, and shows in mini mode's status line
- A typo in config.toml no longer wipes your settings (the file is kept as config.toml.broken)
- Recordings folder can be changed in the app
- Messages pop up over the preview, never over Record and Stop; mini mode has a shortcut (Ctrl+M) and shows the timer on the Stop button
- The tarball installer and the AppImage say which system packages are missing
