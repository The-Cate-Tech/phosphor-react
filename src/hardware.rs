// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2027 Dennis Walter Godowsky
//! Which graphics cards this PC has, what they can do for a recording right
//! now, and what would make it better. Only reads `/sys` and the list of
//! installed GStreamer parts: nothing here installs, asks for a password or
//! touches the network (DECISIONS.md #37).

use std::path::{Path, PathBuf};

use crate::encoders::{self, Codec, Distro, EncoderInfo, Family};

pub const NVIDIA: u16 = 0x10de;
pub const AMD: u16 = 0x1002;
pub const INTEL: u16 = 0x8086;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gpu {
    pub vendor: u16,
    pub device: u16,
    /// "NVIDIA GeForce RTX 4060 Max-Q / Mobile"
    pub name: String,
    /// The kernel driver in charge of it, if any ("nvidia", "nouveau", "amdgpu").
    pub driver: Option<String>,
}

impl Gpu {
    pub fn is_nvidia(&self) -> bool {
        self.vendor == NVIDIA
    }
    pub fn has_nvidia_driver(&self) -> bool {
        self.driver.as_deref() == Some("nvidia")
    }
}

fn read(p: PathBuf) -> Option<String> {
    std::fs::read_to_string(p).ok().map(|s| s.trim().to_string())
}

fn hex(s: &str) -> Option<u32> {
    u32::from_str_radix(s.trim_start_matches("0x"), 16).ok()
}

/// Every display controller on the PCI bus, in bus order.
/// `sys` is `/sys`; `ids` is hwdata's `pci.ids`, which may be missing.
pub fn scan(sys: &Path, ids: &Path) -> Vec<Gpu> {
    let Ok(dir) = std::fs::read_dir(sys.join("bus/pci/devices")) else { return Vec::new() };
    let mut slots: Vec<PathBuf> = dir.flatten().map(|e| e.path()).collect();
    slots.sort();
    let names = std::fs::read_to_string(ids).unwrap_or_default();
    slots
        .into_iter()
        .filter_map(|d| {
            // 0x03xxxx: VGA, 3D and other display controllers. A laptop's
            // second card is often "3D" (0x0302), not "VGA".
            let class = hex(&read(d.join("class"))?)?;
            if class >> 16 != 0x03 {
                return None;
            }
            let vendor = hex(&read(d.join("vendor"))?)? as u16;
            let device = hex(&read(d.join("device"))?)? as u16;
            let driver = std::fs::read_link(d.join("driver"))
                .ok()
                .and_then(|l| l.file_name().map(|n| n.to_string_lossy().to_string()));
            Some(Gpu { vendor, device, name: name_of(&names, vendor, device), driver })
        })
        .collect()
}

fn maker(vendor: u16) -> &'static str {
    match vendor {
        NVIDIA => "NVIDIA",
        AMD => "AMD",
        INTEL => "Intel",
        _ => "Graphics",
    }
}

/// A readable name from pci.ids: the part in square brackets when there is
/// one ("AD107M [GeForce RTX 4060 Max-Q / Mobile]"), else the whole entry.
fn name_of(ids: &str, vendor: u16, device: u16) -> String {
    let (v, d) = (format!("{vendor:04x}"), format!("\t{device:04x}"));
    let mut inside = false;
    for line in ids.lines() {
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        if !line.starts_with('\t') {
            inside = line.starts_with(&v);
            continue;
        }
        if inside && line.starts_with(&d) && !line.starts_with("\t\t") {
            let full = line[d.len()..].trim();
            let nice = match (full.find('['), full.rfind(']')) {
                (Some(a), Some(b)) if b > a + 1 => &full[a + 1..b],
                _ => full,
            };
            return format!("{} {}", maker(vendor), nice);
        }
    }
    match vendor {
        NVIDIA | AMD | INTEL => format!("{} graphics", maker(vendor)),
        _ => "Graphics card".into(),
    }
}

/// Which system this is, as far as the advice needs to know.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Os {
    pub family: Distro,
    /// `ID=` from os-release ("rocky", "rhel", "fedora", "debian"…).
    pub id: String,
    pub major: u32,
}

