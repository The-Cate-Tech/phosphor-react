// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Dennis Walter Godowsky
//! Phosphor React: a hop-on split-screen recorder for demo and reaction videos.
//!
//!   phosphor-react              open the app
//!   phosphor-react --selftest   offline checks + a short synthetic recording
//!   phosphor-react --diagnostics  print what GStreamer pieces are installed
//!   phosphor-react --engine-test  drive the real pipeline with test sources
//!   phosphor-react --version

mod clap;
mod config;
mod devices;
mod diagnostics;
mod encoders;
mod engine;
mod hardware;
mod layout;
mod memory;
mod portal;
mod remux;
mod sysload;
mod theme;
mod ui;

use adw::prelude::*;

/// Shown under the name in the title bar and in About.
pub const BYLINE: &str = "Dennis Godowsky, a.k.a. Cate-Tech";

pub const APP_ID: &str = "io.github.the_cate_tech.PhosphorReact";

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let flag = args.get(1).map(String::as_str);
    match flag {
        Some("--version") => {
            println!("phosphor-react {}", env!("CARGO_PKG_VERSION"));
            return std::process::ExitCode::SUCCESS;
        }
        Some("--help") | Some("-h") => {
            println!("phosphor-react [--selftest | --diagnostics | --version]");
            return std::process::ExitCode::SUCCESS;
        }
        _ => {}
    }
    memory::settle();
    if let Err(e) = gst::init() {
        eprintln!("GStreamer failed to start: {e}");
        return std::process::ExitCode::FAILURE;
    }
    match flag {
        Some("--selftest") => return std::process::ExitCode::from(diagnostics::selftest() as u8),
        Some("--layout-shots") => {
            let dir = std::path::PathBuf::from(args.get(2).cloned().unwrap_or_else(|| "layout-shots".into()));
            return std::process::ExitCode::from(diagnostics::layout_shots(&dir) as u8);
        }
        Some("--engine-test") => return std::process::ExitCode::from(diagnostics::engine_test() as u8),
        Some("--diagnostics") => {
            print!("{}", diagnostics::report());
            return std::process::ExitCode::SUCCESS;
        }
        _ => {}
    }
    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_activate(ui::build);
    // GTK must not see our own flags.
    let code = app.run_with_args(&args[..1]);
    code.into()
}
