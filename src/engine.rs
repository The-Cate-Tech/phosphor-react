// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Dennis Walter Godowsky
//! The GStreamer pipeline. One graph does preview, test takes and recording:
//!
//! ```text
//! background ─┐
//! camera ─ decode ─ flip ─ box  ─┼─ compositor 1920x1080 ─ tee ─┬─ preview (appsink, 960x540 RGBA)
//! screen (portal) ─ convert ─────┘                              └─ encoder ─ parse ─┐
//! mic ─ level ─┬─ audiomixer ─ PCM 48k S24 ─────────────────────────────────────── matroskamux ─ file
//! desktop ─ level ┘   (or one track each with "separate tracks")
//! ```
//!
//! Layout switches only move compositor pads and change the crop, so they work
//! mid-recording. Starting/stopping a recording rebuilds the graph (half a
//! second of preview blink) because a clean rebuild is far more reliable than
//! hot-plugging a muxer branch (DECISIONS.md #9).

use gst::prelude::*;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::clap::{self, AudioPoint, MotionPoint};
use crate::devices;
use crate::encoders::{self, Codec, EncoderInfo, Quality};
use crate::layout::{self, Layout, LensGeom, CANVAS_H, CANVAS_W};
use crate::portal::ScreenShare;

/// A canvas frame this late means the PC can't keep up; skip ahead. Well above
/// the slack below plus what sources normally add.
const LATE_NS: i64 = 400_000_000;

/// Extra time the live mixers wait for late sources.
const SLACK_NS: u64 = 120_000_000;

/// One way of writing colours for the whole canvas, HD's. Left open, a small
/// picture gets SD's and a large one HD's, the canvas follows whichever came
/// last, and a layout switch changes the recording's colours mid-file (which
/// a VP8 recording can't survive at all).
const COLOURS: &str = "bt709";

pub const PREVIEW_W: i32 = 960;
pub const PREVIEW_H: i32 = 540;

#[derive(Clone, Debug, PartialEq)]
pub enum Mode {
    Preview,
    Record(PathBuf),
    /// A short take that is played back and then thrown away.
    Test(PathBuf),
}

/// What a pipeline is built from; a snapshot of the settings.
#[derive(Clone, Debug)]
pub struct Plan {
    pub camera_path: Option<String>,
    /// The exact mode to open it in; None lets GStreamer negotiate.
    pub camera_mode: Option<devices::CamMode>,
    pub mirror: bool,
    pub lens: LensGeom,
    pub layout: Layout,
    pub mic: Option<String>,
    pub desktop_audio: bool,
    pub av_offset_ms: i64,
    pub codec: Codec,
    pub encoder: String,
    pub quality: Quality,
    pub fps: i32,
    pub separate_tracks: bool,
}

/// Numbers the UI polls. Written from streaming threads, so all atomics.
#[derive(Default)]
pub struct Stats {
    pub encoded_frames: AtomicU64,
    pub dropped_frames: AtomicU64,
    /// Running time (ms) of the newest frame handed to the encoder.
    pub video_ms: AtomicU64,
    /// Wall-clock ms of the last camera frame (0 = never).
    pub last_camera_ms: AtomicU64,
    /// Wall-clock ms of the last picture from the shared screen (0 = never).
    pub last_screen_ms: AtomicU64,
    /// Pictures the desktop sent / pictures kept, since the pipeline started.
    pub screen_in: AtomicU64,
    pub screen_kept: AtomicU64,
    /// f64 bits, dBFS
    pub mic_peak: AtomicU64,
    pub desk_peak: AtomicU64,
    /// Wall-clock ms of the last clip (peak >= -1 dBFS).
    pub last_clip_ms: AtomicU64,
}

impl Stats {
    pub fn reset(&self) {
        self.encoded_frames.store(0, Ordering::Relaxed);
        self.dropped_frames.store(0, Ordering::Relaxed);
        self.video_ms.store(0, Ordering::Relaxed);
        self.last_camera_ms.store(0, Ordering::Relaxed);
        self.last_screen_ms.store(0, Ordering::Relaxed);
        self.screen_in.store(0, Ordering::Relaxed);
        self.screen_kept.store(0, Ordering::Relaxed);
        self.mic_peak.store((-90.0f64).to_bits(), Ordering::Relaxed);
        self.desk_peak.store((-90.0f64).to_bits(), Ordering::Relaxed);
    }
    pub fn mic_db(&self) -> f64 {
        f64::from_bits(self.mic_peak.load(Ordering::Relaxed))
    }
    pub fn desk_db(&self) -> f64 {
        f64::from_bits(self.desk_peak.load(Ordering::Relaxed))
    }
}

/// Test sources instead of real devices (CI and `--engine-test`).
pub fn fake_sources() -> bool {
    std::env::var_os("PHOSPHOR_REACT_FAKE_SOURCES").is_some()
}

/// Tests only: `PHOSPHOR_REACT_FAKE_FAIL=cam:90` makes that fake source die
/// after 90 buffers, like a pulled cable.
fn fake_failure(tag: &str) -> Result<Option<gst::Element>, String> {
    if !fake_sources() {
        return Ok(None);
    }
    let Ok(v) = std::env::var("PHOSPHOR_REACT_FAKE_FAIL") else { return Ok(None) };
    let Some(n) = v.split(',').find_map(|x| x.strip_prefix(tag)?.strip_prefix(':')?.parse::<i32>().ok()) else {
        return Ok(None);
    };
    let e = make("identity", Some(&format!("{tag}fail")))?;
    e.set_property("error-after", n);
    Ok(Some(e))
}

fn fake_failure_after(tag: &str) -> Option<i32> {
    let v = std::env::var("PHOSPHOR_REACT_FAKE_FAIL").ok()?;
    v.split(',').find_map(|x| x.strip_prefix(tag)?.strip_prefix(':')?.parse::<i32>().ok())
}