impl Os {
    pub fn from(os_release: &str) -> Os {
        let field = |k: &str| {
            os_release
                .lines()
                .find_map(|l| l.strip_prefix(k))
                .map(|v| v.trim().trim_matches('"').to_string())
                .unwrap_or_default()
        };
        let major = field("VERSION_ID=").split('.').next().and_then(|n| n.parse().ok()).unwrap_or(0);
        Os { family: encoders::distro_from(os_release), id: field("ID="), major }
    }
    /// Phosphor Drivers sets up NVIDIA's driver on Rocky Linux 10 only.
    pub fn drivers_app_works_here(&self) -> bool {
        self.id == "rocky" && self.major == 10
    }
}

/// Everything the advice is worked out from. Plain data, so it can be tested
/// for a PC we don't have.
#[derive(Clone, Debug)]
pub struct Facts {
    pub gpus: Vec<Gpu>,
    pub os: Os,
    pub flatpak: bool,
    /// Phosphor Drivers is installed.
    pub drivers_app: bool,
    /// GStreamer's NVIDIA plugin file is installed.
    pub nvcodec_plugin: bool,
    /// Installed encoders, each with whether it starts here.
    pub encoders: Vec<(EncoderInfo, bool)>,
}

pub fn on_path(program: &str) -> bool {
    std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).any(|d| d.join(program).is_file()))
        .unwrap_or(false)
}

impl Facts {
    pub fn gather() -> Facts {
        // Tests point this at a made-up PC.
        let sys = std::env::var_os("PHOSPHOR_REACT_SYS").map(PathBuf::from).unwrap_or_else(|| "/sys".into());
        let os_file = std::env::var_os("PHOSPHOR_REACT_OS_RELEASE").map(PathBuf::from).unwrap_or_else(|| "/etc/os-release".into());
        let flatpak = crate::ui::in_flatpak();
        Facts {
            gpus: scan(&sys, Path::new("/usr/share/hwdata/pci.ids")),
            os: Os::from(&std::fs::read_to_string(os_file).unwrap_or_default()),
            flatpak,
            drivers_app: !flatpak && on_path("phosphor-drivers"),
            nvcodec_plugin: gst::Registry::get().find_plugin("nvcodec").is_some(),
            encoders: encoders::ENCODERS
                .iter()
                .filter(|e| encoders::installed(e.element))
                .map(|e| (*e, !encoders::is_broken(e.element)))
                .collect(),
        }
    }

    fn works(&self, codec: Codec, family: Option<Family>) -> bool {
        self.encoders.iter().any(|(e, ok)| *ok && e.codec == codec && e.family() == family)
    }

    fn any(&self, codec: Codec) -> bool {
        self.encoders.iter().any(|(e, ok)| *ok && e.codec == codec)
    }

