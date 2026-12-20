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
        out.push(Camera { label: d.display_name().to_string(), path });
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
