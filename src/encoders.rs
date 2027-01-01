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
    /// Royalty-free and in every GStreamer, so recording works on a PC that
    /// has nothing else (DECISIONS.md #35).
    Vp8,
}

impl Codec {
    pub fn id(self) -> &'static str {
        match self {
            Codec::H264 => "h264",
            Codec::Av1 => "av1",
            Codec::Vp8 => "vp8",
        }
    }
    pub fn from_id(id: &str) -> Codec {
        match id {
            "av1" => Codec::Av1,
            "vp8" => Codec::Vp8,
            _ => Codec::H264,
        }
    }
    pub const ALL: [Codec; 3] = [Codec::H264, Codec::Av1, Codec::Vp8];
    pub fn label(self) -> &'static str {
        match self {
            Codec::H264 => "H.264",
            Codec::Av1 => "AV1",
            Codec::Vp8 => "VP8",
        }
    }
    pub fn tag(self) -> &'static str {
        match self {
            Codec::H264 => "H264",
            Codec::Av1 => "AV1",
            Codec::Vp8 => "VP8",
        }
    }
    /// The element that tidies the encoder's output for the file. VP8 needs none.
    pub fn parser(self) -> Option<&'static str> {
        match self {
            Codec::H264 => Some("h264parse"),
            Codec::Av1 => Some("av1parse"),
            Codec::Vp8 => None,
        }
    }
    pub fn caps(self) -> &'static str {
        match self {
            Codec::H264 => "video/x-h264",
            Codec::Av1 => "video/x-av1",
            Codec::Vp8 => "video/x-vp8",
        }
    }
    /// MP4 and MOV can't hold VP8.
    pub fn fits_mp4(self) -> bool {
        self != Codec::Vp8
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
    EncoderInfo { element: "vp8enc", codec: Codec::Vp8, short: "libvpx", runs_on: "CPU", format: "I420" },
];