    /// One line per card for the Recording hardware window.
    pub fn gpu_state(&self, g: &Gpu) -> String {
        let family = if g.is_nvidia() { Family::Nvidia } else { Family::Va };
        // With two non-NVIDIA cards we can't tell whose encoder it is; say it
        // for each, which is still true of the PC.
        let can: Vec<&str> =
            [Codec::H264, Codec::Av1].into_iter().filter(|c| self.works(*c, Some(family))).map(|c| c.label()).collect();
        let driver = match (g.is_nvidia(), g.driver.as_deref()) {
            (true, Some("nvidia")) => "NVIDIA's driver".to_string(),
            (true, Some("nouveau")) => "Basic driver (nouveau)".to_string(),
            (_, Some(d)) => format!("Driver: {d}"),
            (_, None) => "No driver".to_string(),
        };
        if can.is_empty() {
            format!("{driver} · can't record video as things are")
        } else {
            format!("{driver} · records {}", can.join(" and "))
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fix {
    /// Phosphor Drivers is installed: open it.
    OpenDrivers,
    /// Show Phosphor Drivers in the software app.
    GetDrivers,
    /// Commands to copy and run in a terminal, in order.
    Commands(Vec<String>),
    Nothing,
}

#[derive(Clone, Debug)]
pub struct Advice {
    /// Stable name, remembered when the person says "don't remind me".
    pub key: &'static str,
    pub title: String,
    pub body: String,
    pub fix: Fix,
}

fn cmds(list: &[&str]) -> Fix {
    Fix::Commands(list.iter().map(|s| s.to_string()).collect())
}

/// x264: H.264 on the processor. Package names checked on Rocky Linux 10.3,
/// Debian 13 and Arch.
fn x264(os: &Os) -> (String, Fix) {
    match (os.family, os.id.as_str()) {
        (Distro::Rpm, "rocky") => (
            "Rocky leaves H.264 out because of its patents. The x264 encoder from RPM Fusion adds it. \
             These three commands switch on the extra software sources and install it; dnf shows what it will do and asks first."
                .into(),
            cmds(&[
                "sudo dnf install epel-release rpmfusion-free-release",
                "sudo crb enable",
                "sudo dnf install gstreamer1-plugins-ugly",
            ]),
        ),
        (Distro::Rpm, _) => (
            "This system leaves H.264 out because of its patents. The x264 encoder from RPM Fusion adds it. \
             Switch RPM Fusion on first (rpmfusion.org/Configuration), then:"
                .into(),
            cmds(&["sudo dnf install gstreamer1-plugins-ugly"]),
        ),
        (Distro::Debian, _) => ("The x264 encoder adds H.264 on the processor.".into(), cmds(&["sudo apt install gstreamer1.0-plugins-ugly"])),
        (Distro::Arch, _) => ("The x264 encoder adds H.264 on the processor.".into(), cmds(&["sudo pacman -S gst-plugins-ugly"])),
    }
}

/// What would make recording better on this PC, most useful first. Empty when
/// there is nothing to do.
pub fn advise(f: &Facts) -> Vec<Advice> {
    let mut out = Vec::new();
    if f.flatpak {
        // The Flatpak only sees its runtime's encoders; drivers and packages
        // on the PC don't change that.
        if !f.any(Codec::H264) && !f.any(Codec::Av1) {
            out.push(Advice {
                key: "flatpak-vp8",
                title: "Recording in VP8".into(),
                body: "The Flatpak can only use the encoders its runtime brings, and that has neither H.264 nor AV1 here. \
                       VP8 works everywhere, but the files are bigger and some video editors won't open them. \
                       The RPM, AppImage and tarball use this PC's own encoders."
                    .into(),
                fix: Fix::Nothing,
            });
        }
        return out;
    }

    let nvenc = f.works(Codec::H264, Some(Family::Nvidia)) || f.works(Codec::Av1, Some(Family::Nvidia));
    if let Some(g) = f.gpus.iter().find(|g| g.is_nvidia()).filter(|_| !nvenc) {
        let drivers = if f.drivers_app { Fix::OpenDrivers } else { Fix::GetDrivers };
        let listed = f.encoders.iter().any(|(e, _)| e.family() == Some(Family::Nvidia));
        if !g.has_nvidia_driver() {
            let (body, fix) = if f.os.drivers_app_works_here() {
                (
                    "It's running on the basic driver, which can't encode video. With NVIDIA's own driver it records \
                     H.264 itself and leaves the processor free. Phosphor Drivers sets that up: it shows every step, \
                     asks before it changes anything, and keeps a way back."
                        .to_string(),
                    drivers,
                )
            } else {
                (
                    "It's running without NVIDIA's own driver, so it can't encode video. With that driver it records \
                     H.264 itself and leaves the processor free. Install it the way your system recommends, restart, \
                     and Phosphor React will use it."
                        .to_string(),
                    Fix::Nothing,
                )
            };
            out.push(Advice { key: "nvidia-driver", title: format!("Your {} could do the recording", g.name), body, fix });
        } else if !f.nvcodec_plugin {
            let pkg = match f.os.family {
                Distro::Rpm => "sudo dnf install gstreamer1-plugins-bad-free",
                Distro::Debian => "sudo apt install gstreamer1.0-plugins-bad",
                Distro::Arch => "sudo pacman -S gst-plugins-bad",
            };
            out.push(Advice {
                key: "nvidia-plugin",
                title: format!("One part is missing for your {}", g.name),
                body: "NVIDIA's driver is there, but not the GStreamer part that lets apps record with the card.".into(),
                fix: cmds(&[pkg]),
            });
        } else {
            out.push(Advice {
                key: "nvidia-asleep",
                title: format!("Your {} isn't answering", g.name),
                body: if listed {
                    "NVIDIA's driver is there, but its video encoder wouldn't start. That usually happens right after a \
                     driver or system update: restart the PC."
                } else {
                    "NVIDIA's driver is loaded, but it doesn't offer its video encoder. That usually means the driver and \
                     its libraries are from different versions, often right after an update: restart the PC."
                }
                .into(),
                fix: if f.os.drivers_app_works_here() { drivers } else { Fix::Nothing },
            });
        }
    }

    if !f.any(Codec::H264) {
        let (why, fix) = x264(&f.os);
        let now = if f.any(Codec::Av1) {
            "Until then, recordings are AV1."
        } else {
            "Until then, recordings are VP8: it works everywhere, but the files are bigger and some video editors won't open them."
        };
        let title = if out.is_empty() { "No H.264 encoder on this PC" } else { "Or record H.264 on the processor" };
        out.push(Advice { key: "x264", title: title.into(), body: format!("{why} {now}"), fix });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROCKY: &str = "NAME=\"Rocky Linux\"\nVERSION_ID=\"10.3\"\nID=\"rocky\"\nID_LIKE=\"rhel centos fedora\"\n";

    fn enc(name: &str) -> EncoderInfo {
        *encoders::ENCODERS.iter().find(|e| e.element == name).unwrap()
    }

    /// A folder that is removed again when the test ends.
    struct Scratch(PathBuf);
    impl Scratch {
        fn new() -> Scratch {
            static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let p = std::env::temp_dir().join(format!("phosphor-react-hw-{}-{n}", std::process::id()));
            std::fs::create_dir_all(&p).unwrap();
            Scratch(p)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A made-up /sys with the cards of a Ryzen 7 7735HS laptop with an RTX 4060.
    fn laptop(nvidia_driver: Option<&str>) -> (Scratch, Vec<Gpu>) {
        let d = Scratch::new();
        let ids = d.path().join("pci.ids");
        std::fs::write(
            &ids,
            "# test\n1002  Advanced Micro Devices, Inc. [AMD/ATI]\n\t1681  Rembrandt [Radeon 680M]\n\t\t1043 1234  Sub\n\
             10de  NVIDIA Corporation\n\t28e0  AD107M [GeForce RTX 4060 Max-Q / Mobile]\n8086  Intel Corporation\n\t1681  Wrong one\n",
        )
        .unwrap();
        let dev = d.path().join("sys/bus/pci/devices");
        for (slot, class, vendor, device, driver) in [
            ("0000:00:01.0", "0x060400", "0x1022", "0x14b8", None),
            ("0000:01:00.0", "0x030000", "0x10de", "0x28e0", nvidia_driver),
            ("0000:65:00.0", "0x030000", "0x1002", "0x1681", Some("amdgpu")),
        ] {
            let p = dev.join(slot);
            std::fs::create_dir_all(&p).unwrap();
            std::fs::write(p.join("class"), class).unwrap();
            std::fs::write(p.join("vendor"), vendor).unwrap();
            std::fs::write(p.join("device"), device).unwrap();
            if let Some(drv) = driver {
                std::os::unix::fs::symlink(format!("../../../../bus/pci/drivers/{drv}"), p.join("driver")).unwrap();
            }
        }
        let g = scan(&d.path().join("sys"), &ids);
        (d, g)
    }

    fn facts(gpus: Vec<Gpu>, os: &str, encoders: &[(&str, bool)]) -> Facts {
        Facts {
            gpus,
            os: Os::from(os),
            flatpak: false,
            drivers_app: false,
            nvcodec_plugin: true,
            encoders: encoders.iter().map(|(n, ok)| (enc(n), *ok)).collect(),
        }
    }

    #[test]
    fn finds_both_cards_of_a_laptop_and_names_them() {
        let (_d, g) = laptop(Some("nouveau"));
        assert_eq!(g.len(), 2, "the bridge is not a graphics card");
        assert_eq!(g[0].name, "NVIDIA GeForce RTX 4060 Max-Q / Mobile");
        assert_eq!(g[0].driver.as_deref(), Some("nouveau"));
        assert_eq!(g[1].name, "AMD Radeon 680M");
        assert_eq!(g[1].driver.as_deref(), Some("amdgpu"));
        assert!(scan(Path::new("/nonexistent"), Path::new("/nonexistent")).is_empty());
    }

    #[test]
    fn a_card_without_a_name_list_still_gets_a_name() {
        assert_eq!(name_of("", NVIDIA, 0x28e0), "NVIDIA graphics");
        assert_eq!(name_of("10de  NVIDIA Corporation\n\t28e0  AD107M\n", NVIDIA, 0x28e0), "NVIDIA AD107M");
        assert_eq!(name_of("", 0x1234, 1), "Graphics card");
    }

    #[test]
    fn the_reported_laptop_on_a_fresh_rocky_is_sent_to_the_driver() {
        // Fresh Rocky 10: no H.264, no AV1, only VP8. The RTX runs on nouveau.
        let (_d, g) = laptop(Some("nouveau"));
        let mut f = facts(g, ROCKY, &[("vp8enc", true)]);
        let a = advise(&f);
        assert_eq!(a.len(), 2);
        assert_eq!(a[0].key, "nvidia-driver");
        assert!(a[0].title.contains("RTX 4060"));
        assert_eq!(a[0].fix, Fix::GetDrivers);
        assert_eq!(a[1].key, "x264");
        assert!(matches!(&a[1].fix, Fix::Commands(c) if c.len() == 3 && c[2].ends_with("gstreamer1-plugins-ugly")));
        assert!(a[1].body.contains("VP8"));
        f.drivers_app = true;
        assert_eq!(advise(&f)[0].fix, Fix::OpenDrivers);
        // No driver bound at all reads the same.
        let (_d, g) = laptop(None);
        assert_eq!(advise(&facts(g, ROCKY, &[("vp8enc", true)]))[0].key, "nvidia-driver");
    }

    #[test]
    fn with_the_driver_working_there_is_nothing_to_do() {
        let (_d, g) = laptop(Some("nvidia"));
        let f = facts(g.clone(), ROCKY, &[("nvh264enc", true), ("nvav1enc", true), ("vp8enc", true)]);
        assert!(advise(&f).is_empty());
        assert_eq!(f.gpu_state(&g[0]), "NVIDIA's driver · records H.264 and AV1");
        assert_eq!(f.gpu_state(&g[1]), "Driver: amdgpu · can't record video as things are");
    }

    #[test]
    fn a_driver_that_does_not_answer_is_not_called_missing() {
        let (_d, g) = laptop(Some("nvidia"));
        // Listed, but the start-up test failed.
        let a = advise(&facts(g.clone(), ROCKY, &[("nvh264enc", false), ("x264enc", true), ("vp8enc", true)]));
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].key, "nvidia-asleep");
        assert!(a[0].body.contains("restart"));
        // Driver loaded, GStreamer's part not installed.
        let mut f = facts(g, "ID=debian\nVERSION_ID=\"13\"\n", &[("x264enc", true)]);
        f.nvcodec_plugin = false;
        let a = advise(&f);
        assert_eq!(a[0].key, "nvidia-plugin");
        assert_eq!(a[0].fix, cmds(&["sudo apt install gstreamer1.0-plugins-bad"]));
    }

    #[test]
    fn other_systems_get_no_button_that_cannot_work_there() {
        let (_d, g) = laptop(Some("nouveau"));
        for os in ["ID=fedora\nVERSION_ID=45\n", "ID=\"rhel\"\nVERSION_ID=\"10.1\"\n", "ID=arch\n"] {
            let a = advise(&facts(g.clone(), os, &[("vp8enc", true)]));
            assert_eq!(a[0].key, "nvidia-driver");
            assert_eq!(a[0].fix, Fix::Nothing, "{os}");
        }
        assert!(Os::from(ROCKY).drivers_app_works_here());
        assert!(!Os::from("ID=rocky\nVERSION_ID=9.5\n").drivers_app_works_here());
    }

    #[test]
    fn a_pc_without_nvidia_is_only_told_about_h264() {
        let (_d, mut g) = laptop(None);
        g.remove(0);
        let a = advise(&facts(g.clone(), ROCKY, &[("vp8enc", true)]));
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].title, "No H.264 encoder on this PC");
        // AV1 on the processor: said, and no mention of VP8.
        let a = advise(&facts(g.clone(), ROCKY, &[("svtav1enc", true), ("vp8enc", true)]));
        assert!(a[0].body.contains("AV1") && !a[0].body.contains("VP8"));
        assert!(advise(&facts(g, ROCKY, &[("x264enc", true)])).is_empty());
    }

    #[test]
    fn the_flatpak_is_not_told_to_install_what_it_cannot_see() {
        let (_d, g) = laptop(Some("nouveau"));
        let mut f = facts(g, ROCKY, &[("vp8enc", true)]);
        f.flatpak = true;
        let a = advise(&f);
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].fix, Fix::Nothing);
    }
}
