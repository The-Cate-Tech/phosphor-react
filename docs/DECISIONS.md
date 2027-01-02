# Decisions

Numbered, with the reason for each. New decisions go at the end; a reversed
decision is marked, not deleted.

### 1. What this app is (and isn't)

A hop-on recorder for one popular kind of video: a person on camera next to
what they're showing (slides, documents, websites, demos) or reacting to. It is
**not** an OBS replacement: no scenes, no sources tree, no overlays, no
transitions, no plugins. Phosphor Film already records a capture card for
real editing work; React is the quick personal tool.
*Why:* every option you add to a recorder is a place to get stuck before you
hit Record.

### 2. Rocky Linux / RHEL 10+ only

The only target. GNOME and KDE on Wayland both work, because screen capture goes
through xdg-desktop-portal, which both desktops implement.
*Why:* Dennis's call for this app: it's personal-first and niche, so it ships
for the platform it's used on. (This overrides the suite default of six
package formats, see #12.)

### 3. Fixed 1920×1080 canvas, four fixed layouts, no slider

| Layout | Camera | Screen |
|---|---|---|
| React | left 480 px (a quarter) | right 1440 px, letterboxed |
| Demo | 480×270 box, bottom-right corner | full frame, letterboxed |
| Cam | full frame | hidden |
| Split | left 960 px | right 960 px, letterboxed |

One click (or Alt+1…4) switches, including mid-recording.
*Why:* a size slider creates the fiddling the app exists to remove, and every
in-between position needs its own crop maths. Four pixel-exact presets cover
reaction, demo, talking-head and vertical-video-reaction work.
*Rejected:* Gemini's ratio list (50/50, 40/60, 35/65, 30/70), swap button,
vertical stack, per-pane Fill/Fit/Pan.

### 4. The screen is letterboxed, never cropped

In React layout the screen area is 1440×1080 (4:3), so a 16:9 screen shows at
1440×810 with dark bars above and below.
*Why:* Dennis chose letterbox: cropping would cut the edges of slides and
browser UI, which is exactly what you're showing.

### 5. Camera is always cropped to fill its box; desqueeze by cropping

The camera fills its box (centre crop). Anamorphic desqueeze is done without a
separate stretch: React crops the *squeezed* frame to the region that, once
stretched by the squeeze factor, has the box's exact shape, and the compositor
scales that region into the box. The scaling *is* the desqueeze.
*Why:* one scale instead of two (sharper, cheaper), and it works for any
squeeze factor, box shape and sensor crop with the same few lines
(`layout::camera_crop`, unit-tested).

### 6. No codec is bundled or downloaded

H.264 uses whatever encoder the system has, in this order: NVENC → VA-API →
x264 → OpenH264. AV1: NVENC → VA-API → SVT-AV1 → rav1e → aom. If none is
found, Diagnostics shows the exact `dnf` line and why it isn't included.
*Why:* Dennis's rule: no fetching proprietary or patent-encumbered codecs. NVENC
lives in the NVIDIA driver he already runs, so using it fetches nothing. A GPL
AppImage with x264 inside would make this project the distributor of patented
codec code.

### 7. H.264 is the default codec; AV1 ships too

Codec is a two-item dropdown. The status bar names the encoder actually used
("AV1 · SVT (CPU)"), shows encode fps, dropped frames, CPU and GPU load, and
file names carry codec, encoder and quality
(`React_2026-12-20_16-05-10_AV1-SVT_Balanced.mkv`).
*Why:* Dennis wants H.264 for compatibility and AV1 to compare performance; the
readouts make that comparison honest without a separate benchmark mode.

### 8. Quality presets, not bitrates