impl EncoderInfo {
    /// Which graphics card family runs it, if any.
    pub fn family(&self) -> Option<Family> {
        if self.element.starts_with("nv") {
            Some(Family::Nvidia)
        } else if self.element.starts_with("va") {
            Some(Family::Va)
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Nvidia,
    /// VA-API: AMD and Intel graphics.
    Va,
}

/// Is this encoder installed? Tests can hide some, to be a PC that lacks them:
/// `PHOSPHOR_REACT_HIDE_ENCODERS=x264enc,svtav1enc`.
pub fn installed(element: &str) -> bool {
    if let Ok(hidden) = std::env::var("PHOSPHOR_REACT_HIDE_ENCODERS") {
        if hidden.split(',').any(|h| h == element) {
            return false;
        }
    }
    gst::ElementFactory::find(element).is_some()
}

pub fn available(codec: Codec) -> Vec<EncoderInfo> {
    ENCODERS.iter().filter(|e| e.codec == codec && installed(e.element)).copied().collect()
}

/// Encoders that are installed but failed to start here (e.g. NVENC after a
/// driver update). "Auto" skips them until the app restarts.
static BROKEN: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

/// Encoders that were tried at start and did encode a few pictures.
static PROVEN: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

pub fn mark_broken(element: &'static str) {
    let mut b = BROKEN.lock().unwrap();
    if !b.contains(&element) {
        b.push(element);
    }
}

pub fn is_broken(element: &str) -> bool {
    BROKEN.lock().unwrap().iter().any(|e| *e == element)
}

/// Being listed isn't enough: with no driver behind it, or right after a
/// driver update, a GPU encoder is there and refuses to start. Encode five
/// small pictures with each one and remember which can't. Takes a second or
/// two and may wake a sleeping graphics card, so it runs off the UI thread.
pub fn probe_all() {
    for e in ENCODERS {
        if !installed(e.element) || is_broken(e.element) {
            continue;
        }
        if probe(e) {
            PROVEN.lock().unwrap().push(e.element);
        } else {
            eprintln!("phosphor-react: {} is installed but doesn't start here", e.element);
            mark_broken(e.element);
        }
    }
}

fn probe(info: &EncoderInfo) -> bool {
    // Tests: `PHOSPHOR_REACT_FAKE_BROKEN=x264enc` is an encoder that is there
    // and won't start, like NVENC with a half-updated driver.
    if std::env::var("PHOSPHOR_REACT_FAKE_BROKEN").is_ok_and(|b| b.split(',').any(|x| x == info.element)) {
        return false;
    }
    let run = || -> Result<bool, String> {
        let mk = |f: &str| gst::ElementFactory::make(f).build().map_err(|_| f.to_string());
        let src = mk("videotestsrc")?;
        src.set_property("num-buffers", 5i32);
        let caps = gst::ElementFactory::make("capsfilter")
            .property(
                "caps",
                format!("video/x-raw,format={},width=640,height=360,framerate=30/1", info.format)
                    .parse::<gst::Caps>()
                    .map_err(|e| e.to_string())?,
            )
            .build()
            .map_err(|e| e.to_string())?;
        let enc = make(info, 2000, 30)?;
        let sink = mk("fakesink")?;
        let p = gst::Pipeline::new();
        p.add_many([&src, &caps, &enc, &sink]).map_err(|e| e.to_string())?;
        gst::Element::link_many([&src, &caps, &enc, &sink]).map_err(|e| e.to_string())?;
        let ok = p.set_state(gst::State::Playing).is_ok()
            && p.bus()
                .and_then(|b| {
                    b.timed_pop_filtered(
                        gst::ClockTime::from_seconds(8),
                        &[gst::MessageType::Eos, gst::MessageType::Error],
                    )
                })
                .is_some_and(|m| m.type_() == gst::MessageType::Eos);
        let _ = p.set_state(gst::State::Null);
        Ok(ok)
    };
    run().unwrap_or(false)
}

/// Encoders of this codec that are worth trying: present and not known broken.
pub fn usable(codec: Codec) -> Vec<EncoderInfo> {
    available(codec).into_iter().filter(|e| !is_broken(e.element)).collect()
}

/// `choice` is "auto" or an element name.
pub fn pick(codec: Codec, choice: &str) -> Option<EncoderInfo> {
    let list = available(codec);
    if choice != "auto" {
        if let Some(e) = list.iter().find(|e| e.element == choice) {
            return Some(*e);
        }
    }
    list.iter().find(|e| !is_broken(e.element)).copied()
}

/// What a recording will really use. The wanted codec first; when this PC has
/// no working encoder for it, the next codec that does, so Record always
/// records: H.264, then AV1, then VP8, which every GStreamer has.
#[derive(Clone, Copy, Debug)]
pub struct Chosen {
    pub info: EncoderInfo,
    /// The codec that was asked for, when it couldn't be had.
    pub instead_of: Option<Codec>,
}

pub fn resolve(wanted: Codec, choice: &str) -> Option<Chosen> {
    if let Some(info) = pick(wanted, choice) {
        return Some(Chosen { info, instead_of: None });
    }
    Codec::ALL
        .into_iter()
        .filter(|c| *c != wanted)
        .find_map(|c| pick(c, "auto"))
        .map(|info| Chosen { info, instead_of: Some(wanted) })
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
            // VP8 needs more than H.264 for the same picture.
            (Codec::Vp8, Quality::Compact) => 8_000,
            (Codec::Vp8, Quality::Balanced) => 12_000,
            (Codec::Vp8, Quality::High) => 20_000,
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
        "vp8enc" => {
            set_num(&e, "target-bitrate", kbps * 1000);
            // Real time: never think about a picture longer than its turn.
            set_num(&e, "deadline", 1);
            let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2) as i64;
            // Its fastest setting on a small processor, a more careful one
            // where there are cores to spare.
            set_num(&e, "cpu-used", if cores <= 4 { 16 } else { 8 });
            // Its helper threads spin while they wait. On a PC with few cores
            // that starves everything else: measured on two cores, one thread
            // recorded all 30 pictures a second and two recorded 17.
            set_num(&e, "threads", (cores / 4).clamp(1, 4));
            set_num(&e, "keyframe-max-dist", gop);
            set_str(&e, "end-usage", "cbr");
            // Hold nothing back, so Stop has nothing to wait for.
            set_num(&e, "lag-in-frames", 0);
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
    let caps = gst::Caps::builder(codec.caps()).build();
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

pub fn distro() -> Distro {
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
        (Codec::Vp8, Distro::Rpm) => "No VP8 encoder found. It comes with GStreamer's standard set: \
            sudo dnf install gstreamer1-plugins-good.",
        (Codec::Vp8, Distro::Debian) => "No VP8 encoder found. It comes with GStreamer's standard set: \
            sudo apt install gstreamer1.0-plugins-good.",
        (Codec::Vp8, Distro::Arch) => "No VP8 encoder found. It comes with GStreamer's standard set: \
            sudo pacman -S gst-plugins-good.",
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
        (Codec::Vp8, Distro::Rpm) => "No VP8 decoder found. Recording still works; only the test take's \
            picture can't be shown here. To fix it: sudo dnf install gstreamer1-plugins-good.",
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
