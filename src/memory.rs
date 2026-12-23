// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Dennis Walter Godowsky
//! Keep memory flat over many takes. Video frames are megabytes each, and
//! glibc by default learns to keep blocks that size for itself: twelve short
//! recordings left the app holding over 4 GB it wasn't using.

#[cfg(target_env = "gnu")]
mod imp {
    use std::ffi::c_int;
    extern "C" {
        fn mallopt(param: c_int, value: c_int) -> c_int;
        fn malloc_trim(pad: usize) -> c_int;
    }
    const M_MMAP_THRESHOLD: c_int = -3;

    pub fn settle() {
        // SAFETY: plain glibc calls; called once before any thread starts.
        unsafe { mallopt(M_MMAP_THRESHOLD, 1 << 20) };
    }
    pub fn give_back() {
        // SAFETY: thread-safe in glibc.
        unsafe { malloc_trim(0) };
    }
}

#[cfg(not(target_env = "gnu"))]
mod imp {
    pub fn settle() {}
    pub fn give_back() {}
}

/// At start: blocks of 1 MB and up go straight back to the system when freed.
pub fn settle() {
    imp::settle();
}

/// After a take: return what the encoder left behind.
pub fn give_back() {
    imp::give_back();
}
