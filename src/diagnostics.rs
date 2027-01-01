// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Dennis Walter Godowsky
//! What GStreamer pieces are on this machine, and an offline self-test.

use gst::prelude::*;
use std::path::Path;

use crate::encoders::{self, Codec};

/// (element, what it's for, required)
const ELEMENTS: &[(&str, &str, bool)] = &[
    ("compositor", "the 1080p canvas", true),
    ("videotestsrc", "canvas background", true),
    ("videoconvert", "colour conversion", true),
    ("videoscale", "preview scaling", true),
    ("videobox", "camera framing / desqueeze", true),
    ("videoflip", "mirror", true),
    ("v4l2src", "cameras and capture cards", true),
    ("jpegdec", "MJPEG webcams and capture cards", true),
    ("decodebin", "cameras with unusual formats", false),
    ("pipewiresrc", "screen capture (pipewire-gstreamer)", true),
    ("videorate", "screen capture: no more pictures than the recording needs", true),
    ("capssetter", "screen capture", true),
    ("vp8enc", "recording on a PC with no other encoder", false),
    ("pulsesrc", "mic and desktop audio via pipewire-pulse", false),
    ("level", "audio meters", true),
    ("audiomixer", "mixing voice + desktop", true),
    ("matroskamux", "crash-safe MKV recording", true),
    ("matroskademux", "remux after Stop", true),
    ("h264parse", "H.264 muxing", false),
    ("av1parse", "AV1 muxing", false),
    ("mp4mux", "optional MP4 copy", false),
    ("qtmux", "optional MOV master", false),
    ("opusenc", "MP4 copy audio", false),
    ("appsink", "preview", true),
    ("valve", "preview pause", true),
    ("playbin", "test-take playback", true),
];

pub fn report() -> String {
    let mut s = String::new();
    s.push_str(&format!("Phosphor React {}\n", env!("CARGO_PKG_VERSION")));
    s.push_str(&format!("GStreamer {}\n\n", gst::version_string()));
    s.push_str("Elements\n");
    for (el, what, req) in ELEMENTS {
        let ok = gst::ElementFactory::find(el).is_some();
        let mark = if ok { "ok     " } else if *req { "MISSING" } else { "absent " };
        s.push_str(&format!("  {mark} {el:<14} {what}\n"));
    }
    for codec in Codec::ALL {
        s.push_str(&format!("\n{} encoders (in Auto order)\n", codec.label()));
        let list = encoders::available(codec);
        if list.is_empty() {
            s.push_str(&format!("  none. {}\n", encoders::install_hint(codec)));
        }
        for e in list {
            let state = if encoders::is_broken(e.element) { "  DOESN'T START HERE" } else { "" };
            s.push_str(&format!("  {} · {} ({}){state}\n", e.short, e.runs_on, e.element));
        }
        let play = encoders::decoders(codec);
        s.push_str(&format!("{} playback (test takes)\n", codec.label()));
        if play.is_empty() {
            s.push_str(&format!("  none. {}\n", encoders::playback_hint(codec)));
        } else {
            s.push_str(&format!("  {}\n", play.join(", ")));
        }
    }
    let f = crate::hardware::Facts::gather();
    s.push_str("\nGraphics\n");
    if f.gpus.is_empty() {
        s.push_str("  none found\n");
    }
    for g in &f.gpus {
        s.push_str(&format!("  {} [{:04x}:{:04x}]: {}\n", g.name, g.vendor, g.device, f.gpu_state(g)));
    }
    s.push_str(&match encoders::resolve(Codec::H264, "auto") {
        Some(c) => format!("\nA recording made now (codec H.264, encoder Auto)\n  {} with {} ({})\n", c.info.codec.label(), c.info.short, c.info.element),
        None => "\nA recording made now\n  not possible: no video encoder works here\n".to_string(),
    });
    let advice = crate::hardware::advise(&f);
    if !advice.is_empty() {
        s.push_str("\nWhat would make it better (Recording hardware in the menu)\n");
    }
    for a in advice {
        s.push_str(&format!("  {}\n", a.title));
        if let crate::hardware::Fix::Commands(c) = a.fix {
            for line in c {
                s.push_str(&format!("    {line}\n"));
            }
        }
    }
    s.push_str("\nNotes\n  Nothing is bundled or downloaded by this app.\n");
    s
}

