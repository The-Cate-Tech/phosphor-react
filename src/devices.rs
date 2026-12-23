// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Dennis Walter Godowsky
//! Cameras, capture cards and microphones, from GStreamer's device monitor.
//! The monitor keeps running so USB devices appear and disappear live.

use gst::prelude::*;

/// Phosphor Mic's PipeWire node (phosphor-mic/src/engine.rs OUTPUT_NODE_NAME).
pub const PHOSPHOR_MIC_NODE: &str = "phosphor_mic";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Camera {
    pub label: String,
    /// /dev/videoN
    pub path: String,
    /// Every mode the driver offers, for `best_mode`.
    pub caps: Option<gst::Caps>,
}

/// One exact capture mode.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CamMode {
    pub mjpeg: bool,
    pub w: i32,
    pub h: i32,
    pub fps: gst::Fraction,
}

impl CamMode {
    /// "1920×1080 · 60 fps", for showing what signal is coming in.
    pub fn describe(&self) -> String {
        let fps = self.fps.numer() as f64 / self.fps.denom().max(1) as f64;
        format!("{}×{} · {:.0} fps{}", self.w, self.h, fps, if self.mjpeg { " · MJPEG" } else { "" })
    }

    pub fn caps_string(&self) -> String {
        format!(
            "{},width={},height={},framerate={}/{}",
            if self.mjpeg { "image/jpeg" } else { "video/x-raw" },
            self.w,
            self.h,
            self.fps.numer(),
            self.fps.denom()
        )
    }
}

/// Values of an int field: a number, a list, or a range (sampled at the sizes
/// we care about).
fn ints(s: &gst::StructureRef, key: &str, wanted: &[i32]) -> Vec<i32> {
    if let Ok(v) = s.get::<i32>(key) {
        return vec![v];
    }
    if let Ok(l) = s.get::<gst::List>(key) {
        return l.iter().filter_map(|v| v.get::<i32>().ok()).collect();
    }
    if let Ok(r) = s.get::<gst::IntRange<i32>>(key) {
        return wanted.iter().copied().filter(|v| (r.min()..=r.max()).contains(v)).collect();
    }
    Vec::new()
}

/// The highest frame rate a structure offers that isn't above `want` (or, if
/// all are above, the lowest).
fn rate(s: &gst::StructureRef, want: f64) -> Option<gst::Fraction> {
    let f = |x: &gst::Fraction| x.numer() as f64 / x.denom().max(1) as f64;
    let all: Vec<gst::Fraction> = if let Ok(v) = s.get::<gst::Fraction>("framerate") {
        vec![v]
    } else if let Ok(l) = s.get::<gst::List>("framerate") {
        l.iter().filter_map(|v| v.get::<gst::Fraction>().ok()).collect()
    } else if let Ok(r) = s.get::<gst::FractionRange>("framerate") {
        let w = gst::Fraction::new(want as i32, 1);
        vec![if f(&r.min()) <= want && want <= f(&r.max()) { w } else { r.max() }]
    } else {
        return None;
    };
    let below = all.iter().filter(|x| f(x) <= want + 0.5 && f(x) > 0.0);
    below
        .max_by(|a, b| f(a).total_cmp(&f(b)))
        .or_else(|| all.iter().filter(|x| f(x) > 0.0).min_by(|a, b| f(a).total_cmp(&f(b))))
        .copied()
}

