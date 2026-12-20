// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Dennis Walter Godowsky
//! Clap sync. During a test take the engine collects the raw mic peak level
//! every 10 ms and a tiny greyscale copy of every camera frame, both stamped
//! with pipeline running time. One clap is a sharp audio spike and, on camera,
//! a burst of hand motion that stops at contact. The gap between the two is
//! the camera's lag behind the mic.
//!
//! This is an estimate (one frame at 30 fps is 33 ms), so the UI shows it and
//! asks before applying it, and the A/V offset can still be nudged by hand.

/// Mic peak in dBFS at a running time (ns).
#[derive(Clone, Copy, Debug)]
pub struct AudioPoint {
    pub t_ns: u64,
    pub peak_db: f64,
}

/// Mean absolute difference from the previous frame (0..255) at a running time.
#[derive(Clone, Copy, Debug)]
pub struct MotionPoint {
    pub t_ns: u64,
    pub energy: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClapResult {
    /// Positive: the camera lags the mic by this much, so the mic must be
    /// delayed. Negative: the mic lags, so the camera must be delayed.
    pub offset_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClapError {
    NoClapHeard,
    NoMotionSeen,
}

impl std::fmt::Display for ClapError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ClapError::NoClapHeard => write!(f, "No clap heard. Clap once, loudly, in front of the camera."),
            ClapError::NoMotionSeen => write!(f, "Heard the clap but didn't see it. Clap where the camera can see your hands."),
        }
    }
}

/// Mean absolute difference between two equal-size greyscale frames.
pub fn frame_energy(prev: &[u8], cur: &[u8]) -> f64 {
    if prev.len() != cur.len() || cur.is_empty() {
        return 0.0;
    }
    let sum: u64 = prev.iter().zip(cur).map(|(a, b)| a.abs_diff(*b) as u64).sum();
    sum as f64 / cur.len() as f64
}

/// The clap is the loudest moment; its onset is the first 10 ms block within
/// 6 dB of that peak. It must also stand well above the room (median).
pub fn audio_onset(points: &[AudioPoint]) -> Option<u64> {
    if points.len() < 10 {
        return None;
    }
    let max = points.iter().map(|p| p.peak_db).fold(f64::MIN, f64::max);
    let mut sorted: Vec<f64> = points.iter().map(|p| p.peak_db).collect();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let median = sorted[sorted.len() / 2];
    if max < -30.0 || max - median < 15.0 {
        return None;
    }
    points.iter().find(|p| p.peak_db >= max - 6.0).map(|p| p.t_ns)
}

pub fn analyse(audio: &[AudioPoint], motion: &[MotionPoint]) -> Result<ClapResult, ClapError> {
    let ta = audio_onset(audio).ok_or(ClapError::NoClapHeard)?;
    // Look for the motion burst within ±600 ms of the sound.
    const WINDOW: u64 = 600_000_000;
    let near: Vec<&MotionPoint> = motion
        .iter()
        .filter(|m| m.t_ns + WINDOW >= ta && m.t_ns <= ta + WINDOW)
        .collect();
    let (k, peak) = near
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.energy.partial_cmp(&b.1.energy).unwrap())
        .map(|(i, m)| (i, m.energy))
        .ok_or(ClapError::NoMotionSeen)?;
    let baseline = {
        let mut e: Vec<f64> = motion.iter().map(|m| m.energy).collect();
        e.sort_by(|a, b| a.partial_cmp(b).unwrap());
        e.get(e.len() / 2).copied().unwrap_or(0.0)
    };
    if peak < 4.0 || peak < baseline * 3.0 {
        return Err(ClapError::NoMotionSeen);
    }
    // Contact: the hands stop. Take the first frame after the peak whose
    // motion has halved; the clap happened between it and the frame before.
    let tv = match near[k + 1..].iter().position(|m| m.energy < peak * 0.5) {
        Some(j) => {
            let after = near[k + 1 + j].t_ns;
            let before = near[k + j].t_ns;
            (after + before) / 2
        }
        None => near[k].t_ns,
    };
    let offset = (tv as i64 - ta as i64) / 1_000_000;
    Ok(ClapResult { offset_ms: offset.clamp(-500, 500) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synth(clap_audio_ms: u64, clap_video_ms: u64) -> (Vec<AudioPoint>, Vec<MotionPoint>) {
        let audio = (0..300)
            .map(|i| {
                let t = i * 10;
                let db = if t >= clap_audio_ms && t < clap_audio_ms + 30 { -3.0 } else { -50.0 };
                AudioPoint { t_ns: t * 1_000_000, peak_db: db }
            })
            .collect();
        // 30 fps: hands move for 4 frames before contact, then stop.
        let motion = (0..90)
            .map(|i| {
                let t = i * 33;
                let e = if t + 132 >= clap_video_ms && t < clap_video_ms { 40.0 } else { 1.0 };
                MotionPoint { t_ns: t * 1_000_000, energy: e }
            })
            .collect();
        (audio, motion)
    }

    #[test]
    fn camera_lag_is_positive() {
        let (a, m) = synth(1000, 1080);
        let r = analyse(&a, &m).unwrap();
        assert!((r.offset_ms - 80).abs() <= 40, "{r:?}");
    }

    #[test]
    fn silence_is_an_error() {
        let a: Vec<AudioPoint> =
            (0..100).map(|i| AudioPoint { t_ns: i * 10_000_000, peak_db: -55.0 }).collect();
        assert_eq!(analyse(&a, &[]), Err(ClapError::NoClapHeard));
    }

    #[test]
    fn energy_of_identical_frames_is_zero() {
        assert_eq!(frame_energy(&[5, 6, 7], &[5, 6, 7]), 0.0);
        assert_eq!(frame_energy(&[0, 0], &[10, 20]), 15.0);
    }
}
