// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Dennis Walter Godowsky
//! Video encoders. Phosphor React bundles none (DECISIONS.md #6): it uses
//! whatever GStreamer encoders the system already has and says plainly what to
//! install when there are none.

use gst::prelude::*;
use std::sync::Mutex;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    H264,
    Av1,
}

impl Codec {
    pub fn id(self) -> &'static str {
        match self {
            Codec::H264 => "h264",
            Codec::Av1 => "av1",
        }
    }
    pub fn from_id(id: &str) -> Codec {
        if id == "av1" {
            Codec::Av1
        } else {
            Codec::H264
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Codec::H264 => "H.264",
            Codec::Av1 => "AV1",
        }
    }
    pub fn tag(self) -> &'static str {
        match self {
            Codec::H264 => "H264",
            Codec::Av1 => "AV1",
        }
    }
    pub fn parser(self) -> &'static str {
        match self {
            Codec::H264 => "h264parse",
            Codec::Av1 => "av1parse",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct EncoderInfo {
    pub element: &'static str,
    pub codec: Codec,
    /// Short name for the status bar and file names.
    pub short: &'static str,
    /// Where it runs, for the status bar.
    pub runs_on: &'static str,
    /// Raw format it wants.
    pub format: &'static str,
}

/// In priority order per codec. The first one present wins for "Auto".
pub const ENCODERS: &[EncoderInfo] = &[
    EncoderInfo { element: "nvh264enc", codec: Codec::H264, short: "NVENC", runs_on: "GPU", format: "NV12" },
    EncoderInfo { element: "nvcudah264enc", codec: Codec::H264, short: "NVENC", runs_on: "GPU", format: "NV12" },
    EncoderInfo { element: "vah264enc", codec: Codec::H264, short: "VAAPI", runs_on: "GPU", format: "NV12" },
    EncoderInfo { element: "vaapih264enc", codec: Codec::H264, short: "VAAPI", runs_on: "GPU", format: "NV12" },
    EncoderInfo { element: "x264enc", codec: Codec::H264, short: "x264", runs_on: "CPU", format: "I420" },
    EncoderInfo { element: "openh264enc", codec: Codec::H264, short: "OpenH264", runs_on: "CPU", format: "I420" },
    EncoderInfo { element: "nvav1enc", codec: Codec::Av1, short: "NVENC", runs_on: "GPU", format: "NV12" },
    EncoderInfo { element: "nvcudaav1enc", codec: Codec::Av1, short: "NVENC", runs_on: "GPU", format: "NV12" },
    EncoderInfo { element: "vaav1enc", codec: Codec::Av1, short: "VAAPI", runs_on: "GPU", format: "NV12" },
    EncoderInfo { element: "svtav1enc", codec: Codec::Av1, short: "SVT", runs_on: "CPU", format: "I420" },
    EncoderInfo { element: "rav1enc", codec: Codec::Av1, short: "rav1e", runs_on: "CPU", format: "I420" },
    EncoderInfo { element: "av1enc", codec: Codec::Av1, short: "aom", runs_on: "CPU", format: "I420" },
];

pub fn available(codec: Codec) -> Vec<EncoderInfo> {
    ENCODERS
        .iter()
        .filter(|e| e.codec == codec && gst::ElementFactory::find(e.element).is_some())
        .copied()
        .collect()
}

/// Encoders that are installed but failed to start here (e.g. NVENC after a
/// driver update). "Auto" skips them until the app restarts.
static BROKEN: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

pub fn mark_broken(element: &'static str) {
    BROKEN.lock().unwrap().push(element);
}

/// `choice` is "auto" or an element name.
pub fn pick(codec: Codec, choice: &str) -> Option<EncoderInfo> {
    let list = available(codec);
    if choice != "auto" {
        if let Some(e) = list.iter().find(|e| e.element == choice) {
            return Some(*e);
        }
    }
    let broken = BROKEN.lock().unwrap();
    list.iter().find(|e| !broken.contains(&e.element)).or(list.first()).copied()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quality {
    Compact,
    Balanced,
    High,
}

impl Quality {
    pub const ALL: [Quality; 3] = [Quality::Compact, Quality::Balanced, Quality::High];
    pub fn id(self) -> &'static str {
        match self {
            Quality::Compact => "compact",
            Quality::Balanced => "balanced",
            Quality::High => "high",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Quality::Compact => "Compact",
            Quality::Balanced => "Balanced",
            Quality::High => "High",
        }
    }
    pub fn from_id(id: &str) -> Quality {
        Quality::ALL.into_iter().find(|q| q.id() == id).unwrap_or(Quality::Balanced)
    }
    /// Target video bitrate in kbit/s at 30 fps; 60 fps gets 1.5x.
    pub fn kbps(self, codec: Codec, fps: i32) -> u32 {
        let base = match (codec, self) {
            (Codec::H264, Quality::Compact) => 6_000,
            (Codec::H264, Quality::Balanced) => 10_000,
            (Codec::H264, Quality::High) => 18_000,
            (Codec::Av1, Quality::Compact) => 4_000,
            (Codec::Av1, Quality::Balanced) => 7_000,
            (Codec::Av1, Quality::High) => 12_000,
        };
        if fps >= 60 {
            base * 3 / 2
        } else {
            base
        }
    }
}

/// Set a property only if the element has it, converting the number to the
/// property's own type. Encoders differ in names and types across versions.
fn set_num(e: &gst::Element, name: &str, v: i64) -> bool {
    let Some(p) = e.find_property(name) else { return false };
    let t = p.value_type();
    if t == u32::static_type() {
        e.set_property(name, v.clamp(0, u32::MAX as i64) as u32);
    } else if t == i32::static_type() {
        e.set_property(name, v.clamp(i32::MIN as i64, i32::MAX as i64) as i32);
    } else if t == u64::static_type() {
        e.set_property(name, v.max(0) as u64);
    } else if t == i64::static_type() {
        e.set_property(name, v);
    } else {
        return false;
    }
    true
}

fn set_str(e: &gst::Element, name: &str, v: &str) {
    // Only set enum values this version of the element actually knows;
    // set_property_from_str would abort on an unknown one.
    let Some(p) = e.find_property(name) else { return };
    if let Some(pe) = p.downcast_ref::<gst::glib::ParamSpecEnum>() {
        if pe.enum_class().value_by_nick(v).is_some() {
            e.set_property_from_str(name, v);
        }
    }
}

/// Build and configure the encoder element.
pub fn make(info: &EncoderInfo, kbps: u32, fps: i32) -> Result<gst::Element, String> {
    let e = gst::ElementFactory::make(info.element)
        .name("venc")
        .build()
        .map_err(|_| format!("{} is listed but could not be created", info.element))?;
    let gop = (fps * 2) as i64;
    let kbps = kbps as i64;
    match info.element {
        "openh264enc" => {
            set_num(&e, "bitrate", kbps * 1000);
            set_num(&e, "gop-size", gop);
        }
        "rav1enc" => {
            set_num(&e, "bitrate", kbps * 1000);
            set_num(&e, "speed-preset", 10);
            set_num(&e, "max-key-frame-interval", gop);
        }
        "svtav1enc" => {
            if !set_num(&e, "target-bitrate", kbps) {
                set_num(&e, "bitrate", kbps);
            }
            // Fast preset: real time on a desktop CPU while you work.
            set_num(&e, "preset", 10);
            set_num(&e, "intra-period-length", gop);
        }
        "av1enc" => {
            set_num(&e, "target-bitrate", kbps);
            set_num(&e, "cpu-used", 8);
            set_str(&e, "end-usage", "cbr");
            set_str(&e, "usage-profile", "realtime");
        }
        "x264enc" => {
            set_num(&e, "bitrate", kbps);
            set_str(&e, "speed-preset", "veryfast");
            set_num(&e, "key-int-max", gop);
        }
        _ => {
            // NVENC and VA-API take kbit/s.
            set_num(&e, "bitrate", kbps);
            if !set_num(&e, "gop-size", gop) {
                if !set_num(&e, "key-int-max", gop) {
                    set_num(&e, "keyframe-period", gop);
                }
            }
        }
    }
    Ok(e)
}

/// Can this machine show video in this codec? Recording needs an encoder;
/// playing the test take back needs a decoder, which is a separate piece.
pub fn decoders(codec: Codec) -> Vec<String> {
    let caps = gst::Caps::builder(match codec {
        Codec::H264 => "video/x-h264",
        Codec::Av1 => "video/x-av1",
    })
    .build();
    let mut list = gst::ElementFactory::factories_with_type(
        gst::ElementFactoryType::DECODER | gst::ElementFactoryType::MEDIA_VIDEO,
        gst::Rank::MARGINAL,
    )
    .into_iter()
    .filter(|f| f.can_sink_any_caps(&caps))
    .collect::<Vec<_>>();
    list.sort_by_key(|f| std::cmp::Reverse(f.rank()));
    list.into_iter().map(|f| f.name().to_string()).collect()
}

/// Which family's package names to give.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Distro {
    /// Rocky, RHEL, Alma, Fedora
    Rpm,
    Debian,
    Arch,
}