/// Offline self-test: layout maths, then a short synthetic recording with the
/// first encoder found, then the MP4 remux. Exit code 0 = pass.
pub fn selftest() -> i32 {
    let mut failures = 0;
    for (el, _, req) in ELEMENTS {
        if *req && gst::ElementFactory::find(el).is_none() {
            println!("FAIL required element missing: {el}");
            failures += 1;
        }
    }
    // Layout maths (same checks as the unit tests, at runtime).
    use crate::layout::*;
    let f = fit(2560, 1440, regions(Layout::React).screen_area.unwrap());
    if (f.w, f.h) != (1440, 810) {
        println!("FAIL letterbox maths");
        failures += 1;
    }
    let dir = std::env::temp_dir().join(format!("phosphor-react-selftest-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    // Test each encoder first, as the app does when it starts.
    encoders::probe_all();
    println!("{}", report());
    if encoders::resolve(Codec::H264, "auto").is_none() {
        println!("FAIL no video encoder works here, not even VP8");
        failures += 1;
    }
    for codec in Codec::ALL {
        let Some(info) = encoders::pick(codec, "auto") else {
            println!("skip {}: no encoder", codec.label());
            continue;
        };
        let mkv = dir.join(format!("test-{}.mkv", codec.id()));
        match synthetic(&info, &mkv) {
            Ok(()) => println!("ok   {} recording with {}", codec.label(), info.element),
            Err(e) => {
                println!("FAIL {} recording with {}: {e}", codec.label(), info.element);
                failures += 1;
                continue;
            }
        }
        if codec.fits_mp4() && gst::ElementFactory::find("mp4mux").is_some() && gst::ElementFactory::find("opusenc").is_some() {
            match crate::remux::run(&mkv, &mkv.with_extension("mp4"), crate::remux::Target::Mp4Opus) {
                Ok(()) => println!("ok   {} MP4 remux", codec.label()),
                Err(e) => {
                    println!("FAIL {} MP4 remux: {e}", codec.label());
                    failures += 1;
                }
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    println!("\n{}", if failures == 0 { "SELFTEST PASSED" } else { "SELFTEST FAILED" });
    if failures == 0 { 0 } else { 1 }
}

fn synthetic(info: &encoders::EncoderInfo, out: &Path) -> Result<(), String> {
    let p = gst::Pipeline::new();
    let mk = |f: &str| gst::ElementFactory::make(f).build().map_err(|_| format!("missing {f}"));
    let vsrc = mk("videotestsrc")?;
    vsrc.set_property("num-buffers", 60i32);
    let vcaps = gst::ElementFactory::make("capsfilter")
        .property("caps", format!("video/x-raw,width=1920,height=1080,framerate=30/1").parse::<gst::Caps>().unwrap())
        .build()
        .unwrap();
    let vconv = mk("videoconvert")?;
    let fcaps = gst::ElementFactory::make("capsfilter")
        .property("caps", format!("video/x-raw,format={}", info.format).parse::<gst::Caps>().unwrap())
        .build()
        .unwrap();
    let enc = encoders::make(info, 6000, 30)?;
    let parse = mk(info.codec.parser().unwrap_or("identity"))?;
    let asrc = mk("audiotestsrc")?;
    asrc.set_property("num-buffers", 94i32); // ~2 s at 1024 samples
    let aconv = mk("audioconvert")?;
    let acaps = gst::ElementFactory::make("capsfilter")
        .property("caps", "audio/x-raw,format=S24LE,rate=48000,channels=2".parse::<gst::Caps>().unwrap())
        .build()
        .unwrap();
    let mux = mk("matroskamux")?;
    let sink = mk("filesink")?;
    sink.set_property("location", out.to_string_lossy().to_string());
    p.add_many([&vsrc, &vcaps, &vconv, &fcaps, &enc, &parse, &asrc, &aconv, &acaps, &mux, &sink])
        .map_err(|e| e.to_string())?;
    gst::Element::link_many([&vsrc, &vcaps, &vconv, &fcaps, &enc, &parse, &mux]).map_err(|e| e.to_string())?;
    gst::Element::link_many([&asrc, &aconv, &acaps, &mux]).map_err(|e| e.to_string())?;
    gst::Element::link_many([&mux, &sink]).map_err(|e| e.to_string())?;
    p.set_state(gst::State::Playing).map_err(|e| e.to_string())?;
    let bus = p.bus().unwrap();
    let mut r = Err("timed out".to_string());
    for msg in bus.iter_timed(gst::ClockTime::from_seconds(120)) {
        match msg.view() {
            gst::MessageView::Eos(_) => {
                r = Ok(());
                break;
            }
            gst::MessageView::Error(e) => {
                r = Err(e.error().to_string());
                break;
            }
            _ => {}
        }
    }
    let _ = p.set_state(gst::State::Null);
    r
}

/// Drives the real engine with test sources: preview, a recording with live
/// layout switches, a test take with playback, and both remuxes. Offline.
pub fn engine_test() -> i32 {
    use crate::engine::{Engine, Event, Mode, Plan};
    use crate::layout::{Layout, LensGeom};
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::rc::Rc;
    std::env::set_var("PHOSPHOR_REACT_FAKE_SOURCES", "1");
    let ctx = gst::glib::MainContext::default();
    let _g = ctx.acquire().expect("main context");
    let events: Rc<RefCell<VecDeque<Event>>> = Rc::new(RefCell::new(VecDeque::new()));
    let ev = events.clone();
    let mut eng = Engine::new(Rc::new(move |e| ev.borrow_mut().push_back(e)));
    // Whatever this PC can record: H.264, else AV1, else VP8.
    let codec = encoders::resolve(Codec::H264, "auto").map_or(Codec::H264, |c| c.info.codec);
    let plan = Plan {
        camera_path: Some("/dev/video-fake".into()),
        camera_mode: None,
        mirror: true,
        lens: LensGeom { squeeze: 1.6, ..Default::default() },
        layout: Layout::React,
        mic: Some("fake".into()),
        desktop_audio: true,
        av_offset_ms: 80,
        codec,
        encoder: "auto".into(),
        quality: crate::encoders::Quality::Compact,
        fps: 30,
        separate_tracks: false,
    };
    let mut fails = 0;
    // Pump the main context for `ms`, returning early on EOS/error.
    let pump = |ms: u64, eng: &Engine, events: &Rc<RefCell<VecDeque<Event>>>| -> Option<Result<(), String>> {
        let end = std::time::Instant::now() + std::time::Duration::from_millis(ms);
        while std::time::Instant::now() < end {
            ctx.iteration(false);
            std::thread::sleep(std::time::Duration::from_millis(5));
            if eng.take_file_done() {
                return Some(Ok(()));
            }
            if let Some(e) = events.borrow_mut().pop_front() {
                return Some(match e {
                    Event::Eos => Ok(()),
                    Event::Error(s) => Err(s.msg),
                    Event::MissingPlugin(s) => Err(format!("missing plugin: {s}")),
                });
            }
        }
        None
    };
    let dir = std::env::temp_dir().join(format!("phosphor-react-enginetest-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);

    // Preview
    if let Err(e) = eng.start(Mode::Preview, &plan, None) {
        println!("FAIL preview start: {e:?}");
        return 1;
    }
    if let Some(Err(e)) = pump(1500, &eng, &events) {
        println!("FAIL preview: {e}");
        fails += 1;
    }
    match eng.pull_preview() {
        Some((w, h, _, b)) if w == 960 && h == 540 && b.len() >= 960 * 540 * 4 => println!("ok   preview frames 960x540"),
        _ => {
            // appsink keeps one; give it another moment
            pump(500, &eng, &events);
            if eng.pull_preview().is_some() { println!("ok   preview frames") } else { println!("FAIL no preview frame"); fails += 1 }
        }
    }

    // Recording with layout switches
    let dwell: u64 = 1500;
    let mkv = dir.join("rec.mkv");
    if let Err(e) = eng.start(Mode::Record(mkv.clone()), &plan, None) {
        println!("FAIL record start: {e:?}");
        return 1;
    }
    let started = std::time::Instant::now();
    for l in [Layout::Demo, Layout::Cam, Layout::Split, Layout::React] {
        if let Some(Err(e)) = pump(dwell, &eng, &events) {
            println!("FAIL during recording: {e}");
            fails += 1;
        }
        eng.set_layout(l);
    }
    let real = started.elapsed().as_millis() as i64;
    eng.finish();
    match pump(15000, &eng, &events) {
        Some(Ok(())) => {}
        other => {
            println!("FAIL record finish: {other:?}");
            fails += 1;
        }
    }
    let frames = eng.stats.encoded_frames.load(std::sync::atomic::Ordering::Relaxed);
    let dropped = eng.stats.dropped_frames.load(std::sync::atomic::Ordering::Relaxed);
    let video = eng.stats.video_ms.load(std::sync::atomic::Ordering::Relaxed) as i64;
    let got = eng.stats.screen_in.load(std::sync::atomic::Ordering::Relaxed) as i64;
    let used = eng.stats.screen_kept.load(std::sync::atomic::Ordering::Relaxed) as i64;
    eng.shutdown();
    // The test screen sends 60 pictures a second; the recording has 30.
    let most = real * plan.fps as i64 / 1000 + plan.fps as i64;
    if used > 30 && used <= most && got > used {
        println!("ok   screen: {got} pictures arrived, {used} used (at most {} a second)", plan.fps);
    } else {
        println!("FAIL screen: {got} pictures arrived, {used} used, expected up to {most}");
        fails += 1;
    }
    // However slow the machine, the picture must cover the whole take.
    if (real - video).abs() < 1500 {
        println!("ok   picture keeps up with the clock ({video} of {real} ms)");
    } else {
        println!("FAIL picture covers only {video} of {real} ms");
        fails += 1;
    }
    let size = std::fs::metadata(&mkv).map(|m| m.len()).unwrap_or(0);
    if size > 10_000 && frames > 10 {
        println!("ok   recorded {size} bytes, {frames} frames encoded, {dropped} dropped, 4 live layout switches");
    } else {
        println!("FAIL recording too small ({size} bytes, {frames} frames)");
        fails += 1;
    }
    if !codec.fits_mp4() {
        println!("skip mp4 and mov remux: they can't hold {}", codec.label());
    }
    for (t, ext) in [(crate::remux::Target::Mp4Opus, "mp4"), (crate::remux::Target::MovPcm, "mov")].into_iter().filter(|_| codec.fits_mp4()) {
        match crate::remux::run(&mkv, &mkv.with_extension(ext), t) {
            Ok(()) => println!("ok   {ext} remux"),
            Err(e) => {
                println!("FAIL {ext} remux: {e}");
                fails += 1;
            }
        }
    }

    // Test take + playback
    let take = dir.join("take.mkv");
    if eng.start(Mode::Test(take.clone()), &plan, None).is_ok() {
        pump(2000, &eng, &events);
        eng.finish();
        let r = pump(15000, &eng, &events);
        let clap = eng.clap_result();
        let frames = eng.stats.encoded_frames.load(std::sync::atomic::Ordering::Relaxed);
        println!("     test take: {frames} frames; clap analysis ran: {}", match clap { Ok(c) => format!("{} ms", c.offset_ms), Err(e) => e.to_string() });
        if matches!(r, Some(Ok(()))) && frames > 0 {
            println!("ok   test take finished");
        } else {
            println!("FAIL test take ({r:?}, {frames} frames)");
            fails += 1;
        }
        events.borrow_mut().clear();
        let can_play = !encoders::decoders(codec).is_empty();
        // A fakesink for audio: this tests the video path, and a machine with
        // no sound server (CI) would otherwise fail to start playback at all.
        let quiet = gst::ElementFactory::make("fakesink").property("sync", true).build().ok();
        if let Err(e) = eng.play_file_with(&take, quiet) {
            println!("FAIL playback: {e}");
            fails += 1;
        } else {
            // Don't use pump() here: take_file_done() is still set from the
            // test take, so pump() would return at once, before the first
            // frame. Wait for a frame directly. The limit is generous: on two
            // cores busy with other work the first one took over 5 s.
            let begun = std::time::Instant::now();
            let end = begun + std::time::Duration::from_secs(30);
            let mut got = false;
            let mut missing = None;
            while !got && missing.is_none() && std::time::Instant::now() < end {
                ctx.iteration(false);
                std::thread::sleep(std::time::Duration::from_millis(10));
                got = eng.pull_preview().is_some();
                missing = events.borrow().iter().find_map(|e| match e {
                    Event::MissingPlugin(s) => Some(s.clone()),
                    _ => None,
                });
            }
            match (got, missing) {
                (true, _) => println!("ok   test playback frames (first after {} ms)", begun.elapsed().as_millis()),
                // No decoder on this machine: the app has to say so rather
                // than show a blank picture, and this is how it finds out.
                (false, Some(s)) if !can_play => {
                    println!("ok   missing decoder reported ({s})");
                    println!("skip test playback frames: {}", encoders::playback_hint(codec));
                }
                (false, m) => {
                    println!("FAIL no playback frames (decoders: {:?}, missing: {m:?}, events: {:?})", encoders::decoders(codec), events.borrow());
                    fails += 1;
                }
            }
        }
        eng.shutdown();
    } else {
        println!("FAIL test take start");
        fails += 1;
    }
    if std::env::var_os("PHOSPHOR_REACT_KEEP").is_some() {
        println!("kept files in {}", dir.display());
    } else {
        let _ = std::fs::remove_dir_all(&dir);
    }
    println!("\n{}", if fails == 0 { "ENGINE TEST PASSED" } else { "ENGINE TEST FAILED" });
    if fails == 0 { 0 } else { 1 }
}

/// Preview snapshots of all four layouts with test sources, written as PPM
/// files into `dir`. For checking framing by eye (`--layout-shots DIR`).
pub fn layout_shots(dir: &Path) -> i32 {
    use crate::engine::{Engine, Mode, Plan};
    use crate::layout::{Layout, LensGeom};
    use std::rc::Rc;
    std::env::set_var("PHOSPHOR_REACT_FAKE_SOURCES", "1");
    let ctx = gst::glib::MainContext::default();
    let _g = ctx.acquire().expect("main context");
    let mut eng = Engine::new(Rc::new(|_| {}));
    let plan = Plan {
        camera_path: Some("/dev/video-fake".into()),
        camera_mode: None,
        mirror: false,
        lens: LensGeom { squeeze: 1.6, ..Default::default() },
        layout: Layout::React,
        mic: None,
        desktop_audio: false,
        av_offset_ms: 0,
        codec: Codec::H264,
        encoder: "auto".into(),
        quality: crate::encoders::Quality::Compact,
        fps: 30,
        separate_tracks: false,
    };
    if let Err(e) = eng.start(Mode::Preview, &plan, None) {
        println!("FAIL {e:?}");
        return 1;
    }
    let _ = std::fs::create_dir_all(dir);
    for l in Layout::ALL {
        eng.set_layout(l);
        let end = std::time::Instant::now() + std::time::Duration::from_millis(2500);
        let mut last = None;
        while std::time::Instant::now() < end {
            ctx.iteration(false);
            if let Some(f) = eng.pull_preview() {
                last = Some(f);
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let Some((w, h, stride, bytes)) = last else {
            println!("FAIL no frame for {}", l.label());
            return 1;
        };
        let mut ppm = format!("P6\n{w} {h}\n255\n").into_bytes();
        for y in 0..h as usize {
            for x in 0..w as usize {
                let i = y * stride + x * 4;
                ppm.extend_from_slice(&bytes[i..i + 3]);
            }
        }
        let p = dir.join(format!("{}.ppm", l.id()));
        let _ = std::fs::write(&p, ppm);
        println!("wrote {}", p.display());
    }
    eng.shutdown();
    0
}
