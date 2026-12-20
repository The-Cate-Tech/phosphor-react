// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Dennis Walter Godowsky
//! CPU and GPU load for the status bar, so encoder comparisons show their cost.
//! Read locally from /proc and /sys; NVIDIA cards are asked with nvidia-smi
//! (part of the driver) when it is installed. Nothing leaves the machine.

use std::process::Command;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::Arc;

#[derive(Default)]
pub struct Cpu {
    last: Option<(u64, u64)>,
}

impl Cpu {
    /// Percent busy since the previous call.
    pub fn sample(&mut self) -> Option<f64> {
        let s = std::fs::read_to_string("/proc/stat").ok()?;
        let line = s.lines().next()?;
        let v: Vec<u64> = line.split_whitespace().skip(1).filter_map(|x| x.parse().ok()).collect();
        if v.len() < 5 {
            return None;
        }
        let idle = v[3] + v[4];
        let total: u64 = v.iter().sum();
        let out = self.last.map(|(t0, i0)| {
            let dt = total.saturating_sub(t0).max(1) as f64;
            let di = idle.saturating_sub(i0) as f64;
            (1.0 - di / dt) * 100.0
        });
        self.last = Some((total, idle));
        out
    }
}

/// GPU busy percent, refreshed every 2 s on a background thread.
/// -1 = unknown.
pub fn gpu_watch() -> Arc<AtomicI32> {
    let val = Arc::new(AtomicI32::new(-1));
    let v = val.clone();
    std::thread::Builder::new()
        .name("gpu-load".into())
        .spawn(move || loop {
            v.store(read_gpu().unwrap_or(-1), Ordering::Relaxed);
            std::thread::sleep(std::time::Duration::from_secs(2));
        })
        .ok();
    val
}

fn read_gpu() -> Option<i32> {
    // AMD / Intel expose this directly.
    if let Ok(rd) = std::fs::read_dir("/sys/class/drm") {
        for e in rd.flatten() {
            let p = e.path().join("device/gpu_busy_percent");
            if let Ok(s) = std::fs::read_to_string(&p) {
                if let Ok(n) = s.trim().parse() {
                    return Some(n);
                }
            }
        }
    }
    let out = Command::new("nvidia-smi")
        .args(["--query-gpu=utilization.gpu", "--format=csv,noheader,nounits"])
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout).lines().next()?.trim().parse().ok()
}