pub fn distro_from(os_release: &str) -> Distro {
    let ids: String = os_release
        .lines()
        .filter(|l| l.starts_with("ID=") || l.starts_with("ID_LIKE="))
        .collect::<Vec<_>>()
        .join(" ")
        .replace(['"', '='], " ");
    let has = |id: &str| ids.split_whitespace().any(|w| w == id);
    if has("debian") || has("ubuntu") {
        Distro::Debian
    } else if has("arch") {
        Distro::Arch
    } else {
        Distro::Rpm
    }
}

fn distro() -> Distro {
    distro_from(&std::fs::read_to_string("/etc/os-release").unwrap_or_default())
}

/// What to install when a codec has no encoder. Package names checked on
/// Rocky Linux 10.3 (EPEL 10, RPM Fusion for EL 10), Debian 13 and Arch
/// (DECISIONS.md #20, #34).
pub fn install_hint(codec: Codec) -> &'static str {
    match (codec, distro()) {
        (Codec::H264, Distro::Rpm) => "No H.264 encoder found. Phosphor React doesn't bundle one (patents). \
            On an NVIDIA, AMD or Intel GPU: sudo dnf install gstreamer1-plugins-bad-free \
            (plus the graphics driver). On the CPU, with RPM Fusion enabled: \
            sudo dnf install gstreamer1-plugins-ugly (x264).",
        (Codec::H264, Distro::Debian) => "No H.264 encoder found. Phosphor React doesn't bundle one (patents). \
            On a GPU: sudo apt install gstreamer1.0-plugins-bad (plus the graphics driver). \
            On the CPU: sudo apt install gstreamer1.0-plugins-ugly (x264).",
        (Codec::H264, Distro::Arch) => "No H.264 encoder found. Phosphor React doesn't bundle one (patents). \
            On a GPU: sudo pacman -S gst-plugins-bad gst-plugin-va (plus the graphics driver). \
            On the CPU: sudo pacman -S gst-plugins-ugly (x264).",
        (Codec::Av1, Distro::Rpm) => "No AV1 encoder found. AV1 is royalty-free. On a GPU that can encode it: \
            sudo dnf install gstreamer1-plugins-bad-free (plus the graphics driver). \
            On the CPU, with EPEL enabled: sudo dnf install gstreamer1-svt-av1.",
        (Codec::Av1, Distro::Debian) => "No AV1 encoder found. AV1 is royalty-free. \
            On a GPU that can encode it, or on the CPU: sudo apt install gstreamer1.0-plugins-bad.",
        (Codec::Av1, Distro::Arch) => "No AV1 encoder found. AV1 is royalty-free. \
            On a GPU that can encode it, or on the CPU: sudo pacman -S gst-plugins-bad.",
    }
}

