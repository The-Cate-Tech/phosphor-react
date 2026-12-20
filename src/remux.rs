// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Dennis Walter Godowsky
//! After Stop: copy the recorded streams into another container. Video is never
//! re-encoded. Blocking; run it off the UI thread.

use gst::prelude::*;
use std::path::Path;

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
    if mux.find_property("faststart").is_some() {
        mux.set_property("faststart", true);
    }
    let sink = mk("filesink")?;
    sink.set_property("location", output.to_string_lossy().to_string());
    p.add_many([&src, &demux, &mux, &sink]).map_err(|e| e.to_string())?;
    gst::Element::link_many([&src, &demux]).map_err(|e| e.to_string())?;
    gst::Element::link_many([&mux, &sink]).map_err(|e| e.to_string())?;

    let pw = p.downgrade();
    let muxc = mux.clone();
    demux.connect_pad_added(move |_, pad| {
        let Some(p) = pw.upgrade() else { return };
        let Some(caps) = pad.current_caps() else { return };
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
            return;
        };
        let elems: Vec<gst::Element> = chain
            .iter()
            .filter_map(|f| gst::ElementFactory::make(f).build().ok())
            .collect();
        if elems.len() != chain.len() {
            return;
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
        let _ = p.add_many(elems.iter());
        let _ = gst::Element::link_many(elems.iter());
        let tmpl = if name.starts_with("video/") { "video_%u" } else { "audio_%u" };
        if let (Some(first), Some(last)) = (elems.first(), elems.last()) {
            if let Some(mpad) = muxc.request_pad_simple(tmpl) {
                let _ = last.static_pad("src").unwrap().link(&mpad);
            }
            for e in &elems {
                let _ = e.sync_state_with_parent();
            }
            let _ = pad.link(&first.static_pad("sink").unwrap());
        }
    });

    p.set_state(gst::State::Playing).map_err(|e| e.to_string())?;
    let bus = p.bus().unwrap();
    let mut result = Ok(());
    for msg in bus.iter_timed(gst::ClockTime::from_seconds(3600)) {
        use gst::MessageView;
        match msg.view() {
            MessageView::Eos(_) => break,
            MessageView::Error(e) => {
                result = Err(format!("{}", e.error()));
                break;
            }
            _ => {}
        }
    }
    let _ = p.set_state(gst::State::Null);
    if result.is_err() {
        let _ = std::fs::remove_file(output);
    }
    result
}
