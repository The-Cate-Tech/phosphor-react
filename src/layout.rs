// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Dennis Walter Godowsky
//! Canvas math. Everything here is plain arithmetic with no GStreamer or GTK,
//! so it is unit-tested and run by `--selftest`.
//!
//! The canvas is always 1920x1080. There are four fixed layouts and no free
//! resizing (DECISIONS.md #3).

pub const CANVAS_W: i32 = 1920;
pub const CANVAS_H: i32 = 1080;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    /// Camera on the left 480 px, screen on the right 1440 px.
    React,
    /// Screen full frame, camera box in the bottom-right corner.
    Demo,
    /// Camera full frame.
    Cam,
    /// 960 | 960.
    Split,
}

impl Layout {
    pub const ALL: [Layout; 4] = [Layout::React, Layout::Demo, Layout::Cam, Layout::Split];

    pub fn id(self) -> &'static str {
        match self {
            Layout::React => "react",
            Layout::Demo => "demo",
            Layout::Cam => "cam",
            Layout::Split => "split",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Layout::React => "React",
            Layout::Demo => "Demo",
            Layout::Cam => "Cam",
            Layout::Split => "Split",
        }
    }

    pub fn from_id(id: &str) -> Layout {
        Layout::ALL.into_iter().find(|l| l.id() == id).unwrap_or(Layout::React)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect { x, y, w, h }
    }
}

/// Where each source goes for a layout. `None` means the source is hidden.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Regions {
    pub camera: Option<Rect>,
    /// The area the screen is fitted (letterboxed) into, not its final size.
    pub screen_area: Option<Rect>,
    /// True when the camera is drawn over the screen (Demo's corner box).
    pub camera_on_top: bool,
}

/// Size and margin of Demo's corner camera box (16:9, a quarter of the width).
pub const DEMO_CAM_W: i32 = 480;
pub const DEMO_CAM_H: i32 = 270;
pub const DEMO_MARGIN: i32 = 32;

pub fn regions(layout: Layout) -> Regions {
    match layout {
        Layout::React => Regions {
            camera: Some(Rect::new(0, 0, 480, CANVAS_H)),
            screen_area: Some(Rect::new(480, 0, 1440, CANVAS_H)),
            camera_on_top: false,
        },
        Layout::Demo => Regions {
            camera: Some(Rect::new(
                CANVAS_W - DEMO_CAM_W - DEMO_MARGIN,
                CANVAS_H - DEMO_CAM_H - DEMO_MARGIN,
                DEMO_CAM_W,
                DEMO_CAM_H,
            )),
            screen_area: Some(Rect::new(0, 0, CANVAS_W, CANVAS_H)),
            camera_on_top: true,
        },
        Layout::Cam => Regions {
            camera: Some(Rect::new(0, 0, CANVAS_W, CANVAS_H)),
            screen_area: None,
            camera_on_top: false,
        },
        Layout::Split => Regions {
            camera: Some(Rect::new(0, 0, 960, CANVAS_H)),
            screen_area: Some(Rect::new(960, 0, 960, CANVAS_H)),
            camera_on_top: false,
        },
    }
}

fn even(v: f64) -> i32 {
    let r = v.round() as i32;
    r - (r & 1)
}

/// Letterbox a source of `src_w x src_h` inside `area`, centred, keeping its
/// shape. Sizes are rounded to even numbers so 4:2:0 video stays clean.
pub fn fit(src_w: i32, src_h: i32, area: Rect) -> Rect {
    if src_w <= 0 || src_h <= 0 {
        return area;
    }
    let scale = (area.w as f64 / src_w as f64).min(area.h as f64 / src_h as f64);
    let w = even(src_w as f64 * scale).min(area.w);
    let h = even(src_h as f64 * scale).min(area.h);
    Rect::new(area.x + (area.w - w) / 2, area.y + (area.h - h) / 2, w, h)
}

/// How a lens's image covers the sensor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Coverage {
    /// Full-frame lens: use the whole image.
    FullFrame,
    /// Super 35 / APS-C lens on a full-frame body that is NOT in crop mode:
    /// cut away the vignette by taking the centre 1/1.5 of the frame.
    S35OnFullFrame,
}

pub const S35_CROP: f64 = 1.5;

impl Coverage {
    #[allow(dead_code)] // used by tests and kept for config writers
    pub fn id(self) -> &'static str {
        match self {
            Coverage::FullFrame => "full-frame",
            Coverage::S35OnFullFrame => "s35-on-ff",
        }
    }
    pub fn from_id(id: &str) -> Coverage {
        if id == "s35-on-ff" {
            Coverage::S35OnFullFrame
        } else {
            Coverage::FullFrame
        }
    }
}

