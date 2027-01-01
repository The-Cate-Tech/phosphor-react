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

/// Why picking a screen failed, in words a person can act on.
#[derive(Debug, PartialEq, Eq)]
pub enum Why {
    Cancelled,
    /// The desktop has no screen sharing service; the text says what to do.
    Missing(String),
    Other(String),
}

pub fn explain(err: &str) -> Why {
    explain_for(
        err,
        &std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default(),
        &std::env::var("XDG_SESSION_TYPE").unwrap_or_default(),
        crate::encoders::distro(),
    )
}

pub fn explain_for(err: &str, desktop: &str, session: &str, distro: crate::encoders::Distro) -> Why {
    use crate::encoders::Distro;
    let low = err.to_lowercase();
    if low.contains("cancel") {
        return Why::Cancelled;
    }
    let missing = ["serviceunknown", "namehasnoowner", "unknownmethod", "unknowninterface", "no such interface", "portal unavailable", "not found"]
        .iter()
        .any(|m| low.contains(m));
    if !missing {
        return Why::Other(format!("The desktop wouldn't share the screen: {err}"));
    }
    let desk = desktop.to_uppercase();
    if desk.contains("KDE") && session == "x11" {
        return Why::Missing(
            "Plasma can only share the screen in a Wayland session. Log out, choose \u{201c}Plasma (Wayland)\u{201d} on the login screen, and try again."
                .into(),
        );
    }
    let part = if desk.contains("KDE") {
        "xdg-desktop-portal-kde"
    } else if desk.contains("GNOME") {
        "xdg-desktop-portal-gnome"
    } else {
        "xdg-desktop-portal-gtk"
    };
    let install = match distro {
        Distro::Rpm => format!("sudo dnf install xdg-desktop-portal {part}"),
        Distro::Debian => format!("sudo apt install xdg-desktop-portal {part}"),
        Distro::Arch => format!("sudo pacman -S xdg-desktop-portal {part}"),
    };
    let which = if desk.contains("KDE") || desk.contains("GNOME") {
        String::new()
    } else {
        " (other desktops have their own part, such as xdg-desktop-portal-wlr or -hyprland)".to_string()
    };
    Why::Missing(format!(
        "Phosphor React asks the desktop for the screen, and this desktop isn't answering. The part that does it is missing or not running{which}.\n\nIn a terminal:\n{install}\n\nThen log out and back in."
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encoders::Distro;

    #[test]
    fn a_missing_portal_says_what_to_install_for_this_desktop() {
        let e = "Screen portal unavailable: org.freedesktop.DBus.Error.ServiceUnknown: The name is not activatable";
        match explain_for(e, "KDE", "wayland", Distro::Rpm) {
            Why::Missing(m) => assert!(m.contains("sudo dnf install xdg-desktop-portal xdg-desktop-portal-kde"), "{m}"),
            w => panic!("{w:?}"),
        }
        match explain_for("org.freedesktop.DBus.Error.UnknownMethod: No such interface", "ubuntu:GNOME", "wayland", Distro::Debian) {
            Why::Missing(m) => assert!(m.contains("sudo apt install xdg-desktop-portal xdg-desktop-portal-gnome"), "{m}"),
            w => panic!("{w:?}"),
        }
        assert!(matches!(explain_for(e, "KDE", "x11", Distro::Rpm), Why::Missing(m) if m.contains("Wayland session")));
        assert!(matches!(explain_for(e, "sway", "wayland", Distro::Arch), Why::Missing(m) if m.contains("-wlr")));
    }

    #[test]
    fn cancelling_is_not_an_error_and_the_rest_is_passed_on() {
        assert_eq!(explain_for("Screen picking was cancelled.", "GNOME", "wayland", Distro::Rpm), Why::Cancelled);
        assert_eq!(explain_for("Portal request didn't succeed: Cancelled", "GNOME", "wayland", Distro::Rpm), Why::Cancelled);
        assert!(matches!(explain_for("something odd", "GNOME", "wayland", Distro::Rpm), Why::Other(m) if m.contains("something odd")));
    }
}
