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

## 0.1.2 (2027-01-01)

All of it in containers on a two-core cloud machine. **No real PC, no real
graphics card, no NVIDIA driver, no KDE.** The laptop from the report (Ryzen 7
7000HS, RTX 4060) was imitated, not used.

Ran, on Rocky Linux 10.3 (GStreamer 1.26.7, PipeWire 1.4.11, GNOME 49):

- 25 unit tests, among them the reported laptop on a fresh Rocky (advice: NVIDIA
  driver through Phosphor Drivers, then x264), the same laptop with the driver
  working (no advice), a driver that doesn't answer, other systems, the Flatpak.
- `--selftest` and `--engine-test`, normally and with every encoder but VP8
  hidden (`PHOSPHOR_REACT_HIDE_ENCODERS`). The engine test's screen now sends 60
  pictures a second through the real chain and checks that no more than 30 are used.
- `tests/desktop`: 42 of 42 checks, 12 of them new.
- A headless GNOME compositor with a real PipeWire screen share, 1920×1080 and
  2560×1600 at 165 Hz, picked through a stand-in for the portal: preview, a
  recording through 24 layout switches (VP8: 321 pictures in 10.8 s), ten takes
  in a row, each with screen pictures. With a made-up `/sys` holding the
  laptop's two cards: the bar and the Recording hardware window, looked at in a
  screenshot.
- The three x264 commands on a clean Rocky 10 (through an HTTPS-only proxy,
  which needed RPM Fusion's address changed to https; a PC doesn't).

Measured there, old against new, sharing a busy 2560×1600 screen, x264: preview
96 % → 50 % of one core; recording 114 % → 90 %, with 145 → 362 pictures in 12 s.

Not tested:

- The buttons "Open", "Get it" and the copy buttons were not clicked; GNOME
  Software and Discover were not started from React.
- Phosphor Drivers being opened, and NVENC after it has set up a driver.
- The real GNOME and KDE screen pickers; KDE in any form.
- "No picture from the desktop": the four-second check was not made to fire.
- The missing-portal window, beyond its unit tests.
- Debian, Arch, RHEL, the Flatpak and the AppImage with this version.

Privacy check, 2027-01-01, before and after the push: the text of every change
since 0.1.1, the commit messages and the RPM's build host field, searched for
names of people, home folder paths, private network addresses, personal email
and keys. Nothing found. No picture was added.

After the release, 2027-01-02: 0.1.2 was installed from the live Phosphor
repository on a clean Rocky Linux 10 (a container): signed, build host field
`localhost`, self-test passed. The same day four lines in these documents that
named the test computer were reworded; two of them had gone in with 0.1.2, and
the check above had not looked for them. `tests/no_local_names.rs` now looks at
every file for prompts, home folders and private addresses. It can't know a
computer's name, so that part stays a check by hand.

## Manual, on a real PC (Rocky 10, GNOME and KDE)

### Recording hardware (0.1.2)
- [ ] Menu → Recording hardware names the PC's graphics card and, with a working driver, says what it records
- [ ] No bar at the top on a PC that has an H.264 encoder (nothing to set up)
- [ ] On a laptop with an NVIDIA card and no driver: the bar shows; "Show me" opens the window; "Get it" or "Open" reaches Phosphor Drivers, on GNOME and on KDE
- [ ] On that laptop, before any driver: Record makes a VP8 file that plays
- [ ] After Phosphor Drivers has set up the driver and a restart: the bar is gone and the status bar says NVENC
- [ ] Copy buttons put the command on the clipboard
- [ ] On a 120 Hz or faster screen: preview stays smooth, CPU in the status bar stays low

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
