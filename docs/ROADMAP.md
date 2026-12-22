# Roadmap

Nothing here is promised by date. Items move into a release only once they
work on Rocky 10 and are in [TESTING.md](TESTING.md).

## Before 0.1.0 is released

- Get the engine test passing on GitHub: test-take playback reaches the end
  without showing a video frame there. Then run the full
  [manual checklist](TESTING.md) on real hardware and record the results.
- Publish 0.1.0 through the suite's release script (Petra builds, tests and
  uploads; GitHub's workflow only makes the draft).

## After 0.1.0

- **Streaming (AV1)** alongside recording.
- **Pause and resume** in one take.
- **Global hotkeys**, once Rocky 10's GNOME has the GlobalShortcuts portal.
  Until then, the window's own shortcuts.
- **Phosphor bus hooks**, so Phosphor can start, stop and mark takes.
- **A GPU compositor**, to lower CPU use with the camera and desktop together.

## Not planned

React is not an OBS replacement (DECISIONS, first entry): no scenes, no
sources tree, no overlays, no transitions, no plugins. It stays four fixed layouts.
