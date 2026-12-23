// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Dennis Walter Godowsky
//! The desktop's own screen/window picker (xdg-desktop-portal ScreenCast).
//! Works the same on GNOME and KDE Wayland. Phosphor React never sees more
//! than the one screen or window you pick.

use ashpd::desktop::screencast::{
    CursorMode, Screencast, SelectSourcesOptions, SourceType,
};
use ashpd::desktop::{PersistMode, Session};
use futures_core::Stream;
use std::os::fd::{AsRawFd, OwnedFd};
use std::rc::Rc;

/// A live screencast. Dropping it closes the portal session, so the desktop's
/// "screen is being shared" indicator goes away and shares never pile up
/// (ashpd's own Session does not do this on drop).
pub struct ScreenShare {
    fd: OwnedFd,
    pub node_id: u32,
    pub size: Option<(i32, i32)>,
    pub restore_token: Option<String>,
    pub is_window: bool,
    session: Rc<Session<Screencast>>,
}

impl ScreenShare {
    /// The PipeWire remote. pipewiresrc duplicates it and never closes ours,
    /// so it stays owned here for the whole share.
    pub fn fd(&self) -> i32 {
        self.fd.as_raw_fd()
    }

    /// Resolves when the desktop ends the share (its Stop button, or the
    /// picked window was closed).
    pub fn closed(&self) -> impl std::future::Future<Output = ()> + 'static {
        // Holds the session only weakly between polls is not possible with
        // ashpd's borrowed stream, so keep it here; ScreenShare's Drop still
        // closes the portal session, which ends this future's stream.
        let s = self.session.clone();
        async move {
            match s.receive_closed().await {
                Ok(st) => {
                    let mut st = std::pin::pin!(st);
                    // None = the connection went away; never report that as a stop.
                    if std::future::poll_fn(|cx| st.as_mut().poll_next(cx)).await.is_none() {
                        std::future::pending::<()>().await;
                    }
                }
                Err(_) => std::future::pending::<()>().await,
            }
        }
    }
}

impl Drop for ScreenShare {
    fn drop(&mut self) {
        let s = self.session.clone();
        gtk::glib::spawn_future_local(async move {
            let _ = s.close().await;
        });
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
        session: Rc::new(session),
    })
}
