# Changelog

## Unreleased

- The documents no longer name the computer the hands-on tests are made on
- A test fails if a file ever holds a terminal prompt, a home folder, a tailnet name or a private network address (`tests/no_local_names.rs`)

## 0.1.2 — 2027-01-01

After a report from a laptop with AMD built-in graphics and an NVIDIA RTX 4060: screen recording couldn't be got to work.

- **Record works on a PC that has no H.264 and no AV1 encoder.** A fresh Rocky Linux has neither until a graphics driver or an extra package brings one, and React answered Record with a line of package names that didn't fit in the message. Now the take is recorded as VP8, which every system has, and React says so once
- **Recording hardware** (menu, and a bar at the top when there's something to do): the graphics cards in the PC and their drivers, what a recording made now would use, and what would make it better. For an NVIDIA card without NVIDIA's driver on Rocky 10, a button opens Phosphor Drivers, or shows it in Software or Discover when it isn't installed. For H.264 on the processor, the commands, each with a copy button. "Don't remind me" hides the bar. It only looks: nothing is installed by React and no password is asked for
- **Each encoder is tried once at start.** One that is installed but can't start, such as NVIDIA's with a half-updated driver, is no longer the one Record picks
- **Capturing the screen takes far less of the processor.** The canvas is made in the format the encoder takes, the screen is scaled once in its own thread, and no more pictures are taken from the desktop than the recording has (a 165 Hz laptop panel sends 165 a second). Measured on a two-core test machine sharing a 2560×1600 screen: the preview went from 96 % to 50 % of one core, and a recording that managed 12 pictures a second now has all 30
- **Three faults of PipeWire 1.4 can't stop the screen any more**, found in Phosphor Shot: time stamps that stick, a pixel shape of 0/0, and a stream that never resumes after being asked to agree on a format again, which every layout switch did
- If the desktop agrees to share but no picture arrives within four seconds, the preview starts over once by itself, and then says so
- A desktop with no screen sharing service gets a window saying which package is missing for GNOME or KDE, and that Plasma needs a Wayland session; before, a line of D-Bus error text
- A layout switch could change how colours are written in the middle of a file. The canvas is BT.709 throughout
- Codec has a third choice, VP8. MP4 and MOV can't hold it, so a VP8 take stays an MKV and says why
- Diagnostics lists the graphics cards and marks encoders that don't start
- `tests/desktop`: three more situations (no encoder but VP8, an encoder that won't start, the reported laptop)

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
