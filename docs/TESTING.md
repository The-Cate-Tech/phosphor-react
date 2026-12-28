# Testing

## Automatic (no devices, no network)

```bash
cargo test --locked                                    # layout + clap maths
unshare -rn ./target/release/phosphor-react --selftest # encoders, synthetic recording, MP4 remux
unshare -rn ./target/release/phosphor-react --engine-test   # real graph with test sources
./target/release/phosphor-react --layout-shots /tmp/shots   # look at the four layouts
```

`unshare -rn` runs without a network, so passing proves no feature reaches out.

`--engine-test` covers: preview frames, a recording with four live layout
switches, Stop (EOS drain), MP4 and MOV remux, a test take, clap analysis and
playback.

Known in the build container (2 CPU cores): the software compositor runs behind
real time, so recordings come out short and layout changes appear late. That's
the container, not the app; check timing on real hardware (below).

## Tested in containers (2026-12-23)

Rocky 10.3 with a headless GNOME (mutter 49) screen cast and a real PipeWire:
launch, screen pick, re-pick, cancelled pick, record, stop, SIGTERM while
recording, second launch, camera and mic failing mid-take, test take, MOV and
MP4 copies, layout switches from the first instant of a take, a picker that
never answers, memory and open files over repeated takes.

Debian 13 and Arch: built from source, unit tests, selftest, engine test,
window opens (on X11, with test sources).

RHEL 10.3 (Red Hat's UBI image): the RPM installs, selftest and engine test
pass. UBI has no GTK, so GTK, libadwaita and some GStreamer parts came from
Rocky's rebuilds; a subscribed RHEL desktop has not been tried.

The Flatpak: diagnostics, selftest and engine test pass inside the GNOME 50
runtime, and the window opens.

Not possible in containers: real cameras, capture cards, NVENC, the real GNOME
and KDE pickers (a stand-in portal was used), smoothness, Resolve.

## The real window, driven by a script (2026-12-27, 0.1.1)

`tests/desktop/session.sh python3 tests/desktop/scenarios.py ./target/release/phosphor-react`
starts a small desktop with a sound server and presses React's buttons: record,
close mid-recording, kill, second launch, test takes, damaged settings, missing
camera, no sound server, sound server dying mid-take, disk filling up. It mounts
a small disk, so run it as root in a throwaway container, never on a PC in use.
30 of 30 checks pass on Rocky 10.3, Debian 13 and Arch.

## Manual, on Petra (Rocky 10, GNOME and KDE)

### Sources
- [ ] Capture card appears in Camera; unplug → disappears, replug → returns
- [ ] USB webcam appears and shows; mirror switch flips it live
- [ ] Screen picker opens (GNOME and KDE); pick a monitor; pick a window
- [ ] Show mouse pointer on/off works after re-picking

### Lenses (S5II over HDMI)
- [ ] Spherical lens: face framed and not stretched in all four layouts
- [ ] Each Sirui profile: round objects look round in Cam layout
- [ ] S35 lens on full frame, camera NOT in APS-C mode: "S35 on full frame" removes the vignette
- [ ] Camera in APS-C crop mode: "Full-frame lens" setting looks right (no double crop)
- [ ] Find out whether the S5II sends a squeezed or desqueezed picture over HDMI; note it here: ______
- [ ] Odd factor (e.g. 1.55) can be set; snap points snap

### Audio
- [ ] Phosphor Mic running → picked automatically and labelled "(cleaned)"
- [ ] Phosphor Mic not running → raw mic picked, ready light says so
- [ ] Desktop audio meter moves with a YouTube video
- [ ] Loud clap → ready light shows clipping for 3 s
- [ ] Separate tracks → two audio tracks in the file (check in Resolve)

### Test take
- [ ] Test records 10 s, plays back with sound, deletes the file
- [ ] Clap → sync dialog with a plausible number (expect 30–120 ms camera lag)
- [ ] Apply → offset saved; next test take lips match

- [ ] Diagnostics lists a decoder for H.264 (NVIDIA: `nvh264dec`)

### Recording
- [ ] Each codec/encoder: H.264 NVENC, H.264 x264, AV1 NVENC, AV1 SVT
- [ ] Status bar shows the right encoder, encode fps ≈ frame rate, 0 dropped
- [ ] 30 and 60 fps
- [ ] Layout switches mid-recording are clean (no stretched frames)
- [ ] Stop → file saves within a second or two; toast "Saved …" with Play
- [ ] Kill the app mid-recording → the MKV still plays up to the kill
- [ ] MOV master on → .mov appears, .mkv removed
- [ ] Also make MP4 on → .mp4 plays on the phone (GrapheneOS) and in Firefox
- [ ] **Resolve Studio imports the MKV (H.264 and AV1) with audio.** If not, MOV master becomes the default (DECISIONS #10).
- [ ] 30-minute recording: no drift between voice and lips at the end

### Window
- [ ] Mini mode hides preview and sidebar; Stop still works
- [ ] Ctrl+R, Ctrl+T, Alt+1…4
- [ ] Diagnostics lists encoders correctly; Copy works
- [ ] Icon shows in the app grid, the dock and for the AppImage file itself

### Things that go wrong (new in the 2026-12-23 pass)
- [ ] Pull the capture card's HDMI cable mid-recording: recording continues, light says "Camera lost", file plays to the end
- [ ] Close the shared window mid-recording: same, "Screen lost"
- [ ] Press the desktop's own "Stop sharing" while idle: React says so
- [ ] Close React's window while recording: it saves, then closes; file plays
- [ ] Start React a second time: the first window comes forward
- [ ] Unplug and replug the camera in a different USB port: it comes back selected
- [ ] "Choose…" twice in a row: the picker opens both times; only one sharing indicator
- [ ] "Last one" after a restart: same screen, no picker (GNOME and KDE)
- [ ] Switch layouts quickly right after pressing Record: picture keeps moving, file plays to the end
- [ ] Turn the USB mic off or unplug it mid-recording: the picture carries on to the end of the file
- [ ] Loud music on the desktop: no "turn the mic down" warning
- [ ] The PC does not go to sleep during a long recording
- [ ] Webcam: camera row shows 1080p at 30 fps, not 5
- [ ] PCIe card: start React with the camera OFF, then switch it on: the picture appears within ~10 s by itself
- [ ] PCIe card: appears once in the Camera list (no extra entries), row shows the real signal
- [ ] Break config.toml on purpose: app starts with defaults, config.toml.broken kept
- [ ] Flatpak: camera, screen pick, mic, record; Diagnostics lists its encoders

### Offline proof
- [ ] With the network unplugged, everything above works