/// Does this camera give a picture right now? Opens it on its own for up to 3 s.
/// Blocking; run it off the UI thread, and only while nothing else has it open.
pub fn camera_answers(path: &str) -> bool {
    if fake_sources() {
        return true;
    }
    let (Ok(src), Ok(sink)) = (make("v4l2src", None), make("fakesink", None)) else { return false };
    src.set_property("device", path);
    src.set_property("num-buffers", 2i32);
    let p = gst::Pipeline::new();
    if p.add_many([&src, &sink]).is_err() || src.link(&sink).is_err() {
        return false;
    }
    let _ = p.set_state(gst::State::Playing);
    let types = [gst::MessageType::Eos, gst::MessageType::Error];
    let ok = p
        .bus()
        .and_then(|b| b.timed_pop_filtered(gst::ClockTime::from_seconds(3), &types))
        .is_some_and(|m| m.type_() == gst::MessageType::Eos);
    let _ = p.set_state(gst::State::Null);
    ok
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Geometry that streaming threads and the UI both touch.
struct Geo {
    layout: Layout,
    lens: LensGeom,
    camera_frame: Option<(i32, i32)>,
    screen_frame: Option<(i32, i32)>,
    cam_pad: Option<gst::Pad>,
    scr_pad: Option<gst::Pad>,
    /// Sets the size the screen is scaled to before it reaches the canvas.
    scr_size: Option<gst::Element>,
    scr_size_now: Option<(i32, i32)>,
    /// Raw format of the canvas ("I420" or "NV12").
    format: &'static str,
    crop: Option<gst::Element>,
    /// Crop currently set on videocrop.
    crop_now: Option<layout::Crop>,
    /// Camera box waiting for the re-cropped frames to reach the compositor.
    pending_cam_box: Option<layout::Rect>,
}

fn screen_caps(format: &str, w: i32, h: i32) -> gst::Caps {
    gst::Caps::builder("video/x-raw")
        .field("format", format)
        .field("width", w.max(2))
        .field("height", h.max(2))
        .field("pixel-aspect-ratio", gst::Fraction::new(1, 1))
        .field("colorimetry", COLOURS)
        .build()
}

fn place(pad: &gst::Pad, b: layout::Rect) {
    pad.set_property("xpos", b.x);
    pad.set_property("ypos", b.y);
    pad.set_property("width", b.w);
    pad.set_property("height", b.h);
}

impl Geo {
    fn apply(&mut self) {
        let r = layout::regions(self.layout);
        if let Some(pad) = self.cam_pad.clone() {
            match r.camera {
                Some(b) => {
                    pad.set_property("zorder", if r.camera_on_top { 3u32 } else { 1u32 });
                    let new_crop = self
                        .camera_frame
                        .map(|(fw, fh)| layout::camera_crop(fw, fh, self.lens, b.w, b.h));
                    match (&self.crop, new_crop) {
                        (Some(crop), Some(c)) if self.crop_now != Some(c) => {
                            // A new crop changes the frame size. Move the pad only
                            // when frames of the new size arrive (camq caps probe),
                            // so no frame is ever drawn stretched into the wrong box.
                            crop.set_property("left", c.left);
                            crop.set_property("right", c.right);
                            crop.set_property("top", c.top);
                            crop.set_property("bottom", c.bottom);
                            // Make the new size take effect on the next frame
                            // (otherwise it can wait for an unrelated renegotiation).
                            if let Some(src) = crop.static_pad("src") {
                                src.mark_reconfigure();
                            }
                            pad.push_event(gst::event::Reconfigure::new());
                            self.crop_now = Some(c);
                            self.pending_cam_box = Some(b);
                        }
                        _ => {
                            self.pending_cam_box = None;
                            place(&pad, b);
                            pad.set_property("alpha", 1.0f64);
                        }
                    }
                }
                None => {
                    self.pending_cam_box = None;
                    pad.set_property("alpha", 0.0f64);
                }
            }
        }
        if let Some(pad) = &self.scr_pad {
            match r.screen_area {
                Some(area) => {
                    let (sw, sh) = self.screen_frame.unwrap_or((area.w, area.h));
                    let b = layout::fit(sw, sh, area);
                    // Scale once, in the screen's own thread, straight to the
                    // size and format the canvas wants. The canvas then only
                    // places it (DECISIONS.md #36).
                    if let Some(size) = self.scr_size.as_ref().filter(|_| self.scr_size_now != Some((b.w, b.h))) {
                        size.set_property("caps", screen_caps(self.format, b.w, b.h));
                        self.scr_size_now = Some((b.w, b.h));
                    }
                    place(pad, b);
                    pad.set_property("zorder", 2u32);
                    pad.set_property("alpha", 1.0f64);
                }
                None => pad.set_property("alpha", 0.0f64),
            }
        }
    }

    /// Re-cropped camera frames have reached the compositor's queue exit.
    fn camera_caps_arrived(&mut self) {
        if let (Some(b), Some(pad)) = (self.pending_cam_box.take(), &self.cam_pad) {
            place(pad, b);
            pad.set_property("alpha", 1.0f64);
        }
    }
}

/// Which part of the graph a problem came from. Losing a source must not take
/// the recording down with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Camera,
    Screen,
    Mic,
    Desktop,
    Encoder,
    /// The file, or anything else the recording can't go on without.
    Core,
}

impl Part {
    /// From an element's full path; our elements are named by part.
    fn of(path: &str) -> Part {
        // The outermost named element decides (decoders sit inside "camdec").
        for seg in path.split('/').filter_map(|s| s.split(':').next_back()) {
            for (prefix, part) in [
                ("cam", Part::Camera),
                ("screen", Part::Screen),
                ("mic", Part::Mic),
                ("desk", Part::Desktop),
                ("venc", Part::Encoder),
            ] {
                if seg.starts_with(prefix) {
                    return part;
                }
            }
        }
        Part::Core
    }

    pub fn is_source(self) -> bool {
        matches!(self, Part::Camera | Part::Screen | Part::Mic | Part::Desktop)
    }

