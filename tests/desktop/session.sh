#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Dennis Walter Godowsky
# session.sh CMD...: a small desktop session (compositor, sound) then CMD
export XDG_RUNTIME_DIR=/tmp/xrt; rm -rf $XDG_RUNTIME_DIR; mkdir -m700 $XDG_RUNTIME_DIR
export LIBGL_ALWAYS_SOFTWARE=1 GSK_RENDERER=cairo NO_AT_BRIDGE=1
exec dbus-run-session -- bash -c '
pipewire >/tmp/pw.log 2>&1 & sleep 1; wireplumber >/tmp/wp.log 2>&1 & sleep 1; (while :; do pipewire-pulse >/tmp/pp.log 2>&1; sleep 9; done) & sleep 2
if [ -n "$USE_X" ]; then Xvfb :77 -screen 0 1600x1000x24 >/dev/null 2>&1 & export DISPLAY=:77 GDK_BACKEND=x11; sleep 1; (openbox >/dev/null 2>&1 &)
else weston --backend=headless --socket=wl-t --width=1600 --height=1000 >/tmp/weston.log 2>&1 & export WAYLAND_DISPLAY=wl-t GDK_BACKEND=wayland; sleep 2; fi
pactl load-module module-null-sink sink_name=speakers >/dev/null; pactl set-default-sink speakers
pactl load-module module-null-sink media.class=Audio/Source/Virtual sink_name=phosphor_mic channel_map=stereo >/dev/null
gst-launch-1.0 -q audiotestsrc is-live=true freq=440 volume=0.3 ! audioconvert ! pulsesink device=phosphor_mic >/tmp/tone.log 2>&1 &
sleep 1; "$@"; r=$?; kill $(jobs -p) 2>/dev/null; exit $r' _ "$@"