Compact / Balanced / High = 6 / 10 / 18 Mbit/s for H.264 and 4 / 7 / 12 for
AV1 at 30 fps; 60 fps gets 1.5×. Frame rate is 30 or 60.
*Why:* plain words instead of numbers. 24 fps (from Gemini's notes) was dropped:
screen scrolling judders at 24.

### 9. Record to MKV, rebuild the graph on Record/Stop

While recording, the file is Matroska (crash-safe: readable up to the last
written cluster after a crash or power loss). Starting or stopping a
recording rebuilds the GStreamer graph (a short preview blink). Stop sends EOS
only into the encoder and the audio tracks, so the encoder drains its
look-ahead and every stream stops at the same moment.
*Why:* hot-plugging a muxer branch into a running live graph is the most common
source of corrupted recordings; a rebuild is boring and reliable.
*Rejected:* fragmented MP4 while recording (Gemini): more moving parts for the
same crash safety.

### 10. MKV + PCM is the master; MP4 and MOV are optional lossless remuxes

Audio is PCM (48 kHz, 24-bit) baked into the same file as the video. Options:
"MOV master" (remux to .mov, PCM untouched, MKV removed after success) and
"Also make MP4" (remux the video, Opus audio, faststart) for phones and
browsers. Video is never re-encoded.
*Why:* DaVinci Resolve on Linux can't decode AAC, and AAC encoders also have to
be fetched on EL10. PCM costs about 1 GB an hour, and nothing gets encoded
twice. YouTube takes MKV directly.
*Open:* confirm on a real PC that Resolve Studio imports the MKV (and AV1 in it).
If not, turn on MOV master.

### 11. Audio comes from Phosphor Mic

React does no audio processing. It lists Phosphor Mic's virtual source
(`node.name = phosphor_mic`) first and picks it automatically when it's
running, falling back to the raw mic. Desktop audio is the default sink's
monitor. Default: one mixed track; "Separate audio tracks" keeps voice and
desktop apart for an editor. A "Tune" button opens Phosphor Mic.
*Why:* Phosphor Mic already publishes a cleaned mic that any app can select;
duplicating noise suppression here (Gemini's RNNoise toggle) would fight it.

### 12. Packages: AppImage and tarball only

The AppImage is built **on Rocky 10** and carries only the app (binary, icon,
desktop file, metainfo); GTK 4, libadwaita and GStreamer come from the system.
The tarball installs the same files into `~/.local` (or a prefix).
*Why:* Dennis chose AppImage + tarball for this app. GStreamer must not be
bundled: its codec plugins (NVENC, x264, VA-API) live on the host and must
match the host's GStreamer. Since EL10 is the only target, its stock GTK 4.16 /
libadwaita 1.6 / GStreamer 1.24 are guaranteed.

### 13. Test take with instant playback and clap sync

"Test" records 10 seconds, plays it straight back in the preview (you hear
exactly what will be saved, including Phosphor Mic), then deletes it. If you
clap once on camera, React estimates the camera's lag behind the mic from the
audio spike and the moment your hands stop, and offers to set the A/V offset.
*Why:* capture cards add 50–100 ms of video lag, more than Phosphor Mic's
~40 ms audio delay, so the voice usually lands before the lips. A one-time
calibration is simpler than a slider you have to guess with.

### 14. Ready light

Before Record turns green, React checks: camera has signal, a screen is picked
(unless in Cam layout), the mic is Phosphor Mic, no clipping in the last 3 s,
an encoder exists, and at least 2 GB is free. Problems are shown in plain
words over the preview. Recording isn't blocked except when no encoder exists.

### 15. Things Wayland doesn't allow, so the app doesn't pretend

No "always on top" and no docking to a corner (Wayland apps can't place their
own windows; use the window menu's "Always on Top" on GNOME/KDE). No global
hotkeys in v0.1 (GNOME 47 on EL10 lacks the GlobalShortcuts portal). Mini mode
shrinks the window to the controls instead. Shortcuts work while React has
focus: Ctrl+R record/stop, Ctrl+T test, Alt+1…4 layouts, Ctrl+M mini mode,
Ctrl+Q quit (saves first).

### 16. Layout switches never show a wrongly stretched camera (best effort)

Changing layout can change the camera crop, which changes the frame size. The
camera box moves when frames of the new size reach the compositor, or after
200 ms at most.
*Why:* moving the box first would draw a few old-size frames stretched into
the new box. The 200 ms cap keeps a busy machine from leaving the box behind.

### 17. One canvas background colour

The canvas behind letterboxing is the suite's status-bar black (`#0b0d10`).

### 18. Test sources for CI

`PHOSPHOR_REACT_FAKE_SOURCES=1` swaps the camera, screen and audio for test
patterns. `--selftest` (encoders + remux) and `--engine-test` (the real
graph: preview, recording with live layout switches, test take, playback,
remuxes) run with no devices and no network, so CI can prove both.

### 19. Not in v0.1

Streaming (AV1 streaming was discussed; recording comes first), pause/resume,
global hotkeys, the Phosphor bus / local-model hooks, a GPU (GL) compositor,
look picker. Listed in the README roadmap.

### 20. A missing decoder is reported, not hidden

Recording needs an encoder; playing the test take back needs a decoder, and a
system can have one without the other (Rocky 10 with only x264 installed does).
GStreamer then plays the sound, shows nothing and ends normally, which looked
like a broken app and failed CI's engine test. React now listens for GStreamer's
"missing plugin" message, says the recording is fine and links to Diagnostics,
which lists the decoders it found and what to install. Still nothing bundled (#6).

The package names in these hints were checked against Rocky 10.3, EPEL 10 and
RPM Fusion for EL 10 on 2026-12-22. NVENC, NVDEC and VA-API are in Rocky's own
`gstreamer1-plugins-bad-free`; the earlier advice to get them from RPM Fusion's
`-freeworld` package was wrong for EL10, where it holds only H.265 and RTMP.

### 21. The RPM is the primary package; no Flatpak for now

Dennis, 2026-12-22: target Rocky/RHEL 10+ with the RPM first. This adds to #12:
the AppImage and tarball stay. The RPM requires the system's GTK, libadwaita,
GStreamer and portal, and only *suggests* codec packages, so installing React
never installs a codec (#6). A Flatpak would run on the Flatpak runtime's own
GStreamer instead of Rocky's, so the encoders and decoders installed on the PC
would not be the ones it uses; that is the opposite of how React works, and NVENC
and capture cards inside the sandbox are untested. Revisit if someone needs it.

### 22. A Flatpak after all, with its limits stated

Dennis, 2026-12-22: ship RPM, AppImage, Flatpak and tarball. This reverses the
"no Flatpak" half of #21; the RPM stays the primary package.
What is different in the Flatpak, said plainly in the README:
- It uses the GNOME runtime's GStreamer and codecs, not the ones installed on
  the PC. Diagnostics inside the Flatpak shows what that runtime has.
- Cameras and capture cards are opened directly (V4L2), which needs
  `--device=all`; Flatpak has no narrower permission. So the sandbox does not
  protect devices. No network permission is granted.
- The "Tune" button is hidden (a sandboxed app can't start Phosphor Mic); the
  Phosphor Mic source is still picked automatically.
- The GPU-load readout is blank on NVIDIA (no nvidia-smi in the sandbox).
Still nothing bundled by this project (#6): codecs come from the runtime and
its extensions, which Flatpak downloads from Flathub, not from us.

### 23. Losing a source never stops a recording

Every pipeline error is traced to a part (camera, screen, mic, desktop audio,
encoder, file). A source that fails during a take is blanked and named in the
ready light, and the take goes on. In preview the source is left out and the
rest keeps running; any device change tries it again. Only the encoder or the
file failing stops a recording, and what was written is kept.
*Why:* a pulled HDMI cable or a closed shared window used to end the take.

### 24. Closing means "save, then close"

Closing the window, Ctrl+Q, logout, SIGTERM and Ctrl+C all stop the recording
cleanly, wait for the file (and any MOV/MP4 copy), then exit. The session is
inhibited from idling, suspending or logging out while a take runs.

### 25. Microphone: Automatic, None, or one picked by hand

"Automatic" means Phosphor Mic when it runs, else the first mic, re-evaluated
whenever devices change. A hand-picked or remembered device that is unplugged
stays selected and returns by itself. The same goes for the camera, which is
remembered by name as well as by /dev path.
*Why:* 0.1.0-dev saved whatever mic was present at launch as "the choice", so
Phosphor Mic was never preferred again and "None" didn't stick.

### 26. The camera mode is chosen, not negotiated

React reads the modes the driver lists and opens one exact mode: 23 fps or
more first, then 1080p, then the chosen frame rate, then raw over MJPEG. MJPEG
uses the plain CPU decoder. If that mode fails, it retries once letting
GStreamer negotiate. The camera row shows the mode ("1920×1080 · 60 fps").
*Why:* "prefer raw 1080p" picked 5 fps on common webcams, and auto-plugged
hardware JPEG decoders can hand over GPU memory the compositor can't read.

### 27. Name, version and byline in the title bar

The title bar reads "Phosphor React" with "0.1.0 · By Dennis Godowsky, a.k.a.
Cate-Tech" under it, small, on every window state including mini mode. About
shows the same byline. (Dennis, 2026-12-22.)

### 28. "Choose…" always asks; "Last one" restores

The portal's restore token is sent only by the "Last one" button (shown when a
token exists and nothing is shared). Sending it from "Choose…" made the
desktop return the previous screen without showing its picker.

### 29. In step with the clock, or skip frames

The canvas is watched against the pipeline clock. When a frame is more than
0.4 s late, the compositor is told so (a QoS event, as a video sink would send)
and skips ahead; skipped frames count as dropped in the status bar. The report
stops at the compositor, or the camera's converters would drop frames too.
*Why:* nothing in this graph is synchronised to a display, so on a slow PC the
canvas silently fell behind. The file then held less picture than sound, and
the status bar said "dropped 0". `--engine-test` now fails if the picture
doesn't cover the whole take.

### 30. No sink waits for a first buffer

Every sink runs with `async=false`. With GStreamer's usual start-up handshake
the preview waited for the file, the file for the encoder's first output and
the encoder for the canvas; a layout switch in that window made the canvas wait
for the preview, and the recording froze. A live recorder gains nothing from
the handshake.

### 31. Big blocks of memory go straight back

At start glibc is told to return blocks of 1 MB and up as soon as they're
freed, and what an encoder leaves behind is trimmed after each take
(`src/memory.rs`). Otherwise the allocator kept gigabytes of old video frames.

### 32. A silent camera is checked until it answers

PCIe capture cards are always present, so no hot-plug event says that the
camera on the cable was switched on. While the chosen camera gives no picture
in preview, React opens it on its own every 5 seconds in the background and
brings it back when frames arrive. The rest of the preview isn't disturbed.
Cards must have a V4L2 driver (`/dev/video…`); Blackmagic DeckLink cards use
their own SDK instead and are not supported.

### 33. The store picture shows the real window with drawn content

`docs/screenshots/main.png` is React's own window. The presenter and the slide
are drawings made for it, fed in where the camera and screen would be, so the
picture contains no real person and nobody else's material. App stores load it
from `main`: keep the file name when replacing it.

### 34. Second read of 0.1.0: small things that mislead

A second, independent pass over 0.1.0 (2026-12-27) mostly found what the first
had fixed. What was left misled people rather than broke recordings: a mic
warning set off by music, a lens replaced without a word, "no clap heard" with
no mic connected, `dnf` advice on Debian and Arch. A nearly full disk now ends
the take early: a closed file is worth more than the last few seconds.

One real loss turned up, against #23: GStreamer had made the sound source's
clock the clock of the whole recording. When the sound server died, time stopped:
measured, 0 frames in the 4 seconds after, against 120 on the system clock. The
pipeline now always runs on the system clock (sound cards are kept in step with
it), and a lost sound source also gets its end-of-stream, so the file writer
doesn't wait for it.

### 35. Record always records: VP8 when there is nothing else (2027-01-01)

A fresh Rocky Linux 10 has no H.264 and no AV1 encoder: its Mesa has no video
encoding, NVIDIA cards start on the basic driver, and x264 and SVT-AV1 come from
RPM Fusion and EPEL. On such a PC 0.1.1 answered Record with package names. That
is what "couldn't get screen recording working" turned out to mean.

The codec under Output is now what you would like. When this PC can't record
it, React uses the next one it can: H.264, then AV1, then VP8. VP8 is in
`gstreamer1-plugins-good`, which React needs anyway, so there is always one. It
says so once per run, names the real codec in the status bar and the file name,
and leaves the setting alone, so H.264 comes back by itself once an encoder is
there. MP4 and MOV can't hold VP8; those copies are skipped and the toast says so.

VP8, not VP9: on the two-core test machine VP8 kept 30 pictures a second with
one thread. libvpx's helper threads spin while they wait, which starves a small
processor (two threads: 17 pictures a second), so threads are a quarter of the
cores, at least one. Against it: bigger files, and editors that won't open VP8.
That is why Recording hardware says how to get H.264.

### 36. The screen is scaled once, and no oftener than the recording needs (2027-01-01)

The canvas is made in the encoder's own format (I420 or NV12) and in BT.709, so
no 1080p picture is converted between canvas and encoder. The shared screen is
limited to the recording's frame rate first, then converted and scaled in one
step, in its own thread, to the box the layout gives it. The canvas only places it.

Left open, the canvas picked its format and colours from whatever arrived last:
a layout switch could change the colours mid-file, and a VP8 file ends there.

Asking the desktop itself for fewer pictures (a `max-framerate` in the format)
was tried: GNOME 49 then sent about two a second. The limit stays on our side.

Three workarounds for PipeWire 1.4, as in Phosphor Shot (its D22): each picture
is stamped when it arrives; a pixel shape of 0/0 is replaced by 1/1; and the
question "agree on a format again?" is stopped before it reaches PipeWire's
source, which otherwise sometimes never sends another picture. The first element
after the source says "raw video": with nothing asked for, the source offers the
desktop no format and the desktop answers "target not found".

### 37. React looks at the hardware and points the way; it installs nothing (2027-01-01)

Recording hardware reads `/sys` for display controllers, their names from
hwdata's list and their kernel drivers, and tries each installed encoder once at
start with five small pictures (which may wake a sleeping graphics card for a
second). From that it works out advice in plain data (`hardware::advise`), so a
PC we don't own can be tested: the reported laptop is a unit test.

It never installs, never asks for a password and never touches the network.
An NVIDIA card without NVIDIA's driver gets a button to Phosphor Drivers, only on
Rocky Linux 10, where that app can do it; elsewhere, words. Not installed: its
page in Discover on KDE or GNOME Software elsewhere, and the `dnf` command where
there is neither. H.264 on the processor gets the commands to copy; on Rocky
they were run on a clean system. The software managers' rules this follows are
in SOFTWARE-MANAGERS.md in The-Cate-Tech/phosphor-packages.

AMD and Intel cards get no advice of their own: React can't make them encode on
Rocky, and says only what it sees.
