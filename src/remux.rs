// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Dennis Walter Godowsky
//! After Stop: copy the recorded streams into another container. Video is never
//! re-encoded. Blocking; run it off the UI thread.

use gst::prelude::*;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// MP4 with faststart and Opus audio, for phones and browsers.
    Mp4Opus,
    /// MOV with the PCM audio untouched, for editors that won't take MKV.
    MovPcm,
}

pub fn run(input: &Path, output: &Path, target: Target) -> Result<(), String> {
    let p = gst::Pipeline::with_name("remux");
    let mk = |f: &str| gst::ElementFactory::make(f).build().map_err(|_| format!("missing element {f}"));
    let src = mk("filesrc")?;
    src.set_property("location", input.to_string_lossy().to_string());
    let demux = mk("matroskademux")?;
    let mux = match target {
        Target::Mp4Opus => mk("mp4mux")?,
        Target::MovPcm => mk("qtmux")?,
    };
    // Faststart needs a scratch copy as big as the recording. GStreamer puts it
    // in /tmp, which is RAM on Fedora, Debian 13 and Arch; keep it next to the
    // output instead, on the disk that has to hold the result anyway.
    let scratch = output.with_extension("part");
    if mux.find_property("faststart").is_some() {
        mux.set_property("faststart", true);
        mux.set_property("faststart-file", scratch.to_string_lossy().to_string());
    }
    let sink = mk("filesink")?;
    sink.set_property("location", output.to_string_lossy().to_string());
    p.add_many([&src, &demux, &mux, &sink]).map_err(|e| e.to_string())?;
    gst::Element::link_many([&src, &demux]).map_err(|e| e.to_string())?;
    gst::Element::link_many([&mux, &sink]).map_err(|e| e.to_string())?;

    let pw = p.downgrade();
    let muxc = mux.clone();
    // A stream that can't be carried over is a failure, never a silent gap:
    // the caller may delete the original after a MOV remux.
    let problem: Arc<Mutex<Option<String>>> = Arc::default();
    let video = Arc::new(AtomicBool::new(false));
    let (problem_cb, video_cb) = (problem.clone(), video.clone());
    demux.connect_pad_added(move |_, pad| {
        let fail = |m: String| *problem_cb.lock().unwrap() = Some(m);
        let Some(p) = pw.upgrade() else { return };
        let Some(caps) = pad.current_caps() else { return fail("a stream has no format".into()) };
        let Some(s) = caps.structure(0) else { return };
        let name = s.name().to_string();
        // Every branch starts with a queue: the demuxer feeds all streams from
        // one thread, and the muxer waits for each stream in turn.
        let chain: Vec<&str> = if name == "video/x-h264" {
            vec!["queue", "h264parse"]
        } else if name == "video/x-av1" {
            vec!["queue", "av1parse"]
        } else if name.starts_with("audio/") {
            match target {
                Target::Mp4Opus => vec!["queue", "audioconvert", "audioresample", "opusenc"],
                Target::MovPcm => vec!["queue", "audioconvert"],
            }
        } else {
            return fail(format!("can't carry over {name}"));
        };
        let elems: Vec<gst::Element> = chain
            .iter()
            .filter_map(|f| gst::ElementFactory::make(f).build().ok())
            .collect();
        if elems.len() != chain.len() {
            return fail(format!("missing one of: {}", chain.join(", ")));
        }
        // Unbounded queues: if one stream runs ahead in the file, the demuxer
        // must not block waiting for the other.
        if let Some(q) = elems.first() {
            q.set_property("max-size-buffers", 0u32);
            q.set_property("max-size-bytes", 0u32);
            q.set_property("max-size-time", 0u64);
        }
        if let Some(enc) = elems.iter().find(|e| e.find_property("bitrate").is_some() && name.starts_with("audio/")) {
            enc.set_property("bitrate", 192_000i32);
        }
        let tmpl = if name.starts_with("video/") { "video_%u" } else { "audio_%u" };
        let linked = (|| -> Option<()> {
            p.add_many(elems.iter()).ok()?;
            gst::Element::link_many(elems.iter()).ok()?;
            let mpad = muxc.request_pad_simple(tmpl)?;
            elems.last()?.static_pad("src")?.link(&mpad).ok()?;
            for e in &elems {
                e.sync_state_with_parent().ok()?;
            }
            pad.link(&elems.first()?.static_pad("sink")?).ok()?;
            Some(())
        })();
        if linked.is_none() {
            return fail(format!("the target format won't take {name}"));
        }
        if name.starts_with("video/") {
            video_cb.store(true, Ordering::Release);
        }
    });

    let mut result = p.set_state(gst::State::Playing).map(|_| ()).map_err(|e| e.to_string());
    let bus = p.bus().unwrap();
    // No overall time limit (a long recording on a slow disk is fine), but give
    // up if the output hasn't grown for a minute.
    let (mut size, mut stalled) = (0u64, 0u32);
    while result.is_ok() {
        use gst::MessageView;
        if let Some(m) = problem.lock().unwrap().take() {
            result = Err(m);
            break;
        }
        let types = [gst::MessageType::Eos, gst::MessageType::Error];
        match bus.timed_pop_filtered(gst::ClockTime::from_seconds(1), &types).as_ref().map(|m| m.view()) {
            Some(MessageView::Eos(_)) => break,
            Some(MessageView::Error(e)) => result = Err(format!("{}", e.error())),
            _ => {
                let len = |p: &Path| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
                let now = len(output) + len(&scratch);
                stalled = if now == size { stalled + 1 } else { 0 };
                size = now;
                if stalled >= 60 {
                    result = Err("it stopped making progress".into());
                }
            }
        }
    }
    let _ = p.set_state(gst::State::Null);
    if result.is_ok() {
        if let Some(m) = problem.lock().unwrap().take() {
            result = Err(m);
        } else if !video.load(Ordering::Acquire) {
            result = Err("no video came across".into());
        } else {
            // The copy must hold about as much as the original: compressed
            // video moves over byte for byte.
            let len = |p: &Path| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
            if target == Target::MovPcm && len(output) < len(input) / 10 * 9 {
                result = Err("the copy came out too small".into());
            }
        }
    }
    let _ = std::fs::remove_file(&scratch);
    if result.is_err() {
        let _ = std::fs::remove_file(output);
    }
    result
}