/// What the camera branch needs to know about the lens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LensGeom {
    /// Horizontal squeeze, 1.00 = spherical.
    pub squeeze: f64,
    pub coverage: Coverage,
    /// The camera already stretched the image (don't stretch it twice).
    pub already_desqueezed: bool,
}

impl Default for LensGeom {
    fn default() -> Self {
        LensGeom { squeeze: 1.0, coverage: Coverage::FullFrame, already_desqueezed: false }
    }
}

/// Pixels to cut from each edge of the raw camera frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Crop {
    pub left: i32,
    pub right: i32,
    pub top: i32,
    pub bottom: i32,
}

/// Camera crop for a target box. The idea: never stretch the frame by hand.
/// Crop the *squeezed* frame to the region that, once stretched by the squeeze
/// factor, has exactly the box's shape; the compositor then scales that region
/// to the box, and the scaling *is* the desqueeze.
pub fn camera_crop(frame_w: i32, frame_h: i32, lens: LensGeom, box_w: i32, box_h: i32) -> Crop {
    if frame_w <= 0 || frame_h <= 0 || box_w <= 0 || box_h <= 0 {
        return Crop::default();
    }
    let s = if lens.already_desqueezed { 1.0 } else { lens.squeeze.clamp(1.0, 2.5) };
    let (mut rw, mut rh) = (frame_w as f64, frame_h as f64);
    if lens.coverage == Coverage::S35OnFullFrame {
        rw /= S35_CROP;
        rh /= S35_CROP;
    }
    let target = box_w as f64 / box_h as f64;
    let stretched = rw * s / rh;
    if stretched > target {
        rw = target * rh / s;
    } else {
        rh = rw * s / target;
    }
    let rw = even(rw).max(2).min(frame_w);
    let rh = even(rh).max(2).min(frame_h);
    // Even offsets too, or 4:2:0 / 4:2:2 colour lands half a sample off.
    let left = ((frame_w - rw) / 2) & !1;
    let top = ((frame_h - rh) / 2) & !1;
    Crop { left, right: frame_w - rw - left, top, bottom: frame_h - rh - top }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_stay_on_canvas() {
        for l in Layout::ALL {
            let r = regions(l);
            for rect in [r.camera, r.screen_area].into_iter().flatten() {
                assert!(rect.x >= 0 && rect.y >= 0);
                assert!(rect.x + rect.w <= CANVAS_W && rect.y + rect.h <= CANVAS_H, "{l:?}");
            }
        }
    }

    #[test]
    fn react_split_is_quarter() {
        let r = regions(Layout::React);
        assert_eq!(r.camera.unwrap().w, 480);
        assert_eq!(r.screen_area.unwrap().w, 1440);
    }

    #[test]
    fn letterbox_16x9_in_react() {
        let a = regions(Layout::React).screen_area.unwrap();
        let f = fit(2560, 1440, a);
        assert_eq!((f.w, f.h), (1440, 810));
        assert_eq!((f.x, f.y), (480, 135));
    }

    #[test]
    fn spherical_crop_for_react_pane() {
        // 1920x1080 camera into 480x1080: keep a 480x1080 centre column.
        let c = camera_crop(1920, 1080, LensGeom::default(), 480, 1080);
        assert_eq!(c.left + c.right, 1440);
        assert_eq!(c.top + c.bottom, 0);
    }

    #[test]
    fn anamorphic_full_frame_box_crops_sides() {
        // 1.6x on 16:9 = 2.84:1 stretched; a 16:9 box keeps 1920/1.6*... width.
        let lens = LensGeom { squeeze: 1.6, ..Default::default() };
        let c = camera_crop(1920, 1080, lens, 1920, 1080);
        let kept_w = 1920 - c.left - c.right;
        // kept_w * 1.6 / 1080 should be ~16/9
        let aspect = kept_w as f64 * 1.6 / 1080.0;
        assert!((aspect - 16.0 / 9.0).abs() < 0.01, "{aspect}");
    }

    #[test]
    fn already_desqueezed_is_spherical() {
        let lens = LensGeom { squeeze: 1.8, already_desqueezed: true, ..Default::default() };
        assert_eq!(camera_crop(1920, 1080, lens, 1920, 1080), Crop::default());
    }

    #[test]
    fn s35_crops_vignette_first() {
        let lens = LensGeom { coverage: Coverage::S35OnFullFrame, ..Default::default() };
        let c = camera_crop(1920, 1080, lens, 1920, 1080);
        assert_eq!(1920 - c.left - c.right, 1280);
        assert_eq!(1080 - c.top - c.bottom, 720);
    }
}