    pub fn label(self) -> &'static str {
        match self {
            Part::Camera => "Camera",
            Part::Screen => "Screen",
            Part::Mic => "Mic",
            Part::Desktop => "Desktop audio",
            Part::Encoder => "Encoder",
            Part::Core => "Recording",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Problem {
    pub part: Part,
    pub msg: String,
}

impl From<String> for Problem {
    fn from(msg: String) -> Problem {
        Problem { part: Part::Core, msg }
    }
}

impl From<&str> for Problem {
    fn from(msg: &str) -> Problem {
        msg.to_string().into()
    }
}

fn problem_from(e: &gst::message::Error) -> Problem {
    let path = e.src().map(|s| s.path_string().to_string()).unwrap_or_default();
    Problem { part: Part::of(&path), msg: e.error().to_string() }
}

#[derive(Debug)]
pub enum Event {
    Error(Problem),
    Eos,
    /// GStreamer had no plugin for something in the file it was asked to play
    /// (its own description, e.g. "H.264 decoder"). It plays the rest.
    MissingPlugin(String),
}

pub struct Engine {
    pipeline: Option<gst::Pipeline>,
    _bus_watch: Option<gst::bus::BusWatchGuard>,
    geo: Arc<Mutex<Geo>>,
    pub stats: Arc<Stats>,
    preview: Option<gst_app::AppSink>,
    pub mode: Mode,
    pub encoder: Option<EncoderInfo>,
    clap_audio: Arc<Mutex<Vec<AudioPoint>>>,
    clap_motion: Arc<Mutex<Vec<MotionPoint>>>,
    file_done: Arc<std::sync::atomic::AtomicBool>,
    preview_on: std::cell::Cell<bool>,
    started: std::cell::Cell<Option<std::time::Instant>>,
    on_event: std::rc::Rc<dyn Fn(Event)>,
}

fn make(factory: &str, name: Option<&str>) -> Result<gst::Element, String> {
    let mut b = gst::ElementFactory::make(factory);
    if let Some(n) = name {
        b = b.name(n);
    }
    b.build().map_err(|_| format!("Missing GStreamer element \"{factory}\" (see Diagnostics)."))
}

fn caps(s: &str) -> gst::Element {
    gst::ElementFactory::make("capsfilter")
        .property("caps", s.parse::<gst::Caps>().expect("static caps"))
        .build()
        .expect("capsfilter is core")
}

fn leaky_queue(name: Option<&str>, buffers: u32) -> Result<gst::Element, String> {
    let q = make("queue", name)?;
    q.set_property_from_str("leaky", "downstream");
    q.set_property("max-size-buffers", buffers);
    q.set_property("max-size-bytes", 0u32);
    q.set_property("max-size-time", 0u64);
    Ok(q)
}

/// A compositor input that keeps lateness reports to the compositor itself.
/// Passed on, they make every converter in the source chains drop frames too.
fn canvas_pad(comp: &gst::Element) -> Result<gst::Pad, String> {
    let pad = comp.request_pad_simple("sink_%u").ok_or("compositor pad")?;
    pad.add_probe(gst::PadProbeType::EVENT_UPSTREAM, |_, info| match &info.data {
        Some(gst::PadProbeData::Event(ev)) if ev.type_() == gst::EventType::Qos => gst::PadProbeReturn::Drop,
        _ => gst::PadProbeReturn::Ok,
    });
    Ok(pad)
}

fn set_if<V: Into<gst::glib::Value>>(e: &gst::Element, prop: &str, v: V) {
    if e.find_property(prop).is_some() {
        e.set_property(prop, v);
    }
}

fn link(chain: &[&gst::Element]) -> Result<(), String> {
    gst::Element::link_many(chain.iter().copied()).map_err(|e| format!("link failed: {e}"))
}

impl Engine {
    pub fn new(on_event: std::rc::Rc<dyn Fn(Event)>) -> Engine {
        let stats = Arc::new(Stats::default());
        stats.reset();
        Engine {
            pipeline: None,
            _bus_watch: None,
            geo: Arc::new(Mutex::new(Geo {
                layout: Layout::React,
                lens: LensGeom::default(),
                camera_frame: None,
                screen_frame: None,
                cam_pad: None,
                scr_pad: None,
                scr_size: None,
                scr_size_now: None,
                format: "I420",
                crop: None,
                crop_now: None,
                pending_cam_box: None,
            })),
            stats,
            preview: None,
            mode: Mode::Preview,
            encoder: None,
            clap_audio: Arc::new(Mutex::new(Vec::new())),
            clap_motion: Arc::new(Mutex::new(Vec::new())),
            file_done: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            preview_on: std::cell::Cell::new(true),
            started: std::cell::Cell::new(None),
            on_event,
        }
    }

    pub fn shutdown(&mut self) {
        if let Some(p) = self.pipeline.take() {
            let _ = p.set_state(gst::State::Null);
            let (got, used) = (self.stats.screen_in.load(Ordering::Relaxed), self.stats.screen_kept.load(Ordering::Relaxed));
            if got > 0 && std::env::var_os("PHOSPHOR_REACT_STATS").is_some() {
                eprintln!("phosphor-react: screen pictures received {got}, used {used}");
            }
        }
        self._bus_watch = None;
        self.started.set(None);
        self.preview = None;
        let mut g = self.geo.lock().unwrap();
        g.cam_pad = None;
        g.scr_pad = None;
        g.scr_size = None;
        g.scr_size_now = None;
        g.crop = None;
        g.crop_now = None;
        g.pending_cam_box = None;
    }

    /// Ask a recording or test take to finish cleanly. EOS goes in only where
    /// the file is fed: before the encoder (so it drains its look-ahead) and
    /// into each audio track. Capture keeps running until shutdown, so every
    /// stream stops at the same moment. `take_file_done()` turns true once the
    /// muxer has written its index and handed EOS to the file.
    pub fn finish(&self) {
        self.end_streams(&["encq", "micq", "deskq"]);
    }

    /// EOS into these queues. Off the UI thread: an EOS waits its turn behind
    /// the buffer in flight, and a stalled branch would freeze the window.
    fn end_streams(&self, queues: &[&str]) {
        let Some(p) = &self.pipeline else { return };
        let pads: Vec<gst::Pad> =
            queues.iter().filter_map(|n| p.by_name(n).and_then(|q| q.static_pad("sink"))).collect();
        std::thread::spawn(move || {
            for pad in pads {
                pad.send_event(gst::event::Eos::new());
            }
        });
    }

    pub fn take_file_done(&self) -> bool {
        self.file_done.swap(false, Ordering::AcqRel)
    }

    pub fn set_layout(&self, l: Layout) {
        {
            let mut g = self.geo.lock().unwrap();
            g.layout = l;
            g.apply();
        }
        self.settle_camera_box();
    }

    pub fn set_lens(&self, lens: LensGeom) {
        {
            let mut g = self.geo.lock().unwrap();
            g.lens = lens;
            g.apply();
        }
        self.settle_camera_box();
    }

    /// The camera box normally moves when re-cropped frames arrive. On a busy
    /// machine that can lag, so never wait longer than ~200 ms.
    fn settle_camera_box(&self) {
        let geo = self.geo.clone();
        gst::glib::timeout_add_local_once(std::time::Duration::from_millis(200), move || {
            geo.lock().unwrap().camera_caps_arrived();
        });
    }

    /// A source died mid-take: blank its box instead of freezing its last
    /// frame, or end its sound track. pulsesrc reports the error but doesn't
    /// end its stream, and the file writer would go on waiting for that track.
    pub fn hide(&self, part: Part) {
        match part {
            Part::Mic => self.end_streams(&["micq"]),
            Part::Desktop => self.end_streams(&["deskq"]),
            _ => {}
        }
        let g = self.geo.lock().unwrap();
        let pad = match part {
            Part::Camera => &g.cam_pad,
            Part::Screen => &g.scr_pad,
            _ => &None,
        };
        if let Some(p) = pad {
            p.set_property("alpha", 0.0f64);
        }
    }

    pub fn set_mirror(&self, on: bool) {
        if let Some(f) = self.pipeline.as_ref().and_then(|p| p.by_name("camflip")) {
            f.set_property_from_str("video-direction", if on { "horiz" } else { "identity" });
        }
    }

    /// Remembered across restarts, so mini mode stays cheap while recording.
    pub fn set_preview_enabled(&self, on: bool) {
        self.preview_on.set(on);
        if let Some(v) = self.pipeline.as_ref().and_then(|p| p.by_name("pvalve")) {
            v.set_property("drop", !on);
        }
    }

    /// Latest preview frame as (width, height, stride, RGBA bytes).
    pub fn pull_preview(&self) -> Option<(i32, i32, usize, gst::glib::Bytes)> {
        let sink = self.preview.as_ref()?;
        let sample = sink.try_pull_sample(gst::ClockTime::ZERO)?;
        let info = gst_video::VideoInfo::from_caps(sample.caps()?).ok()?;
        let buf = sample.buffer()?;
        let map = buf.map_readable().ok()?;
        Some((
            info.width() as i32,
            info.height() as i32,
            info.stride()[0] as usize,
            gst::glib::Bytes::from(map.as_slice()),
        ))
    }

    pub fn clap_result(&self) -> Result<clap::ClapResult, clap::ClapError> {
        let a = self.clap_audio.lock().unwrap();
        let m = self.clap_motion.lock().unwrap();
        clap::analyse(&a, &m)
    }

    /// Play a finished file in the preview (test takes).
    pub fn play_file(&mut self, path: &Path) -> Result<(), String> {
        self.play_file_with(path, None)
    }

    /// `audio_sink`: None plays through the desktop's audio (playbin's
    /// default). The engine test passes a fakesink, so playback works on a
    /// machine with no sound server (CI).
    pub fn play_file_with(&mut self, path: &Path, audio_sink: Option<gst::Element>) -> Result<(), String> {
        self.shutdown();
        let uri = gst::glib::filename_to_uri(path, None).map_err(|e| e.to_string())?;
        let playbin = make("playbin", Some("player"))?;
        playbin.set_property("uri", uri.as_str());
        let vbin = gst::parse::bin_from_description(
            &format!(
                "videoconvert ! videoscale ! video/x-raw,format=RGBA,width={PREVIEW_W},height={PREVIEW_H},pixel-aspect-ratio=1/1 ! appsink name=psink max-buffers=2 drop=true wait-on-eos=false"
            ),
            true,
        )
        .map_err(|e| e.to_string())?;
        let sink = vbin
            .by_name("psink")
            .and_then(|e| e.downcast::<gst_app::AppSink>().ok())
            .ok_or("appsink missing")?;
        playbin.set_property("video-sink", &vbin);
        if let Some(a) = audio_sink {
            playbin.set_property("audio-sink", &a);
        }
        let pipeline = gst::Pipeline::with_name("playback");
        pipeline.add(&playbin).map_err(|e| e.to_string())?;
        self.watch_bus(&pipeline);
        self.preview = Some(sink);
        pipeline.set_state(gst::State::Playing).map_err(|e| e.to_string())?;
        self.pipeline = Some(pipeline);
        Ok(())
    }

    fn watch_bus(&mut self, pipeline: &gst::Pipeline) {
        let bus = pipeline.bus().expect("pipeline bus");
        // One failing element often reports two or three errors; pass on the
        // first per part.
        let seen = std::cell::RefCell::new(Vec::<Part>::new());
        let on_event = self.on_event.clone();
        let stats = self.stats.clone();
        let clap_audio = self.clap_audio.clone();
        let collect = matches!(self.mode, Mode::Test(_));
        let guard = bus
            .add_watch_local(move |_, msg| {
                use gst::MessageView;
                match msg.view() {
                    MessageView::Error(e) => {
                        let p = problem_from(e);
                        eprintln!("phosphor-react: {:?}: {} ({:?})", p.part, p.msg, e.debug());
                        if !seen.borrow().contains(&p.part) {
                            seen.borrow_mut().push(p.part);
                            on_event(Event::Error(p));
                        }
                    }
                    MessageView::Eos(_) => on_event(Event::Eos),
                    MessageView::Element(el) => {
                        if let Some(s) = el.structure() {
                            if s.name() == "level" {
                                handle_level(msg, s, &stats, &clap_audio, collect);
                            } else if s.name() == "missing-plugin" {
                                let what = s.get::<String>("name").unwrap_or_else(|_| "decoder".into());
                                on_event(Event::MissingPlugin(what));
                            }
                        }
                    }
                    _ => {}
                }
                gst::glib::ControlFlow::Continue
            })
            .expect("one bus watch per pipeline");
        self._bus_watch = Some(guard);
    }

    /// Build and start a pipeline for `mode`.
    pub fn start(&mut self, mode: Mode, plan: &Plan, screen: Option<&ScreenShare>) -> Result<(), Problem> {
        self.shutdown();
        self.stats.reset();
        self.file_done.store(false, Ordering::Release);
        self.mode = mode.clone();
        self.clap_audio.lock().unwrap().clear();
        self.clap_motion.lock().unwrap().clear();
        {
            let mut g = self.geo.lock().unwrap();
            g.layout = plan.layout;
            g.lens = plan.lens;
            g.camera_frame = None;
            g.screen_frame = screen.and_then(|s| s.size);
        }
        let pipeline = gst::Pipeline::with_name("react");
        // The PC's own clock keeps time. Left alone, GStreamer picks a source's
        // clock (usually the sound's), and when that source dies the clock
        // stops: canvas, picture and file all freeze with it (DECISIONS #34).
        pipeline.use_clock(Some(&gst::SystemClock::obtain()));
        match self.build(&pipeline, &mode, plan, screen) {
            Ok(()) => {}
            Err(e) => {
                let _ = pipeline.set_state(gst::State::Null);
                self.shutdown();
                return Err(e);
            }
        }
        self.geo.lock().unwrap().apply();
        if pipeline.set_state(gst::State::Playing).is_err() {
            // Ask the bus who refused, so the caller can say it (and preview can
            // go on without that source).
            let found = pipeline
                .bus()
                .and_then(|b| b.pop_filtered(&[gst::MessageType::Error]))
                .and_then(|m| match m.view() {
                    gst::MessageView::Error(e) => Some(problem_from(e)),
                    _ => None,
                });
            let _ = pipeline.set_state(gst::State::Null);
            self.shutdown();
            return Err(found.unwrap_or_else(|| "Couldn't start capture.".into()));
        }
        self.watch_bus(&pipeline);
        self.pipeline = Some(pipeline);
        self.started.set(Some(std::time::Instant::now()));
        Ok(())
    }

    /// How long the capture pipeline has been running (zero when it isn't).
    pub fn running_for(&self) -> std::time::Duration {
        match (&self.pipeline, self.started.get()) {
            (Some(_), Some(t)) if self.preview.is_some() => t.elapsed(),
            _ => std::time::Duration::ZERO,
        }
    }

    fn build(&mut self, p: &gst::Pipeline, mode: &Mode, plan: &Plan, screen: Option<&ScreenShare>) -> Result<(), Problem> {
        let fps = plan.fps;
        // The canvas is made in the format the encoder takes, so nothing has to
        // convert 1080p pictures between the two (DECISIONS.md #36).
        let chosen = encoders::resolve(plan.codec, &plan.encoder);
        let format = chosen.map_or("I420", |c| c.info.format);
        self.geo.lock().unwrap().format = format;
        let raw_canvas = format!(
            "video/x-raw,format={format},width={CANVAS_W},height={CANVAS_H},framerate={fps}/1,pixel-aspect-ratio=1/1,colorimetry={COLOURS}"
        );

        // --- canvas: a live dark background keeps time even with no sources.
        let bg = make("videotestsrc", Some("background"))?;
        bg.set_property("is-live", true);
        bg.set_property_from_str("pattern", "solid-color");
        bg.set_property("foreground-color", 0xff0b0d10u32);
        let bgcaps = caps(&raw_canvas);
        let comp = make("compositor", Some("comp"))?;
        comp.set_property_from_str("background", "black");
        // Slack for slow sources (MJPEG decode, capture cards). With none, a
        // frame that is one frame late is thrown away and the camera freezes.
        // Timestamps are untouched, so A/V sync in the file doesn't change.
        comp.set_property("latency", SLACK_NS);
        let outcaps = caps(&raw_canvas);
        let vconv = make("videoconvert", None)?;
        set_if(&vconv, "n-threads", 4u32);
        let vtee = make("tee", Some("vtee"))?;
        p.add_many([&bg, &bgcaps, &comp, &outcaps, &vconv, &vtee]).map_err(|e| e.to_string())?;
        link(&[&bg, &bgcaps])?;
        let bgpad = canvas_pad(&comp)?;
        bgpad.set_property("zorder", 0u32);
        bgcaps.static_pad("src").unwrap().link(&bgpad).map_err(|e| e.to_string())?;
        link(&[&comp, &outcaps, &vconv, &vtee])?;

        // Stay in step with the clock. Nothing downstream is synchronised, so on
        // a PC that can't keep up the compositor would fall further and further
        // behind: the picture covers less time than the sound, and Stop cuts off
        // the rest. Report lateness as a video sink would (QoS), and it skips
        // frames instead. Skipped frames are counted as dropped.
        let weak = comp.downgrade();
        let stats = self.stats.clone();
        let frame_ns = 1_000_000_000 / fps.max(1) as i64;
        let counting = *mode != Mode::Preview;
        let last = Mutex::new(None::<i64>);
        comp.static_pad("src").unwrap().add_probe(gst::PadProbeType::BUFFER, move |pad, info| {
            let Some(comp) = weak.upgrade() else { return gst::PadProbeReturn::Ok };
            let (Some(pts), Some(now)) = (info.buffer().and_then(|b| b.pts()), comp.current_running_time()) else {
                return gst::PadProbeReturn::Ok;
            };
            let t = pts.nseconds() as i64;
            if let Some(prev) = last.lock().unwrap().replace(t).filter(|_| counting) {
                let skipped = (t - prev + frame_ns / 2) / frame_ns - 1;
                if skipped > 0 {
                    stats.dropped_frames.fetch_add(skipped as u64, Ordering::Relaxed);
                }
            }
            // GStreamer rejects "earlier than the timestamp itself".
            let late = (now.nseconds() as i64 - t - LATE_NS).max(-t);
            let kind = if late > 0 { gst::QOSType::Underflow } else { gst::QOSType::Overflow };
            pad.send_event(gst::event::Qos::new(kind, if late > 0 { 2.0 } else { 1.0 }, late, pts));
            gst::PadProbeReturn::Ok
        });

        // --- preview
        let pq = leaky_queue(None, 2)?;
        let valve = make("valve", Some("pvalve"))?;
        valve.set_property("drop", !self.preview_on.get());
        let pscale = make("videoscale", None)?;
        let pconv = make("videoconvert", None)?;
        let pcaps = caps(&format!(
            "video/x-raw,format=RGBA,width={PREVIEW_W},height={PREVIEW_H},pixel-aspect-ratio=1/1"
        ));
        let psink = gst_app::AppSink::builder()
            .name("psink")
            .max_buffers(1)
            .drop(true)
            .sync(false)
            .wait_on_eos(false) // never hold up a recording's EOS
            .async_(false) // see the file sink
            .build();
        p.add_many([&pq, &valve, &pscale, &pconv, &pcaps, psink.upcast_ref()]).map_err(|e| e.to_string())?;
        link(&[&vtee, &pq, &valve, &pscale, &pconv, &pcaps, psink.upcast_ref()])?;
        self.preview = Some(psink);

        // --- camera / capture card
        if let Some(path) = &plan.camera_path {
            self.build_camera(p, &comp, path, plan, matches!(mode, Mode::Test(_)))?;
        }

        // --- screen or window from the portal
        if let Some(sc) = screen {
            let src = make("pipewiresrc", Some("screensrc"))?;
            src.set_property("fd", sc.fd());
            src.set_property("path", sc.node_id.to_string());
            // A still screen sends nothing; repeat the last picture so a static
            // slide doesn't stall the stream.
            set_if(&src, "keepalive-time", 500i32);
            // PipeWire 1.4's own time stamps can stick (every picture "at
            // 42 ms"), and the canvas then shows the first picture for ever.
            // Each picture gets the recording's time when it arrives.
            src.static_pad("src").unwrap().add_probe(gst::PadProbeType::BUFFER, |pad, info| {
                let now = pad.parent_element().and_then(|e| e.current_running_time());
                if let (Some(gst::PadProbeData::Buffer(b)), Some(now)) = (&mut info.data, now) {
                    let b = b.make_mut();
                    b.set_pts(now);
                    b.set_dts(gst::ClockTime::NONE);
                }
                gst::PadProbeReturn::Ok
            });
            p.add(&src).map_err(|e| e.to_string())?;
            self.build_screen(p, &comp, &src, fps)?;
        } else if fake_sources() {
            // A 1440p desktop on a 60 Hz panel, through the same chain.
            let src = gst::parse::bin_from_description_with_name(
                "videotestsrc is-live=true pattern=ball ! video/x-raw,format=BGRx,width=2560,height=1440,framerate=60/1 ! identity name=screenfail",
                true,
                "screensrc",
            )
            .map_err(|e| e.to_string())?;
            if let (Some(f), Some(n)) = (src.by_name("screenfail"), fake_failure_after("screen")) {
                f.set_property("error-after", n);
            }
            p.add(&src).map_err(|e| e.to_string())?;
            self.build_screen(p, &comp, src.upcast_ref(), fps)?;
        }

        // --- audio
        let mut audio_tails: Vec<(gst::Element, bool)> = Vec::new(); // (queue, is_mic)
        let interval: u64 = if matches!(mode, Mode::Test(_)) { 10_000_000 } else { 50_000_000 };
        if let Some(mic) = &plan.mic {
            audio_tails.push((self.audio_chain(p, mic, "mic", interval)?, true));
        }
        if plan.desktop_audio {
            audio_tails.push((self.audio_chain(p, "@DEFAULT_MONITOR@", "desk", interval)?, false));
        }

        match mode {
            Mode::Preview => {
                for (q, _) in &audio_tails {
                    let sink = make("fakesink", None)?;
                    sink.set_property("sync", false);
                    sink.set_property("async", false);
                    p.add(&sink).map_err(|e| e.to_string())?;
                    link(&[q, &sink])?;
                }
                self.encoder = encoders::resolve(plan.codec, &plan.encoder).map(|c| c.info);
            }
            Mode::Record(path) | Mode::Test(path) => {
                let mux = make("matroskamux", Some("mux"))?;
                let fsink = make("filesink", Some("filesink"))?;
                // No sink waits for a first buffer before the pipeline counts as
                // running. With that handshake, the preview waited for the file,
                // the file for the encoder's first output, the encoder for the
                // canvas; a layout switch in that window made the canvas wait
                // for the preview, and the recording froze for good.
                fsink.set_property("async", false);
                fsink.set_property("location", path.to_string_lossy().to_string());
                p.add_many([&mux, &fsink]).map_err(|e| e.to_string())?;
                link(&[&mux, &fsink])?;
                let done = self.file_done.clone();
                fsink.static_pad("sink").unwrap().add_probe(gst::PadProbeType::EVENT_DOWNSTREAM, move |_, info| {
                    if let Some(gst::PadProbeData::Event(ev)) = &info.data {
                        if ev.type_() == gst::EventType::Eos {
                            done.store(true, Ordering::Release);
                        }
                    }
                    gst::PadProbeReturn::Ok
                });
                self.build_encoder(p, &vtee, &mux, plan)?;

                // A/V offset: positive delays the mic, negative the camera.
                let off_ns = plan.av_offset_ms * 1_000_000;
                for (q, is_mic) in &audio_tails {
                    if *is_mic && off_ns > 0 {
                        q.static_pad("src").unwrap().set_offset(off_ns);
                    }
                }
                if off_ns < 0 {
                    if let Some(cq) = p.by_name("camq") {
                        cq.static_pad("src").unwrap().set_offset(-off_ns);
                    }
                }
                let pcm = "audio/x-raw,format=S24LE,rate=48000,channels=2";
                if plan.separate_tracks || audio_tails.len() <= 1 {
                    for (q, _) in &audio_tails {
                        let conv = make("audioconvert", None)?;
                        let c = caps(pcm);
                        p.add_many([&conv, &c]).map_err(|e| e.to_string())?;
                        link(&[q, &conv, &c, &mux])?;
                    }
                } else {
                    let amix = make("audiomixer", Some("amix"))?;
                    amix.set_property("latency", SLACK_NS);
                    let conv = make("audioconvert", None)?;
                    let c = caps(pcm);
                    p.add_many([&amix, &conv, &c]).map_err(|e| e.to_string())?;
                    for (q, _) in &audio_tails {
                        link(&[q, &amix])?;
                    }
                    link(&[&amix, &conv, &c, &mux])?;
                }
            }
        }
        Ok(())
    }

    fn build_camera(&mut self, p: &gst::Pipeline, comp: &gst::Element, path: &str, plan: &Plan, collect_motion: bool) -> Result<(), String> {
        let src = if fake_sources() {
            let s = make("videotestsrc", Some("camsrc"))?;
            s.set_property("is-live", true);
            s.set_property_from_str("pattern", "smpte");
            s
        } else {
            let s = make("v4l2src", Some("camsrc"))?;
            s.set_property("device", path);
            s
        };
        // Normally one exact mode, chosen from what the driver lists. Without a
        // list: 1080p, raw before MJPEG, then anything.
        let mode = plan.camera_mode.as_ref().filter(|_| !fake_sources());
        let ccaps = caps(&mode.map(|m| m.caps_string()).unwrap_or_else(|| {
            "video/x-raw,width=1920,height=1080; image/jpeg,width=1920,height=1080; video/x-raw; image/jpeg".into()
        }));
        // A known format needs no guessing: raw passes through, MJPEG gets the
        // plain CPU decoder, whose output every later element accepts.
        let dec = match mode {
            Some(m) if m.mjpeg => make("jpegdec", Some("camdec"))?,
            Some(_) => make("identity", Some("camdec"))?,
            None => match fake_failure("cam")? {
                Some(f) => f,
                None => make("decodebin", Some("camdec"))?,
            },
        };
        let cconv = make("videoconvert", Some("camconv"))?;
        set_if(&cconv, "n-threads", 2u32);
        let flip = make("videoflip", Some("camflip"))?;
        flip.set_property_from_str("video-direction", if plan.mirror { "horiz" } else { "identity" });
        // videobox, not videocrop: videocrop may only attach a crop meta that the
        // compositor ignores; videobox always crops the pixels.
        let crop = make("videobox", Some("camcrop"))?;
        // A delayed camera (negative A/V offset) waits here, so make room for it.
        let held = (-plan.av_offset_ms).max(0) * plan.fps as i64 / 1000;
        let cq = leaky_queue(Some("camq"), 4 + held as u32)?;
        p.add_many([&src, &ccaps, &dec, &cconv, &flip, &crop, &cq]).map_err(|e| e.to_string())?;
        link(&[&src, &ccaps, &dec])?;
        if dec.static_pad("src").is_some() {
            link(&[&dec, &cconv])?;
        } else {
            let conv_sink = cconv.static_pad("sink").unwrap();
            dec.connect_pad_added(move |_, pad| {
                let is_video = pad
                    .current_caps()
                    .and_then(|c| c.structure(0).map(|s| s.name().starts_with("video/")))
                    .unwrap_or(true);
                if is_video && !conv_sink.is_linked() {
                    let _ = pad.link(&conv_sink);
                }
            });
        }
        if collect_motion {
            let tee = make("tee", None)?;
            p.add(&tee).map_err(|e| e.to_string())?;
            link(&[&cconv, &flip, &crop, &tee, &cq])?;
            self.motion_branch(p, &tee)?;
        } else {
            link(&[&cconv, &flip, &crop, &cq])?;
        }
        let pad = canvas_pad(comp)?;
        cq.static_pad("src").unwrap().link(&pad).map_err(|e| e.to_string())?;

        // Learn the camera's frame size, then crop for the current layout.
        let geo = self.geo.clone();
        cconv.static_pad("src").unwrap().add_probe(gst::PadProbeType::EVENT_DOWNSTREAM, move |_, info| {
            if let Some(gst::PadProbeData::Event(ev)) = &info.data {
                if let gst::EventView::Caps(c) = ev.view() {
                    if let Ok(vi) = gst_video::VideoInfo::from_caps(c.caps()) {
                        let mut g = geo.lock().unwrap();
                        g.camera_frame = Some((vi.width() as i32, vi.height() as i32));
                        g.apply();
                    }
                }
            }
            gst::PadProbeReturn::Ok
        });
        let geo = self.geo.clone();
        cq.static_pad("src").unwrap().add_probe(gst::PadProbeType::EVENT_DOWNSTREAM, move |_, info| {
            if let Some(gst::PadProbeData::Event(ev)) = &info.data {
                if ev.type_() == gst::EventType::Caps {
                    geo.lock().unwrap().camera_caps_arrived();
                }
            }
            gst::PadProbeReturn::Ok
        });
        let stats = self.stats.clone();
        cq.static_pad("sink").unwrap().add_probe(gst::PadProbeType::BUFFER, move |_, _| {
            stats.last_camera_ms.store(now_ms(), Ordering::Relaxed);
            gst::PadProbeReturn::Ok
        });
        let mut g = self.geo.lock().unwrap();
        g.cam_pad = Some(pad);
        g.crop = Some(crop);
        Ok(())
    }

    /// From the shared screen or window (`src`, already in the pipeline) to the canvas.
    ///
    /// ```text
    /// pipewiresrc ─ raw video ─ 1:1 pixels ─ at most `fps` ─ convert+scale ─ size ─ queue ─ canvas
    /// ```
    fn build_screen(&mut self, p: &gst::Pipeline, comp: &gst::Element, src: &gst::Element, fps: i32) -> Result<(), String> {
        // Says "ordinary pictures, please". Without it the source is asked for
        // nothing in particular, offers the desktop no format at all, and the
        // desktop answers "target not found".
        // (Asking the desktop itself for fewer pictures, with a max-framerate,
        // made GNOME 49 send about two a second. The limit is ours, below.)
        let wish = caps("video/x-raw");
        // PipeWire can hand on a pixel shape of 0/0, which nothing after it can
        // calculate with.
        let square = make("capssetter", Some("screensquare"))?;
        square.set_property("caps", "video/x-raw,pixel-aspect-ratio=1/1".parse::<gst::Caps>().map_err(|e| e.to_string())?);
        // Every layout switch changes the size we scale to, and that asks
        // everything before it to agree on a format again. Asked in the middle
        // of a stream, PipeWire's source starts over with the desktop and, now
        // and then, never gets another picture. It has agreed already, so the
        // question stops here.
        wish.static_pad("sink").unwrap().add_probe(gst::PadProbeType::EVENT_UPSTREAM, |_, info| match &info.data {
            Some(gst::PadProbeData::Event(e)) if e.type_() == gst::EventType::Reconfigure => gst::PadProbeReturn::Drop,
            _ => gst::PadProbeReturn::Ok,
        });
        let stats = self.stats.clone();
        wish.static_pad("sink").unwrap().add_probe(gst::PadProbeType::BUFFER, move |_, _| {
            stats.last_screen_ms.store(now_ms(), Ordering::Relaxed);
            stats.screen_in.fetch_add(1, Ordering::Relaxed);
            gst::PadProbeReturn::Ok
        });
        // A 165 Hz laptop panel sends 165 full-size pictures a second. Keep
        // only as many as the recording has, before any of them is converted.
        let rate = make("videorate", Some("screenrate"))?;
        rate.set_property("drop-only", true);
        rate.set_property("max-rate", fps);
        set_if(&rate, "skip-to-first", true);
        let conv = match gst::ElementFactory::find("videoconvertscale") {
            Some(_) => make("videoconvertscale", Some("screenconv"))?,
            None => {
                // Older GStreamer: two steps.
                gst::parse::bin_from_description_with_name("videoconvert ! videoscale", true, "screenconv")
                    .map_err(|e| e.to_string())?
                    .upcast()
            }
        };
        set_if(&conv, "n-threads", 4u32);
        let size = make("capsfilter", Some("screensize"))?;
        let sq = leaky_queue(Some("screenq"), 3)?;
        p.add_many([&wish, &square, &rate, &conv, &size, &sq]).map_err(|e| e.to_string())?;
        link(&[src, &wish, &square, &rate, &conv, &size, &sq])?;
        let pad = canvas_pad(comp)?;
        sq.static_pad("src").unwrap().link(&pad).map_err(|e| e.to_string())?;
        let stats = self.stats.clone();
        rate.static_pad("src").unwrap().add_probe(gst::PadProbeType::BUFFER, move |_, _| {
            stats.screen_kept.fetch_add(1, Ordering::Relaxed);
            gst::PadProbeReturn::Ok
        });
        // Learn the shared picture's real size, then fit it into the layout.
        // It changes when a shared window is resized.
        let geo = self.geo.clone();
        conv.static_pad("sink").unwrap().add_probe(gst::PadProbeType::EVENT_DOWNSTREAM, move |_, info| {
            if let Some(gst::PadProbeData::Event(ev)) = &info.data {
                if let gst::EventView::Caps(c) = ev.view() {
                    if let Ok(vi) = gst_video::VideoInfo::from_caps(c.caps()) {
                        let mut g = geo.lock().unwrap();
                        g.screen_frame = Some((vi.width() as i32, vi.height() as i32));
                        g.apply();
                    }
                }
            }
            gst::PadProbeReturn::Ok
        });
        let mut g = self.geo.lock().unwrap();
        g.scr_pad = Some(pad);
        g.scr_size = Some(size);
        g.scr_size_now = None;
        Ok(())
    }

    /// Tiny greyscale copies of the camera for clap detection (test takes only).
    fn motion_branch(&self, p: &gst::Pipeline, tee: &gst::Element) -> Result<(), String> {
        let q = leaky_queue(None, 4)?;
        let scale = make("videoscale", None)?;
        let conv = make("videoconvert", None)?;
        let c = caps("video/x-raw,format=GRAY8,width=64,height=36");
        let sink = gst_app::AppSink::builder().sync(false).max_buffers(8).drop(false).wait_on_eos(false).async_(false).build();
        p.add_many([&q, &scale, &conv, &c, sink.upcast_ref()]).map_err(|e| e.to_string())?;
        link(&[tee, &q, &scale, &conv, &c, sink.upcast_ref()])?;
        let motion = self.clap_motion.clone();
        let mut prev: Option<Vec<u8>> = None;
        sink.set_callbacks(
            gst_app::AppSinkCallbacks::builder()
                .new_sample(move |s| {
                    let sample = s.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    if let Some(buf) = sample.buffer() {
                        if let (Some(pts), Ok(map)) = (buf.pts(), buf.map_readable()) {
                            let cur = map.as_slice().to_vec();
                            if let Some(pv) = &prev {
                                let energy = clap::frame_energy(pv, &cur);
                                motion.lock().unwrap().push(MotionPoint { t_ns: pts.nseconds(), energy });
                            }
                            prev = Some(cur);
                        }
                    }
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );
        Ok(())
    }

    fn audio_chain(&self, p: &gst::Pipeline, device: &str, tag: &str, interval_ns: u64) -> Result<gst::Element, String> {
        let src = if fake_sources() {
            let s = make("audiotestsrc", Some(&format!("{tag}src")))?;
            s.set_property("is-live", true);
            s.set_property("volume", 0.2f64);
            s
        } else {
            devices::audio_source(device, &format!("{tag}src"))?
        };
        let conv = match fake_failure(tag)? {
            Some(f) => f,
            None => make("audioconvert", None)?,
        };
        let res = make("audioresample", None)?;
        let c = caps("audio/x-raw,rate=48000,channels=2");
        let level = make("level", Some(&format!("{tag}level")))?;
        level.set_property("interval", interval_ns);
        level.set_property("post-messages", true);
        let q = make("queue", Some(&format!("{tag}q")))?;
        // Must outlast the encoder's look-ahead (SVT-AV1 holds back over two
        // seconds): the muxer waits for video, and if this fills up the mic
        // stalls and sound is lost. The default 200-buffer cap is ~2 s.
        q.set_property("max-size-buffers", 0u32);
        q.set_property("max-size-bytes", 0u32);
        q.set_property("max-size-time", 30_000_000_000u64);
        p.add_many([&src, &conv, &res, &c, &level, &q]).map_err(|e| e.to_string())?;
        link(&[&src, &conv, &res, &c, &level, &q])?;
        Ok(q)
    }

    fn build_encoder(&mut self, p: &gst::Pipeline, vtee: &gst::Element, mux: &gst::Element, plan: &Plan) -> Result<(), String> {
        let info = encoders::resolve(plan.codec, &plan.encoder)
            .ok_or("This PC has no video encoder at all. See Recording hardware in the menu.")?
            .info;
        let kbps = plan.quality.kbps(info.codec, plan.fps);
        let enc = encoders::make(&info, kbps, plan.fps)?;
        // Leaky: if the encoder can't keep up, frames are dropped (and
        // counted) rather than stalling the capture.
        let q = make("queue", Some("encq"))?;
        q.set_property_from_str("leaky", "downstream");
        q.set_property("max-size-buffers", 0u32);
        q.set_property("max-size-bytes", 0u32);
        q.set_property("max-size-time", 1_000_000_000u64);
        let conv = make("videoconvert", None)?;
        set_if(&conv, "n-threads", 4u32);
        let c = caps(&format!("video/x-raw,format={}", info.format));
        p.add_many([&q, &conv, &c, &enc]).map_err(|e| e.to_string())?;
        link(&[vtee, &q, &conv, &c, &enc])?;
        match info.codec.parser() {
            Some(f) => {
                let parse = make(f, None)?;
                p.add(&parse).map_err(|e| e.to_string())?;
                link(&[&enc, &parse, mux])?;
            }
            None => link(&[&enc, mux])?,
        }
        let stats = self.stats.clone();
        q.connect("overrun", false, move |_| {
            stats.dropped_frames.fetch_add(1, Ordering::Relaxed);
            None
        });
        let stats = self.stats.clone();
        enc.static_pad("sink").unwrap().add_probe(gst::PadProbeType::BUFFER, move |_, info| {
            if let Some(pts) = info.buffer().and_then(|b| b.pts()) {
                stats.video_ms.store(pts.mseconds(), Ordering::Relaxed);
            }
            gst::PadProbeReturn::Ok
        });
        let stats = self.stats.clone();
        enc.static_pad("src").unwrap().add_probe(gst::PadProbeType::BUFFER, move |_, _| {
            stats.encoded_frames.fetch_add(1, Ordering::Relaxed);
            gst::PadProbeReturn::Ok
        });
        self.encoder = Some(info);
        Ok(())
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn handle_level(
    msg: &gst::Message,
    s: &gst::StructureRef,
    stats: &Stats,
    clap_audio: &Mutex<Vec<AudioPoint>>,
    collect: bool,
) {
    let Some(src) = msg.src().map(|s| s.name().to_string()) else { return };
    let peak = s
        .get::<gst::glib::ValueArray>("peak")
        .ok()
        .map(|arr| arr.iter().filter_map(|v| v.get::<f64>().ok()).fold(-90.0f64, f64::max))
        .unwrap_or(-90.0)
        .max(-90.0);
    if src == "miclevel" {
        // The mic only: mastered music sits at full scale all the time.
        if peak >= -1.0 {
            stats.last_clip_ms.store(now_ms(), Ordering::Relaxed);
        }
        stats.mic_peak.store(peak.to_bits(), Ordering::Relaxed);
        if collect {
            if let Ok(rt) = s.get::<gst::ClockTime>("running-time") {
                clap_audio.lock().unwrap().push(AudioPoint { t_ns: rt.nseconds(), peak_db: peak });
            }
        }
    } else if src == "desklevel" {
        stats.desk_peak.store(peak.to_bits(), Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::Part;

    #[test]
    fn problems_are_blamed_on_the_right_part() {
        for (path, part) in [
            ("/GstPipeline:react/GstV4l2Src:camsrc", Part::Camera),
            ("/GstPipeline:react/GstDecodeBin:camdec/GstJpegDec:jpegdec0", Part::Camera),
            ("/GstPipeline:react/GstPipeWireSrc:screensrc", Part::Screen),
            ("/GstPipeline:react/GstPulseSrc:micsrc", Part::Mic),
            ("/GstPipeline:react/GstPulseSrc:desksrc", Part::Desktop),
            ("/GstPipeline:react/GstNvH264Enc:venc", Part::Encoder),
            ("/GstPipeline:react/GstFileSink:filesink", Part::Core),
            ("/GstPipeline:react/GstMatroskaMux:mux", Part::Core),
        ] {
            assert_eq!(Part::of(path), part, "{path}");
        }
    }
}
