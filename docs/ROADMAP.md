# Roadmap

Nothing here is promised by date. Items move into a release only once they
work on Rocky 10 and are in [TESTING.md](TESTING.md).

## Still open since 0.1.0

- A KDE session: nothing in React has run under Plasma yet.
- A laptop with two graphics cards, before and after Phosphor Drivers has set
  up NVIDIA's driver (the report behind 0.1.2 came from one).
- Run the full [manual checklist](TESTING.md) on real hardware and record the
  results.

## After 0.1.0

- **Streaming (AV1)** alongside recording.
- **Pause and resume** in one take.
- **Global hotkeys**, once Rocky 10's GNOME has the GlobalShortcuts portal.
  Until then, the window's own shortcuts.
- **Phosphor bus hooks**, so Phosphor can start, stop and mark takes.
- **A GPU compositor**, to lower CPU use with the camera and desktop together.

## Ideas from the 2026-12-23 test pass (not decided)

- Pause and resume; a "mark this moment" key that writes chapter marks
- Countdown before recording; auto-stop after a set time
- Camera controls (exposure, white balance, focus) for webcams
- A second audio input (e.g. the capture card's HDMI sound) with its own meter
- Push-to-mute and a mic mute button with a clear on-screen state
- Screenshot of the current canvas
- Recover/repair for a recording cut off by a power loss
- Per-take notes or a title in the file name

## Not planned

React is not an OBS replacement (DECISIONS, first entry): no scenes, no
sources tree, no overlays, no transitions, no plugins. It stays four fixed layouts.
