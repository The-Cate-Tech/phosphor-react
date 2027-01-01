// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Dennis Walter Godowsky
//! Settings in ~/.config/phosphor-react/config.toml, human-readable on purpose.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use crate::layout::{Coverage, LensGeom};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct LensProfile {
    pub name: String,
    pub squeeze: f64,
    /// "full-frame" or "s35-on-ff"
    pub coverage: String,
    pub already_desqueezed: bool,
}

impl LensProfile {
    pub fn spherical() -> LensProfile {
        LensProfile {
            name: "Spherical (no squeeze)".into(),
            squeeze: 1.0,
            coverage: "full-frame".into(),
            already_desqueezed: false,
        }
    }

    pub fn geom(&self) -> LensGeom {
        LensGeom {
            squeeze: self.squeeze,
            coverage: Coverage::from_id(&self.coverage),
            already_desqueezed: self.already_desqueezed,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub layout: String,
    pub camera_path: Option<String>,
    /// The camera's name: USB devices can come back as a different /dev/videoN.
    pub camera_name: Option<String>,
    pub mirror: bool,
    pub lens: String,
    pub lenses: Vec<LensProfile>,
    pub show_cursor: bool,
    /// Portal restore token, so the same screen/window comes back without a
    /// picker where the desktop allows it.
    pub screen_restore_token: Option<String>,
    /// "auto" (Phosphor Mic when it runs, else the first mic), "none", or a
    /// node name picked by hand.
    pub mic_choice: String,
    pub desktop_audio: bool,
    /// Positive: delay the mic. Negative: delay the camera.
    pub av_offset_ms: i64,
    /// "h264", "av1" or "vp8": the codec wanted. A PC that can't record it
    /// uses the next one it can.
    pub codec: String,
    /// "auto" or a GStreamer element name
    pub encoder: String,
    /// "compact" | "balanced" | "high"
    pub quality: String,
    pub fps: i32,
    pub separate_tracks: bool,
    pub also_mp4: bool,
    /// Remux the master to .mov (for a Resolve that won't take .mkv).
    pub mov_master: bool,
    pub output_dir: Option<PathBuf>,
    /// Advice from Recording hardware the person asked not to be reminded of.
    pub hardware_hints_off: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            layout: "react".into(),
            camera_path: None,
            camera_name: None,
            mirror: false,
            lens: LensProfile::spherical().name,
            lenses: vec![LensProfile::spherical()],
            show_cursor: true,
            screen_restore_token: None,
            mic_choice: "auto".into(),
            desktop_audio: true,
            av_offset_ms: 0,
            codec: "h264".into(),
            encoder: "auto".into(),
            quality: "balanced".into(),
            fps: 30,
            separate_tracks: false,
            also_mp4: false,
            mov_master: false,
            output_dir: None,
            hardware_hints_off: Vec::new(),
        }
    }
}

impl Config {
    pub fn path() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("phosphor-react")
            .join("config.toml")
    }

    pub fn load() -> Config {
        let path = Self::path();
        let mut c: Config = match std::fs::read_to_string(&path) {
            Ok(s) => toml::from_str(&s).unwrap_or_else(|e| {
                // Hand-edited with a typo: keep their file (lens profiles!)
                // instead of silently overwriting it with defaults.
                let kept = path.with_extension("toml.broken");
                let _ = std::fs::rename(&path, &kept);
                eprintln!("phosphor-react: can't read settings, kept as {}: {e}", kept.display());
                Config::default()
            }),
            Err(_) => Config::default(),
        };
        for l in &mut c.lenses {
            if !l.squeeze.is_finite() {
                l.squeeze = 1.0;
            }
            l.squeeze = l.squeeze.clamp(1.0, 2.0);
        }
        c.av_offset_ms = c.av_offset_ms.clamp(-500, 500);
        if !c.lenses.iter().any(|l| l.squeeze == 1.0 && !l.already_desqueezed) {
            c.lenses.insert(0, LensProfile::spherical());
        }
        if c.fps != 30 && c.fps != 60 {
            c.fps = 30;
        }
        c
    }

    pub fn save(&self) {
        let p = Self::path();
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(s) = toml::to_string_pretty(self) {
            // Write beside it and swap, so a crash can't leave half a file.
            let tmp = p.with_extension("toml.tmp");
            if std::fs::write(&tmp, s).is_ok() {
                let _ = std::fs::rename(&tmp, &p);
            }
        }
    }

    pub fn lens(&self) -> LensProfile {
        self.lenses
            .iter()
            .find(|l| l.name == self.lens)
            .cloned()
            .unwrap_or_else(LensProfile::spherical)
    }

    pub fn output_dir(&self) -> PathBuf {
        self.output_dir.clone().unwrap_or_else(|| {
            let home = dirs::home_dir().unwrap_or_default();
            // In a Flatpak with no Videos folder set up on the PC, ~/Videos is
            // a throwaway in-memory folder. The app's own data folder is kept.
            let fallback = if crate::ui::in_flatpak() {
                dirs::data_dir().unwrap_or(home)
            } else {
                home.join("Videos")
            };
            dirs::video_dir().unwrap_or(fallback).join("PhosphorReact")
        })
    }
}
