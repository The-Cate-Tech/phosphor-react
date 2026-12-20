// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Dennis Walter Godowsky
//! The desktop's own screen/window picker (xdg-desktop-portal ScreenCast).
//! Works the same on GNOME and KDE Wayland. Phosphor React never sees more
//! than the one screen or window you pick.

use ashpd::desktop::screencast::{
    CursorMode, Screencast, SelectSourcesOptions, SourceType,
};
use ashpd::desktop::{PersistMode, Session};
use std::os::fd::{IntoRawFd, OwnedFd};

/// A live screencast. Dropping it ends the session.
pub struct ScreenShare {
    fd: OwnedFd,
    pub node_id: u32,
    pub size: Option<(i32, i32)>,
    pub restore_token: Option<String>,
    pub is_window: bool,
    _session: Session<Screencast>,
    _proxy: Screencast,
}

impl ScreenShare {
    /// A fresh copy of the PipeWire remote fd for one pipewiresrc. The source
    /// takes ownership and closes it, so every pipeline gets its own copy.
    pub fn dup_fd(&self) -> Option<i32> {
        self.fd.try_clone().ok().map(IntoRawFd::into_raw_fd)
    }
}

pub async fn pick(restore_token: Option<String>, show_cursor: bool) -> Result<ScreenShare, String> {
    let proxy = Screencast::new().await.map_err(|e| format!("Screen portal unavailable: {e}"))?;
    let session = proxy
        .create_session(Default::default())
        .await
        .map_err(|e| e.to_string())?;
    let cursor = if show_cursor { CursorMode::EMBEDDED } else { CursorMode::HIDDEN };
    proxy
        .select_sources(
            &session,
            SelectSourcesOptions::default()
                .set_cursor_mode(cursor)
                .set_sources(SourceType::MONITOR | SourceType::WINDOW)
                .set_multiple(false)
                .set_restore_token(restore_token.as_deref())
                .set_persist_mode(PersistMode::ExplicitlyRevoked),
        )
        .await
        .map_err(|e| e.to_string())?;
    let streams = proxy
        .start(&session, None, Default::default())
        .await
        .map_err(|e| e.to_string())?
        .response()
        .map_err(|_| "Screen picking was cancelled.".to_string())?;
    let stream = streams.streams().first().ok_or("No screen or window was picked.")?.clone();
    let fd = proxy
        .open_pipe_wire_remote(&session, Default::default())
        .await
        .map_err(|e| e.to_string())?;
    Ok(ScreenShare {
        fd,
        node_id: stream.pipe_wire_node_id(),
        size: stream.size(),
        restore_token: streams.restore_token().map(str::to_string),
        is_window: stream.source_type() == Some(SourceType::WINDOW),
        _session: session,
        _proxy: proxy,
    })
}