/// What to install when a codec can be recorded but not played back.
pub fn playback_hint(codec: Codec) -> &'static str {
    match (codec, distro()) {
        (Codec::H264, Distro::Rpm) => "No H.264 decoder found. Recording still works; only the test take's \
            picture can't be shown here. On a GPU: sudo dnf install gstreamer1-plugins-bad-free \
            (plus the graphics driver). On the CPU, with EPEL and RPM Fusion enabled: \
            sudo dnf install --allowerasing gstreamer1-plugin-libav ffmpeg-libs.",
        (Codec::Av1, Distro::Rpm) => "No AV1 decoder found. Recording still works; only the test take's \
            picture can't be shown here. On a GPU that can decode AV1: \
            sudo dnf install gstreamer1-plugins-bad-free (plus the graphics driver).",
        (_, Distro::Debian) => "No decoder found. Recording still works; only the test take's picture \
            can't be shown here. To fix it: sudo apt install gstreamer1.0-libav gstreamer1.0-plugins-bad.",
        (_, Distro::Arch) => "No decoder found. Recording still works; only the test take's picture \
            can't be shown here. To fix it: sudo pacman -S gst-libav gst-plugins-bad.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_names_follow_the_distribution() {
        assert_eq!(distro_from("NAME=\"Rocky Linux\"\nID=\"rocky\"\nID_LIKE=\"rhel centos fedora\""), Distro::Rpm);
        assert_eq!(distro_from("ID=debian"), Distro::Debian);
        assert_eq!(distro_from("ID=linuxmint\nID_LIKE=\"ubuntu debian\""), Distro::Debian);
        assert_eq!(distro_from("ID=arch\nBUILD_ID=rolling"), Distro::Arch);
        assert_eq!(distro_from(""), Distro::Rpm);
    }
}