/// Pick the mode to open a camera in. Motion comes first: many USB webcams list
/// raw 1080p at 5 fps next to MJPEG 1080p at 30, so "prefer raw" alone gives a
/// slideshow. Then 1080p, then the frame rate, then raw over MJPEG.
pub fn best_mode(caps: &gst::CapsRef, want_fps: i32) -> Option<CamMode> {
    let mut best: Option<((bool, i32, i32, bool), CamMode)> = None;
    for s in caps.iter() {
        let mjpeg = match s.name().as_str() {
            "video/x-raw" => false,
            "image/jpeg" => true,
            _ => continue,
        };
        if s.get::<&str>("interlace-mode").is_ok_and(|m| m != "progressive") {
            continue;
        }
        let ws = ints(s, "width", &[1920, 1280, 640]);
        let hs = ints(s, "height", &[1080, 720, 480]);
        let Some(fps) = rate(s, want_fps as f64) else { continue };
        for &w in &ws {
            for &h in &hs {
                // Lists of sizes multiply out; keep only sensible shapes.
                if ws.len() * hs.len() > 1 && w * 3 < h * 4 {
                    continue;
                }
                let size = match (w, h) {
                    (1920, 1080) => 5,
                    _ if h > 1080 => 3,
                    _ if h == 1080 => 4,
                    _ if h >= 720 => 2,
                    _ if h >= 480 => 1,
                    _ => 0,
                };
                let r = fps.numer() as f64 / fps.denom().max(1) as f64;
                let score = (r >= 23.0, size, r.round() as i32, !mjpeg);
                if best.as_ref().is_none_or(|(b, _)| score > *b) {
                    best = Some((score, CamMode { mjpeg, w, h, fps }));
                }
            }
        }
    }
    best.map(|(_, m)| m)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mic {
    pub label: String,
    /// PipeWire node.name / PulseAudio source name
    pub name: String,
}

impl Mic {
    pub fn is_phosphor(&self) -> bool {
        self.name == PHOSPHOR_MIC_NODE
    }
}

pub fn monitor() -> gst::DeviceMonitor {
    let m = gst::DeviceMonitor::new();
    m.add_filter(Some("Video/Source"), None);
    m.add_filter(Some("Audio/Source"), None);
    m
}

fn prop(s: &gst::StructureRef, key: &str) -> Option<String> {
    s.get::<String>(key).ok().or_else(|| s.get::<&str>(key).ok().map(str::to_string))
}

pub fn cameras(m: &gst::DeviceMonitor) -> Vec<Camera> {
    let mut out: Vec<Camera> = Vec::new();
    for d in m.devices() {
        if !d.has_classes("Video/Source") {
            continue;
        }
        let Some(props) = d.properties() else { continue };
        let path = prop(&props, "device.path")
            .or_else(|| prop(&props, "api.v4l2.path"))
            .or_else(|| prop(&props, "object.path").filter(|p| p.starts_with("/dev/video")));
        let Some(path) = path else { continue };
        if !path.starts_with("/dev/video") || out.iter().any(|c| c.path == path) {
            continue;
        }
        // Capture cards and webcams register extra nodes (metadata, radio)
        // that can't give a picture; leave those out of the list.
        let caps = d.caps();
        let has_video = |c: &gst::Caps| c.iter().any(|s| matches!(s.name().as_str(), "video/x-raw" | "image/jpeg"));
        if caps.as_ref().is_some_and(|c| !c.is_any() && !has_video(c)) {
            continue;
        }
        out.push(Camera { label: d.display_name().to_string(), path, caps });
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

pub fn mics(m: &gst::DeviceMonitor) -> Vec<Mic> {
    let mut out: Vec<Mic> = Vec::new();
    for d in m.devices() {
        if !d.has_classes("Audio/Source") {
            continue;
        }
        let props = d.properties();
        let is_monitor = props
            .as_ref()
            .and_then(|p| prop(p, "device.class"))
            .map(|c| c == "monitor")
            .unwrap_or(false);
        if is_monitor {
            continue;
        }
        let name = props
            .as_ref()
            .and_then(|p| prop(p, "node.name"))
            .or_else(|| {
                d.find_property("internal-name").and_then(|_| d.property::<Option<String>>("internal-name"))
            });
        let Some(name) = name else { continue };
        if name.ends_with(".monitor") || out.iter().any(|x| x.name == name) {
            continue;
        }
        let label = if name == PHOSPHOR_MIC_NODE {
            "Phosphor Mic (cleaned)".to_string()
        } else {
            d.display_name().to_string()
        };
        out.push(Mic { label, name });
    }
    // Phosphor Mic first: it's the default when it's running.
    out.sort_by_key(|m| (!m.is_phosphor(), m.label.clone()));
    out
}

/// A source element for a mic or the desktop's sound ("@DEFAULT_MONITOR@").
/// pulsesrc talks to pipewire-pulse, which EL10 runs by default; pipewiresrc
/// is the fallback.
pub fn audio_source(name: &str, elem_name: &str) -> Result<gst::Element, String> {
    if gst::ElementFactory::find("pulsesrc").is_some() {
        return gst::ElementFactory::make("pulsesrc")
            .name(elem_name)
            .property("device", name)
            .property("do-timestamp", true)
            .build()
            .map_err(|e| e.to_string());
    }
    let e = gst::ElementFactory::make("pipewiresrc")
        .name(elem_name)
        .property("do-timestamp", true)
        .build()
        .map_err(|e| e.to_string())?;
    if name == "@DEFAULT_MONITOR@" {
        let s = gst::Structure::builder("props").field("stream.capture.sink", true).build();
        e.set_property("stream-properties", &s);
    } else if e.find_property("target-object").is_some() {
        e.set_property("target-object", name);
    }
    Ok(e)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(c: &str, fps: i32) -> CamMode {
        gst::init().unwrap();
        best_mode(&c.parse::<gst::Caps>().unwrap(), fps).unwrap()
    }

    #[test]
    fn webcam_with_slow_raw_1080p_uses_mjpeg() {
        let c = "video/x-raw,format=YUY2,width=1920,height=1080,framerate=5/1; \
                 video/x-raw,format=YUY2,width=640,height=480,framerate={(fraction)30/1,(fraction)15/1}; \
                 image/jpeg,width=1920,height=1080,framerate={(fraction)30/1,(fraction)24/1}";
        let m = mode(c, 30);
        assert!(m.mjpeg && m.h == 1080, "{m:?}");
        assert_eq!(m.fps, gst::Fraction::new(30, 1));
    }

    #[test]
    fn capture_card_prefers_raw_and_the_chosen_rate() {
        let c = "video/x-raw,format=NV12,width=1920,height=1080,framerate={(fraction)60/1,(fraction)30/1}; \
                 image/jpeg,width=1920,height=1080,framerate={(fraction)60/1,(fraction)30/1}; \
                 video/x-raw,format=NV12,width=3840,height=2160,framerate=30/1";
        let m = mode(c, 60);
        assert_eq!((m.mjpeg, m.w, m.fps), (false, 1920, gst::Fraction::new(60, 1)));
        assert_eq!(mode(c, 30).fps, gst::Fraction::new(30, 1));
    }

    #[test]
    fn ranges_and_ntsc_rates() {
        let c = "video/x-raw,width=[16,4096],height=[16,2160],framerate=[1/1,60/1]";
        let m = mode(c, 30);
        assert_eq!((m.w, m.h), (1920, 1080));
        let m = mode("video/x-raw,width=1920,height=1080,framerate=30000/1001", 30);
        assert_eq!(m.fps, gst::Fraction::new(30000, 1001));
    }
}
