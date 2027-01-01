// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Dennis Walter Godowsky
//! The window. One screen: preview on the left, four layout buttons, Test and
//! Record under it, sources and output settings on the right, live stats at
//! the bottom. No scenes, no dragging, no resizing panes.

use adw::prelude::*;
use gst::prelude::*;
use gtk::{gdk, gio, glib};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::config::{Config, LensProfile};
use crate::devices::{self, Camera, Mic};
use crate::encoders::{self, Codec, Quality};
use crate::hardware::{self, Fix};
use crate::engine::{self, Engine, Event, Mode, Part, Plan, Problem};
use crate::layout::{Coverage, Layout};
use crate::portal::ScreenShare;
use crate::remux::{self, Target};
use crate::sysload::{self, Cpu};
use crate::theme::{Look, Themer};
use crate::APP_ID;

static QUIT_ASKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

const TEST_SECONDS: u32 = 10;
/// Stop by itself while there's still room to close the file.
const DISK_STOP_BYTES: u64 = 300 * 1024 * 1024;
const SNAPS: [f64; 6] = [1.25, 1.33, 1.5, 1.6, 1.8, 2.0];

#[derive(Clone, Debug, PartialEq)]
enum Phase {
    Idle,
    Recording { started: Instant, path: PathBuf },
    Testing { path: PathBuf },
    Finishing { path: PathBuf, test: bool },
    PlayingTest { path: PathBuf },
}

struct Ui {
    win: adw::ApplicationWindow,
    toasts: adw::ToastOverlay,
    /// Says when this PC could record better, with a button to see how.
    banner: adw::Banner,
    picture: gtk::Picture,
    rec_pill: gtk::Label,
    ready: gtk::Label,
    status: gtk::Label,
    record_btn: gtk::Button,
    test_btn: gtk::Button,
    layout_btns: Vec<gtk::ToggleButton>,
    sidebar: gtk::Widget,
    preview_area: gtk::Widget,
    cam_row: adw::ComboRow,
    cam_list: gtk::StringList,
    lens_row: adw::ComboRow,
    lens_list: gtk::StringList,
    mirror_row: adw::SwitchRow,
    screen_row: adw::ActionRow,
    last_screen_btn: gtk::Button,
    folder_row: adw::ActionRow,
    tune_row: adw::ActionRow,
    cursor_row: adw::SwitchRow,
    mic_row: adw::ComboRow,
    mic_list: gtk::StringList,
    mic_meter: gtk::LevelBar,
    desk_row: adw::SwitchRow,
    desk_meter: gtk::LevelBar,
    offset_row: adw::SpinRow,
    codec_row: adw::ComboRow,
    enc_row: adw::ComboRow,
    enc_list: gtk::StringList,
    quality_row: adw::ComboRow,
    fps_row: adw::ComboRow,
    sep_row: adw::SwitchRow,
    mp4_row: adw::SwitchRow,
    mov_row: adw::SwitchRow,
}

struct State {
    cfg: Config,
    cameras: Vec<Camera>,
    mics: Vec<Mic>,
    encs: Vec<encoders::EncoderInfo>,
    screen: Option<ScreenShare>,
    phase: Phase,
    last_clip: Option<PathBuf>,
    cpu: Cpu,
    last_frames: u64,
    clap_offer: Option<Result<crate::clap::ClapResult, crate::clap::ClapError>>,
    /// Sources that failed since the last (re)start, left out of the preview.
    lost: Vec<Part>,
    /// Open the camera with GStreamer's own negotiation (the exact mode failed).
    camera_loose: bool,
    /// Keeps the PC awake and logged in while a take is running.
    inhibit: Option<u32>,
    free: Option<u64>,
    last_dropped: u64,
}

impl State {
    /// The remembered camera, if it's plugged in. USB devices can return as a
    /// different /dev/videoN, so the name is enough when the path moved.
    fn camera(&self) -> Option<&Camera> {
        let path = self.cfg.camera_path.as_deref()?;
        let name = self.cfg.camera_name.as_deref();
        self.cameras
            .iter()
            .find(|c| c.path == path && name.is_none_or(|n| n == c.label))
            .or_else(|| self.cameras.iter().find(|c| Some(c.label.as_str()) == name))
    }

    /// The mic to record: the one picked by hand if it's there, else Phosphor
    /// Mic, else the first one. Never a mic after "None" was chosen.
    fn mic(&self) -> Option<&Mic> {
        let auto = || self.mics.iter().find(|m| m.is_phosphor()).or(self.mics.first());
        match self.cfg.mic_choice.as_str() {
            "none" => None,
            "auto" => auto(),
            n => self.mics.iter().find(|m| m.name == n).or_else(auto),
        }
    }
}

pub struct App {
    ui: Ui,
    st: RefCell<State>,
    engine: RefCell<Engine>,
    events: Rc<RefCell<VecDeque<Event>>>,
    monitor: gst::DeviceMonitor,
    gpu: Arc<AtomicI32>,
    /// True while lists are being refilled, so their "changed" handlers stay quiet.
    updating: Cell<bool>,
    /// The desktop's screen picker is open.
    picking: Cell<bool>,
    /// The window was closed mid-take: finish saving, then really close.
    closing: Cell<bool>,
    /// Files still being saved or converted.
    jobs: Cell<u32>,
    /// Said once per run that the codec isn't the one asked for.
    told_fallback: Cell<bool>,
    /// The share the "no picture from the desktop" check has dealt with, and how far.
    screen_check: Cell<(u64, u8)>,
    /// Counts takes and shares, so a late timer can't act on the next one.
    take: Cell<u64>,
    share: Cell<u64>,
    /// Counts openings of the picker; a stale answer is ignored.
    pick: Cell<u64>,
    ticks: Cell<u32>,
    /// Checking whether a silent camera has come back.
    checking: Cell<bool>,
    _themer: Themer,
    _monitor_watch: RefCell<Option<gst::bus::BusWatchGuard>>,
}

fn db_to_meter(db: f64) -> f64 {
    ((db + 60.0) / 60.0).clamp(0.0, 1.0)
}

fn meter() -> gtk::LevelBar {
    let m = gtk::LevelBar::for_interval(0.0, 1.0);
    m.add_css_class("phosphor-meter");
    for k in ["low", "high", "full"] {
        m.remove_offset_value(Some(k));
    }
    m.add_offset_value("phos-ok", 0.80); // up to -12 dBFS
    m.add_offset_value("phos-hot", 0.95); // up to -3 dBFS
    m.add_offset_value("phos-clip", 1.0);
    m.set_width_request(140);
    m.set_valign(gtk::Align::Center);
    m
}

fn combo(title: &str, items: &[&str]) -> (adw::ComboRow, gtk::StringList) {
    let list = gtk::StringList::new(items);
    let row = adw::ComboRow::builder().title(title).model(&list).build();
    (row, list)
}

fn refill(list: &gtk::StringList, items: &[String]) {
    let refs: Vec<&str> = items.iter().map(String::as_str).collect();
    list.splice(0, list.n_items(), &refs);
}

pub fn in_flatpak() -> bool {
    std::path::Path::new("/.flatpak-info").exists()
}

/// The Record button's icon and words. An icon, not a "●" character: stock
/// Rocky fonts don't have one and would show an empty box.
fn rec_face(b: &gtk::Button, icon: &str, label: &str) {
    match b.child().and_downcast::<adw::ButtonContent>() {
        Some(c) => {
            c.set_icon_name(icon);
            c.set_label(label);
        }
        None => b.set_child(Some(&adw::ButtonContent::builder().icon_name(icon).label(label).build())),
    }
}

fn human_minutes(min: u64) -> String {
    if min >= 120 {
        format!("{} h", min / 60)
    } else {
        format!("{min} min")
    }
}

/// By command (RPM, tarball), or by its menu entry (AppImage, Flatpak).
fn launch_phosphor_mic() -> bool {
    use std::ffi::OsStr;
    if glib::find_program_in_path("phosphor-mic").is_some() {
        return gio::Subprocess::newv(&[OsStr::new("phosphor-mic")], gio::SubprocessFlags::NONE).is_ok();
    }
    gio::AppInfo::all()
        .into_iter()
        .find(|i| i.id().is_some_and(|id| id.contains("PhosphorMic")))
        .is_some_and(|i| i.launch(&[], gio::AppLaunchContext::NONE).is_ok())
}

pub fn build(app: &adw::Application) {
    // Started again while running: show the window that's there. A second one
    // would fight over the camera.
    if let Some(w) = app.windows().first() {
        w.present();
        return;
    }
    let themer = Themer::install();
    themer.apply(Look::PhosphorModern);
    let cfg = Config::load();

    // ---------- preview ----------
    let picture = gtk::Picture::new();
    picture.set_content_fit(gtk::ContentFit::Contain);
    picture.set_hexpand(true);
    picture.set_vexpand(true);
    let frame = gtk::AspectFrame::new(0.5, 0.5, 16.0 / 9.0, false);
    frame.set_child(Some(&picture));
    picture.add_css_class("preview-frame");
    picture.set_overflow(gtk::Overflow::Hidden);
    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&frame));
    let rec_pill = gtk::Label::new(Some("PREVIEW"));
    rec_pill.add_css_class("rec-pill");
    rec_pill.set_halign(gtk::Align::Start);
    rec_pill.set_valign(gtk::Align::Start);
    rec_pill.set_margin_start(12);
    rec_pill.set_margin_top(12);
    overlay.add_overlay(&rec_pill);
    let ready = gtk::Label::new(Some("…"));
    ready.add_css_class("rec-pill");
    ready.set_halign(gtk::Align::End);
    ready.set_valign(gtk::Align::Start);
    ready.set_margin_end(12);
    ready.set_margin_top(12);
    ready.set_wrap(true);
    ready.set_max_width_chars(48);
    overlay.add_overlay(&ready);

    // ---------- control row ----------
    let layouts = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    layouts.add_css_class("linked");
    let mut layout_btns: Vec<gtk::ToggleButton> = Vec::new();
    for (i, l) in Layout::ALL.iter().enumerate() {
        let b = gtk::ToggleButton::with_label(l.label());
        b.set_tooltip_text(Some(&format!("{} layout (Alt+{})", l.label(), i + 1)));
        if let Some(first) = layout_btns.first() {
            b.set_group(Some(first));
        }
        layouts.append(&b);
        layout_btns.push(b);
    }
    let test_btn = gtk::Button::with_label("Test");
    test_btn.set_tooltip_text(Some("10-second test take, played straight back (Ctrl+T)"));
    let record_btn = gtk::Button::new();
    rec_face(&record_btn, "media-record-symbolic", "Record");
    record_btn.add_css_class("rec-button");
    record_btn.add_css_class("pill");
    record_btn.set_tooltip_text(Some("Start / stop recording (Ctrl+R)"));
    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    let controls = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    controls.append(&layouts);
    controls.append(&spacer);
    controls.append(&test_btn);
    controls.append(&record_btn);

    let left = gtk::Box::new(gtk::Orientation::Vertical, 10);
    left.set_margin_start(12);
    left.set_margin_end(6);
    left.set_margin_top(12);
    left.set_margin_bottom(6);
    left.set_hexpand(true);
    // Toasts sit over the preview, never over Record and Stop.
    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&overlay));
    toasts.set_vexpand(true);
    left.append(&toasts);
    left.append(&controls);

    // ---------- sidebar ----------
    let page = adw::PreferencesPage::new();

    let g_cam = adw::PreferencesGroup::builder().title("Camera / capture card").build();
    let (cam_row, cam_list) = combo("Camera", &["None"]);
    let (lens_row, lens_list) = combo("Lens", &[]);
    let lens_new = gtk::Button::from_icon_name("list-add-symbolic");
    lens_new.set_tooltip_text(Some("New lens profile"));
    lens_new.set_valign(gtk::Align::Center);
    lens_new.add_css_class("flat");
    let lens_edit = gtk::Button::from_icon_name("document-edit-symbolic");
    lens_edit.set_tooltip_text(Some("Edit this lens profile"));
    lens_edit.set_valign(gtk::Align::Center);
    lens_edit.add_css_class("flat");
    lens_row.add_suffix(&lens_edit);
    lens_row.add_suffix(&lens_new);
    let mirror_row = adw::SwitchRow::builder().title("Mirror camera").build();
    g_cam.add(&cam_row);
    g_cam.add(&lens_row);
    g_cam.add(&mirror_row);

    let g_scr = adw::PreferencesGroup::builder().title("Screen").build();
    let screen_row = adw::ActionRow::builder()
        .title("Source")
        .subtitle("Nothing picked yet")
        .build();
    let pick_btn = gtk::Button::with_label("Choose…");
    pick_btn.set_valign(gtk::Align::Center);
    let last_screen_btn = gtk::Button::with_label("Last one");
    last_screen_btn.set_tooltip_text(Some("Share the same screen or window as last time, without the picker"));
    last_screen_btn.set_valign(gtk::Align::Center);
    last_screen_btn.set_visible(cfg.screen_restore_token.is_some());
    screen_row.add_suffix(&last_screen_btn);
    screen_row.add_suffix(&pick_btn);
    let cursor_row = adw::SwitchRow::builder().title("Show mouse pointer").build();
    g_scr.add(&screen_row);
    g_scr.add(&cursor_row);

    let g_aud = adw::PreferencesGroup::builder()
        .title("Audio")
        .description("Baked into the recording. Phosphor Mic is picked automatically when it's running.")
        .build();
    let (mic_row, mic_list) = combo("Microphone", &["None"]);
    let mic_meter = meter();
    let mic_meter_row = adw::ActionRow::builder().title("Mic level").build();
    mic_meter_row.add_suffix(&mic_meter);
    let desk_row = adw::SwitchRow::builder().title("Desktop audio").build();
    let desk_meter = meter();
    desk_row.add_suffix(&desk_meter);
    let tune_row = adw::ActionRow::builder()
        .title("Voice sounds off?")
        .subtitle("Tune it in Phosphor Mic, then run Test again")
        .build();
    let tune_btn = gtk::Button::with_label("Tune");
    tune_btn.set_valign(gtk::Align::Center);
    tune_row.add_suffix(&tune_btn);
    let offset_row = adw::SpinRow::with_range(-500.0, 500.0, 5.0);
    offset_row.set_title("A/V offset (ms)");
    offset_row.set_subtitle("Positive delays the mic. Set it with a clap during Test.");
    g_aud.add(&mic_row);
    g_aud.add(&mic_meter_row);
    g_aud.add(&desk_row);
    g_aud.add(&tune_row);
    g_aud.add(&offset_row);

    let g_out = adw::PreferencesGroup::builder().title("Output").build();
    let codec_labels: Vec<&str> = Codec::ALL.iter().map(|c| c.label()).collect();
    let (codec_row, _) = combo("Codec", &codec_labels);
    let (enc_row, enc_list) = combo("Encoder", &["Auto"]);
    let q_labels: Vec<&str> = Quality::ALL.iter().map(|q| q.label()).collect();
    let (quality_row, _) = combo("Quality", &q_labels);
    let (fps_row, _) = combo("Frame rate", &["30 fps", "60 fps"]);
    let sep_row = adw::SwitchRow::builder()
        .title("Separate audio tracks")
        .subtitle("Voice and desktop on their own tracks, for fixing levels in an editor")
        .build();
    let mov_row = adw::SwitchRow::builder()
        .title("MOV master")
        .subtitle("For an editor that won't import MKV (lossless remux)")
        .build();
    let mp4_row = adw::SwitchRow::builder()
        .title("Also make MP4")
        .subtitle("Phone and browser copy, Opus audio (lossless video remux)")
        .build();
    let folder_row = adw::ActionRow::builder()
        .title("Recordings")
        .subtitle(cfg.output_dir().to_string_lossy().to_string())
        .build();
    let folder_btn = gtk::Button::from_icon_name("folder-open-symbolic");
    folder_btn.set_valign(gtk::Align::Center);
    folder_btn.add_css_class("flat");
    folder_btn.set_tooltip_text(Some("Open the folder"));
    let folder_change = gtk::Button::with_label("Change…");
    folder_change.set_valign(gtk::Align::Center);
    folder_row.add_suffix(&folder_change);
    folder_row.add_suffix(&folder_btn);
    for r in [&codec_row, &enc_row, &quality_row, &fps_row] {
        g_out.add(r);
    }
    g_out.add(&sep_row);
    g_out.add(&mov_row);
    g_out.add(&mp4_row);
    g_out.add(&folder_row);

    page.add(&g_cam);
    page.add(&g_scr);
    page.add(&g_aud);
    page.add(&g_out);
    page.set_width_request(380);

    let main = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    main.append(&left);
    main.append(&page);
    main.set_vexpand(true);

    let status = gtk::Label::new(Some(""));
    status.add_css_class("status-bar");
    status.add_css_class("dim-label");
    status.set_xalign(0.0);
    status.set_ellipsize(gtk::pango::EllipsizeMode::End);

    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.append(&main);
    body.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    body.append(&status);

    // ---------- header ----------
    let header = adw::HeaderBar::new();
    header.set_title_widget(Some(&adw::WindowTitle::new(
        "Phosphor React",
        &format!("{} · By {}", env!("CARGO_PKG_VERSION"), crate::BYLINE),
    )));
    let menu = gio::Menu::new();
    menu.append(Some("Play last clip"), Some("app.play-last"));
    menu.append(Some("Open recordings folder"), Some("app.open-folder"));
    menu.append(Some("Recording hardware"), Some("app.hardware"));
    menu.append(Some("Diagnostics"), Some("app.diagnostics"));
    menu.append(Some("About Phosphor React"), Some("app.about"));
    let menu_btn = gtk::MenuButton::builder()
        .icon_name("open-menu-symbolic")
        .menu_model(&menu)
        .build();
    let mini_btn = gtk::ToggleButton::builder()
        .icon_name("view-restore-symbolic")
        .tooltip_text("Mini mode: just the controls, so you can work while recording (Ctrl+M)")
        .build();
    header.pack_end(&menu_btn);
    header.pack_end(&mini_btn);
    let banner = adw::Banner::new("");
    banner.set_button_label(Some("Show me"));
    banner.set_action_name(Some("app.hardware"));
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&header);
    tv.add_top_bar(&banner);
    tv.set_content(Some(&body));

    let win = adw::ApplicationWindow::builder()
        .application(app)
        .title("Phosphor React")
        .icon_name(APP_ID)
        .default_width(1400)
        .default_height(860)
        .content(&tv)
        .build();

    let events: Rc<RefCell<VecDeque<Event>>> = Rc::new(RefCell::new(VecDeque::new()));
    let ev2 = events.clone();
    let engine = Engine::new(Rc::new(move |e| ev2.borrow_mut().push_back(e)));

    let monitor = devices::monitor();
    let _ = monitor.start();

    let app_rc = Rc::new(App {
        ui: Ui {
            win: win.clone(),
            toasts,
            banner: banner.clone(),
            picture,
            rec_pill,
            ready,
            status,
            record_btn: record_btn.clone(),
            test_btn: test_btn.clone(),
            layout_btns: layout_btns.clone(),
            sidebar: page.clone().upcast(),
            preview_area: overlay.clone().upcast(),
            cam_row: cam_row.clone(),
            cam_list,
            lens_row: lens_row.clone(),
            lens_list,
            mirror_row: mirror_row.clone(),
            screen_row,
            last_screen_btn: last_screen_btn.clone(),
            folder_row,
            tune_row,
            cursor_row: cursor_row.clone(),
            mic_row: mic_row.clone(),
            mic_list,
            mic_meter,
            desk_row: desk_row.clone(),
            desk_meter,
            offset_row: offset_row.clone(),
            codec_row: codec_row.clone(),
            enc_row: enc_row.clone(),
            enc_list,
            quality_row: quality_row.clone(),
            fps_row: fps_row.clone(),
            sep_row: sep_row.clone(),
            mp4_row: mp4_row.clone(),
            mov_row: mov_row.clone(),
        },
        st: RefCell::new(State {
            cfg,
            cameras: Vec::new(),
            mics: Vec::new(),
            encs: Vec::new(),
            screen: None,
            phase: Phase::Idle,
            last_clip: None,
            cpu: Cpu::default(),
            last_frames: 0,
            clap_offer: None,
            lost: Vec::new(),
            camera_loose: false,
            inhibit: None,
            free: None,
            last_dropped: 0,
        }),
        engine: RefCell::new(engine),
        events,
        monitor,
        gpu: sysload::gpu_watch(),
        updating: Cell::new(true),
        picking: Cell::new(false),
        closing: Cell::new(false),
        jobs: Cell::new(0),
        told_fallback: Cell::new(false),
        screen_check: Cell::new((0, 0)),
        take: Cell::new(0),
        share: Cell::new(0),
        pick: Cell::new(0),
        ticks: Cell::new(0),
        checking: Cell::new(false),
        _themer: themer,
        _monitor_watch: RefCell::new(None),
    });

    app_rc.load_widgets_from_config();
    app_rc.refresh_devices();
    app_rc.refresh_encoders();
    app_rc.updating.set(false);
    app_rc.connect_signals(&lens_new, &lens_edit, &tune_btn, &folder_btn, &mini_btn);
    app_rc.install_actions(app, &mini_btn);
    app_rc.start_timers();
    app_rc.watch_devices();
    app_rc.restart_preview();
    app_rc.update_banner();
    // Try each encoder once, off the UI thread: one that is listed but can't
    // start (no driver behind it) must not be the one Record picks.
    let a = app_rc.clone();
    glib::spawn_future_local(async move {
        let _ = gio::spawn_blocking(encoders::probe_all).await;
        a.hardware_checked();
    });

    let a = app_rc.clone();
    pick_btn.connect_clicked(move |_| a.pick_screen(false));
    let a = app_rc.clone();
    last_screen_btn.connect_clicked(move |_| a.pick_screen(true));
    let a = app_rc.clone();
    folder_change.connect_clicked(move |_| a.change_folder());

    let a = app_rc.clone();
    win.connect_close_request(move |_| a.close_request());
    // Logout, `kill` or Ctrl+C in a terminal: finish the file first as well.
    // The handler only raises a flag; the 30 Hz timer acts on it.
    for sig in [1, 2, 15] {
        unsafe extern "C" fn raise(_: glib::ffi::gpointer) -> glib::ffi::gboolean {
            QUIT_ASKED.store(true, Ordering::Release);
            glib::ffi::GTRUE
        }
        // GLib's own Unix-signal source (the Rust bindings no longer wrap it).
        extern "C" {
            fn g_unix_signal_add(
                signum: std::ffi::c_int,
                handler: glib::ffi::GSourceFunc,
                data: glib::ffi::gpointer,
            ) -> std::ffi::c_uint;
        }
        // SAFETY: registers a static function with no data on the main context.
        unsafe { g_unix_signal_add(sig, Some(raise), std::ptr::null_mut()) };
    }
    win.present();
}

impl App {
    fn toast(&self, msg: &str) {
        let t = adw::Toast::new(msg);
        t.set_use_markup(false); // paths and errors can hold & and <
        t.set_timeout(6);
        self.ui.toasts.add_toast(t);
    }

    fn toast_with_button(&self, msg: &str, label: &str, action: &str) {
        let t = adw::Toast::new(msg);
        t.set_use_markup(false);
        t.set_timeout(12);
        t.set_button_label(Some(label));
        t.set_action_name(Some(action));
        self.ui.toasts.add_toast(t);
    }

    /// The encoder a take would use right now, and the codec that was wanted
    /// when this PC can't record it.
    fn chosen(&self) -> Option<encoders::Chosen> {
        let st = self.st.borrow();
        encoders::resolve(Codec::from_id(&st.cfg.codec), &st.cfg.encoder)
    }

    /// False when nothing here can encode at all. Says, once per run, when the
    /// take will be in another codec than the one asked for.
    fn encoder_ready(&self) -> bool {
        match self.chosen() {
            None => {
                self.toast_with_button("This PC has no video encoder, so nothing can be recorded yet.", "What to do", "app.hardware");
                false
            }
            Some(c) => {
                if let Some(wanted) = c.instead_of {
                    if !self.told_fallback.replace(true) {
                        self.toast_with_button(
                            &format!("This PC can't record {} yet, so this take is {}.", wanted.label(), c.info.codec.label()),
                            "Why",
                            "app.hardware",
                        );
                    }
                }
                true
            }
        }
    }

    /// The test take recorded fine but there's nothing here to decode it.
    /// It plays sound only; say why, and where the fix is.
    fn toast_no_playback(&self) {
        let codec = self.chosen().map_or(Codec::H264, |c| c.info.codec);
        let t = adw::Toast::new(&format!(
            "The test recorded fine, but this PC can't show {} video. Playing sound only.",
            codec.label()
        ));
        t.set_timeout(12);
        t.set_button_label(Some("How to fix"));
        t.set_action_name(Some("app.diagnostics"));
        self.ui.toasts.add_toast(t);
    }

    /// What to capture right now. `preview` leaves out sources that just failed;
    /// a recording never drops one silently.
    fn plan(&self, preview: bool) -> Plan {
        let st = self.st.borrow();
        let c = &st.cfg;
        let ok = |p: Part| !preview || !st.lost.contains(&p);
        let cam = st.camera().filter(|_| ok(Part::Camera));
        let fake = engine::fake_sources();
        Plan {
            camera_path: if fake { ok(Part::Camera).then(|| "fake".into()) } else { cam.map(|c| c.path.clone()) },
            camera_mode: cam
                .filter(|_| !st.camera_loose)
                .and_then(|k| devices::best_mode(k.caps.as_ref()?, c.fps)),
            mirror: c.mirror,
            lens: c.lens().geom(),
            layout: Layout::from_id(&c.layout),
            mic: st.mic().filter(|_| ok(Part::Mic)).map(|m| m.name.clone()),
            desktop_audio: c.desktop_audio && ok(Part::Desktop),
            av_offset_ms: c.av_offset_ms,
            codec: Codec::from_id(&c.codec),
            encoder: c.encoder.clone(),
            quality: Quality::from_id(&c.quality),
            fps: c.fps,
            separate_tracks: c.separate_tracks,
        }
    }

    fn save(&self) {
        self.st.borrow().cfg.save();
    }

    /// Start `mode`. Clears stale events, so nothing from the old pipeline is
    /// taken for news about the new one.
    fn start_engine(&self, mode: Mode, plan: &Plan) -> Result<(), Problem> {
        let st = self.st.borrow();
        let screen = st.screen.as_ref().filter(|_| mode != Mode::Preview || !st.lost.contains(&Part::Screen));
        let r = self.engine.borrow_mut().start(mode, plan, screen);
        self.events.borrow_mut().clear();
        r
    }

    /// Something about the sources changed: forget old failures and try again.
    fn restart_preview(&self) {
        if !matches!(self.st.borrow().phase, Phase::Idle) || self.closing.get() {
            return;
        }
        {
            let mut st = self.st.borrow_mut();
            st.lost.clear();
            st.camera_loose = false;
        }
        self.run_preview();
    }

    /// Bring the preview up with every source that works. One that won't start
    /// is named and left out, instead of blanking everything.
    fn run_preview(&self) {
        loop {
            let plan = self.plan(true);
            let Err(p) = self.start_engine(Mode::Preview, &plan) else { break };
            if !self.lose_source(&p, plan.camera_mode.is_some()) {
                self.toast(&p.msg);
                break;
            }
        }
        // Show what signal the camera or capture card is sending.
        let plan = self.plan(true);
        let st = self.st.borrow();
        self.ui.cam_row.set_subtitle(&match (&plan.camera_mode, st.lost.contains(&Part::Camera)) {
            (_, true) => "Not working right now".to_string(),
            (Some(m), _) => m.describe(),
            _ if st.cameras.is_empty() => "None found. Plug in a webcam or capture card".to_string(),
            _ if st.cfg.camera_path.is_none() => "Pick your webcam or capture card".to_string(),
            _ => String::new(),
        });
        drop(st);
        self.update_buttons();
    }

    /// Note a failed source. False when that can't help (not a source, or
    /// already left out).
    fn lose_source(&self, p: &Problem, exact_mode: bool) -> bool {
        let mut st = self.st.borrow_mut();
        if !p.part.is_source() || st.lost.contains(&p.part) {
            return false;
        }
        if p.part == Part::Camera && exact_mode && !st.camera_loose {
            st.camera_loose = true; // once more, letting GStreamer negotiate
            return true;
        }
        st.lost.push(p.part);
        drop(st);
        let busy = p.part == Part::Camera && p.msg.to_lowercase().contains("busy");
        self.toast(&if busy {
            "The camera is in use by another app.".to_string()
        } else {
            format!("{}: {}", p.part.label(), p.msg)
        });
        true
    }

    fn hold_awake(&self, on: bool) {
        let Some(app) = self.ui.win.application() else { return };
        let old = self.st.borrow_mut().inhibit.take();
        if let Some(c) = old {
            app.uninhibit(c);
        }
        if on {
            let flags = gtk::ApplicationInhibitFlags::IDLE
                | gtk::ApplicationInhibitFlags::SUSPEND
                | gtk::ApplicationInhibitFlags::LOGOUT;
            let c = app.inhibit(Some(&self.ui.win), flags, Some("Recording in Phosphor React"));
            self.st.borrow_mut().inhibit = (c != 0).then_some(c);
        }
    }

    fn close_request(self: &Rc<Self>) -> glib::Propagation {
        let phase = self.st.borrow().phase.clone();
        match phase {
            Phase::Recording { .. } => {
                self.closing.set(true);
                self.toast("Saving the recording, then closing…");
                self.toggle_record();
                return glib::Propagation::Stop;
            }
            Phase::Finishing { test: false, .. } => {
                self.closing.set(true);
                return glib::Propagation::Stop;
            }
            _ if self.jobs.get() > 0 => {
                self.closing.set(true);
                self.toast("Finishing the file, then closing…");
                return glib::Propagation::Stop;
            }
            Phase::Testing { path } | Phase::Finishing { path, .. } | Phase::PlayingTest { path } => {
                self.engine.borrow_mut().shutdown();
                let _ = std::fs::remove_file(path);
            }
            Phase::Idle => {}
        }
        self.hold_awake(false);
        self.engine.borrow_mut().shutdown();
        self.st.borrow_mut().screen = None;
        self.save();
        glib::Propagation::Proceed
    }

    fn load_widgets_from_config(&self) {
        let st = self.st.borrow();
        let c = &st.cfg;
        let l = Layout::from_id(&c.layout);
        let idx = Layout::ALL.iter().position(|x| *x == l).unwrap_or(0);
        self.ui.layout_btns[idx].set_active(true);
        self.ui.mirror_row.set_active(c.mirror);
        self.ui.cursor_row.set_active(c.show_cursor);
        self.ui.desk_row.set_active(c.desktop_audio);
        self.ui.offset_row.set_value(c.av_offset_ms as f64);
        let codec = Codec::from_id(&c.codec);
        self.ui.codec_row.set_selected(Codec::ALL.iter().position(|x| *x == codec).unwrap_or(0) as u32);
        let q = Quality::ALL.iter().position(|q| *q == Quality::from_id(&c.quality)).unwrap_or(1);
        self.ui.quality_row.set_selected(q as u32);
        self.ui.fps_row.set_selected(if c.fps == 60 { 1 } else { 0 });
        self.ui.sep_row.set_active(c.separate_tracks);
        self.ui.mp4_row.set_active(c.also_mp4);
        self.ui.mov_row.set_active(c.mov_master);
        drop(st);
        self.refresh_lenses();
    }

    fn refresh_lenses(&self) {
        let was = self.updating.replace(true);
        let st = self.st.borrow();
        let names: Vec<String> = st
            .cfg
            .lenses
            .iter()
            .map(|l| {
                if l.squeeze == 1.0 {
                    l.name.clone()
                } else {
                    format!("{}  ·  {:.2}×", l.name, l.squeeze)
                }
            })
            .collect();
        refill(&self.ui.lens_list, &names);
        let sel = st.cfg.lenses.iter().position(|l| l.name == st.cfg.lens).unwrap_or(0);
        self.ui.lens_row.set_selected(sel as u32);
        drop(st);
        self.updating.set(was);
    }

    fn refresh_devices(&self) {
        let was = self.updating.replace(true);
        let cams = devices::cameras(&self.monitor);
        let mics = devices::mics(&self.monitor);
        let mut st = self.st.borrow_mut();
        st.cameras = cams;
        st.mics = mics;

        // A remembered device that's unplugged stays in its list, marked, and
        // comes back by itself.
        let mut items = vec!["None".to_string()];
        items.extend(st.cameras.iter().map(|c| format!("{} ({})", c.label, c.path)));
        let found = st.camera().cloned();
        let sel = match (&found, &st.cfg.camera_path) {
            (Some(c), _) => st.cameras.iter().position(|x| x == c).map_or(0, |i| i + 1),
            (None, Some(p)) => {
                items.push(format!("{} (unplugged)", st.cfg.camera_name.as_deref().unwrap_or(p)));
                items.len() - 1
            }
            (None, None) => 0,
        };
        if let Some(c) = found {
            st.cfg.camera_path = Some(c.path);
            st.cfg.camera_name = Some(c.label);
        }
        refill(&self.ui.cam_list, &items);
        self.ui.cam_row.set_selected(sel as u32);

        let auto = st.mics.iter().find(|m| m.is_phosphor()).or(st.mics.first()).map(|m| m.label.clone());
        let mut items = vec![
            format!("Automatic: {}", auto.unwrap_or_else(|| "no mic found".into())),
            "None".to_string(),
        ];
        items.extend(st.mics.iter().map(|m| m.label.clone()));
        let sel = match st.cfg.mic_choice.as_str() {
            "auto" => 0,
            "none" => 1,
            n => match st.mics.iter().position(|m| m.name == n) {
                Some(i) => i + 2,
                None => {
                    items.push("Your mic (unplugged)".into());
                    items.len() - 1
                }
            },
        };
        refill(&self.ui.mic_list, &items);
        self.ui.mic_row.set_selected(sel as u32);
        drop(st);
        self.updating.set(was);
    }

    fn refresh_encoders(&self) {
        let was = self.updating.replace(true);
        let mut st = self.st.borrow_mut();
        let codec = Codec::from_id(&st.cfg.codec);
        let encs = encoders::usable(codec);
        // With nothing for this codec, say what Auto turns into.
        let auto = match encoders::resolve(codec, "auto") {
            Some(c) if c.instead_of.is_some() => {
                format!("Auto: {} ({} can't be recorded here yet)", c.info.codec.label(), codec.label())
            }
            _ => "Auto".to_string(),
        };
        let mut items = vec![auto];
        items.extend(encs.iter().map(|e| format!("{} · {} ({})", e.short, e.runs_on, e.element)));
        refill(&self.ui.enc_list, &items);
        let sel = encs.iter().position(|e| e.element == st.cfg.encoder).map(|i| i + 1).unwrap_or(0);
        if sel == 0 {
            st.cfg.encoder = "auto".into();
        }
        self.ui.enc_row.set_selected(sel as u32);
        st.encs = encs;
        drop(st);
        self.updating.set(was);
    }

    fn update_buttons(&self) {
        let phase = self.st.borrow().phase.clone();
        let rb = &self.ui.record_btn;
        let tb = &self.ui.test_btn;
        rb.remove_css_class("recording");
        match phase {
            Phase::Idle => {
                rec_face(rb, "media-record-symbolic", "Record");
                rb.set_sensitive(true);
                tb.set_label("Test");
                tb.set_sensitive(true);
                self.ui.rec_pill.set_label("PREVIEW");
                self.ui.rec_pill.remove_css_class("live");
            }
            Phase::Recording { .. } => {
                rec_face(rb, "media-playback-stop-symbolic", "Stop");
                rb.add_css_class("recording");
                rb.set_sensitive(true);
                tb.set_sensitive(false);
                self.ui.rec_pill.add_css_class("live");
            }
            Phase::Testing { .. } => {
                rb.set_sensitive(false);
                tb.set_label("Stop test");
                tb.set_sensitive(true);
                self.ui.rec_pill.add_css_class("live");
            }
            Phase::Finishing { test, .. } => {
                if test { rec_face(rb, "media-record-symbolic", "Record") } else { rec_face(rb, "document-save-symbolic", "Saving…") }
                rb.set_sensitive(false);
                tb.set_sensitive(false);
                self.ui.rec_pill.set_label("SAVING");
            }
            Phase::PlayingTest { .. } => {
                rb.set_sensitive(false);
                tb.set_label("Stop playback");
                tb.set_sensitive(true);
                self.ui.rec_pill.set_label("TEST PLAYBACK");
                self.ui.rec_pill.remove_css_class("live");
            }
        }
        // The Tune button can't start a program outside a Flatpak sandbox.
        self.ui.tune_row.set_visible(!in_flatpak());
        let busy = phase != Phase::Idle || self.picking.get();
        // Sources can't change mid-take; layouts, lens and mirror can.
        for w in [
            self.ui.cam_row.upcast_ref::<gtk::Widget>(),
            self.ui.mic_row.upcast_ref(),
            self.ui.desk_row.upcast_ref(),
            self.ui.codec_row.upcast_ref(),
            self.ui.enc_row.upcast_ref(),
            self.ui.quality_row.upcast_ref(),
            self.ui.fps_row.upcast_ref(),
            self.ui.sep_row.upcast_ref(),
            self.ui.offset_row.upcast_ref(),
            self.ui.screen_row.upcast_ref(),
            self.ui.cursor_row.upcast_ref(),
        ] {
            w.set_sensitive(!busy);
        }
    }

    // ---------------- signals ----------------

    fn connect_signals(
        self: &Rc<Self>,
        lens_new: &gtk::Button,
        lens_edit: &gtk::Button,
        tune_btn: &gtk::Button,
        folder_btn: &gtk::Button,
        mini_btn: &gtk::ToggleButton,
    ) {
        for (i, b) in self.ui.layout_btns.iter().enumerate() {
            let a = self.clone();
            b.connect_toggled(move |b| {
                if !b.is_active() {
                    return;
                }
                let l = Layout::ALL[i];
                a.st.borrow_mut().cfg.layout = l.id().into();
                a.engine.borrow().set_layout(l);
                if !a.updating.get() {
                    a.save();
                }
            });
        }

        let a = self.clone();
        self.ui.cam_row.connect_selected_notify(move |r| {
            if a.updating.get() {
                return;
            }
            let i = r.selected() as usize;
            {
                let mut st = a.st.borrow_mut();
                let cam = if i == 0 { None } else { st.cameras.get(i - 1).cloned() };
                if i > 0 && cam.is_none() {
                    return; // the "(unplugged)" entry
                }
                st.cfg.camera_path = cam.as_ref().map(|c| c.path.clone());
                st.cfg.camera_name = cam.map(|c| c.label);
            }
            a.save();
            a.restart_preview();
        });

        let a = self.clone();
        self.ui.lens_row.connect_selected_notify(move |r| {
            if a.updating.get() {
                return;
            }
            let i = r.selected() as usize;
            let lens = {
                let mut st = a.st.borrow_mut();
                if let Some(l) = st.cfg.lenses.get(i).cloned() {
                    st.cfg.lens = l.name.clone();
                }
                st.cfg.lens()
            };
            a.engine.borrow().set_lens(lens.geom());
            a.save();
        });

        let a = self.clone();
        self.ui.mirror_row.connect_active_notify(move |r| {
            if a.updating.get() {
                return;
            }
            a.st.borrow_mut().cfg.mirror = r.is_active();
            a.engine.borrow().set_mirror(r.is_active());
            a.save();
        });

        let a = self.clone();
        self.ui.cursor_row.connect_active_notify(move |r| {
            if a.updating.get() {
                return;
            }
            a.st.borrow_mut().cfg.show_cursor = r.is_active();
            a.save();
            if a.st.borrow().screen.is_some() {
                a.toast("Pick the screen again to apply the pointer setting.");
            }
        });

        let a = self.clone();
        self.ui.mic_row.connect_selected_notify(move |r| {
            if a.updating.get() {
                return;
            }
            let i = r.selected() as usize;
            {
                let mut st = a.st.borrow_mut();
                let choice = match i {
                    0 => Some("auto".to_string()),
                    1 => Some("none".to_string()),
                    _ => st.mics.get(i - 2).map(|m| m.name.clone()),
                };
                let Some(choice) = choice else { return };
                st.cfg.mic_choice = choice;
            }
            a.save();
            a.restart_preview();
        });

        let a = self.clone();
        self.ui.desk_row.connect_active_notify(move |r| {
            if a.updating.get() {
                return;
            }
            a.st.borrow_mut().cfg.desktop_audio = r.is_active();
            a.save();
            a.restart_preview();
        });

        let a = self.clone();
        self.ui.offset_row.connect_value_notify(move |r| {
            if a.updating.get() {
                return;
            }
            a.st.borrow_mut().cfg.av_offset_ms = r.value().round() as i64;
            a.save();
        });

        let a = self.clone();
        self.ui.codec_row.connect_selected_notify(move |r| {
            if a.updating.get() {
                return;
            }
            let c = Codec::ALL.get(r.selected() as usize).copied().unwrap_or(Codec::H264);
            {
                let mut st = a.st.borrow_mut();
                st.cfg.codec = c.id().into();
                st.cfg.encoder = "auto".into();
            }
            a.refresh_encoders();
            a.save();
            a.restart_preview();
        });

        let a = self.clone();
        self.ui.enc_row.connect_selected_notify(move |r| {
            if a.updating.get() {
                return;
            }
            let i = r.selected() as usize;
            let el = if i == 0 {
                "auto".to_string()
            } else {
                a.st.borrow().encs.get(i - 1).map(|e| e.element.to_string()).unwrap_or("auto".into())
            };
            a.st.borrow_mut().cfg.encoder = el;
            a.save();
            a.restart_preview();
        });

        let a = self.clone();
        self.ui.quality_row.connect_selected_notify(move |r| {
            if a.updating.get() {
                return;
            }
            let q = Quality::ALL[(r.selected() as usize).min(2)];
            a.st.borrow_mut().cfg.quality = q.id().into();
            a.save();
        });

        let a = self.clone();
        self.ui.fps_row.connect_selected_notify(move |r| {
            if a.updating.get() {
                return;
            }
            a.st.borrow_mut().cfg.fps = if r.selected() == 1 { 60 } else { 30 };
            a.save();
            a.restart_preview();
        });

        for (row, which) in [(&self.ui.sep_row, 0), (&self.ui.mp4_row, 1), (&self.ui.mov_row, 2)] {
            let a = self.clone();
            row.connect_active_notify(move |r| {
                if a.updating.get() {
                    return;
                }
                let mut st = a.st.borrow_mut();
                match which {
                    0 => st.cfg.separate_tracks = r.is_active(),
                    1 => st.cfg.also_mp4 = r.is_active(),
                    _ => st.cfg.mov_master = r.is_active(),
                }
                drop(st);
                a.save();
            });
        }

        let a = self.clone();
        lens_new.connect_clicked(move |_| a.lens_dialog(None));
        let a = self.clone();
        lens_edit.connect_clicked(move |_| {
            let cur = a.st.borrow().cfg.lens();
            if cur.squeeze == 1.0 && cur.name == LensProfile::spherical().name {
                a.lens_dialog(None);
            } else {
                a.lens_dialog(Some(cur));
            }
        });

        let a = self.clone();
        tune_btn.connect_clicked(move |_| {
            if !launch_phosphor_mic() {
                a.toast("Couldn't start Phosphor Mic. Is it installed?");
            }
        });

        let a = self.clone();
        folder_btn.connect_clicked(move |_| a.open_folder());

        let a = self.clone();
        self.ui.record_btn.connect_clicked(move |_| a.toggle_record());
        let a = self.clone();
        self.ui.test_btn.connect_clicked(move |_| a.toggle_test());

        let a = self.clone();
        mini_btn.connect_toggled(move |b| {
            let mini = b.is_active();
            a.ui.sidebar.set_visible(!mini);
            a.ui.preview_area.set_visible(!mini);
            a.engine.borrow().set_preview_enabled(!mini);
            if mini {
                a.ui.win.set_height_request(130); // libadwaita's floor is 200
                a.ui.win.set_default_size(620, 130);
                a.ui.win.unmaximize();
            } else {
                a.ui.win.set_default_size(1400, 860);
            }
        });
    }

    fn install_actions(self: &Rc<Self>, app: &adw::Application, mini_btn: &gtk::ToggleButton) {
        let add = |name: &str, f: Box<dyn Fn()>| {
            let act = gio::SimpleAction::new(name, None);
            act.connect_activate(move |_, _| f());
            app.add_action(&act);
        };
        let a = self.clone();
        add("record", Box::new(move || a.toggle_record()));
        let a = self.clone();
        add("test", Box::new(move || a.toggle_test()));
        let a = self.clone();
        add("choose-screen", Box::new(move || a.pick_screen(false)));
        let a = self.clone();
        add("last-screen", Box::new(move || a.pick_screen(true)));
        let m = mini_btn.clone();
        add("mini", Box::new(move || m.set_active(!m.is_active())));
        let a = self.clone();
        add("quit", Box::new(move || a.ui.win.close()));
        let a = self.clone();
        add("play-last", Box::new(move || a.play_last()));
        let a = self.clone();
        add("open-folder", Box::new(move || a.open_folder()));
        let a = self.clone();
        add("diagnostics", Box::new(move || a.show_diagnostics()));
        let a = self.clone();
        add("hardware", Box::new(move || a.show_hardware()));
        let a = self.clone();
        add("about", Box::new(move || a.show_about()));
        for (i, l) in Layout::ALL.iter().enumerate() {
            let a = self.clone();
            add(&format!("layout-{}", l.id()), Box::new(move || a.ui.layout_btns[i].set_active(true)));
            app.set_accels_for_action(&format!("app.layout-{}", l.id()), &[&format!("<Alt>{}", i + 1)]);
        }
        app.set_accels_for_action("app.record", &["<Control>r"]);
        app.set_accels_for_action("app.test", &["<Control>t"]);
        app.set_accels_for_action("app.quit", &["<Control>q"]);
        app.set_accels_for_action("app.mini", &["<Control>m"]);
    }

    // ---------------- screen picker ----------------

    /// `last`: reuse the screen from last time (the portal's restore token).
    /// Otherwise always open the picker; sending the token there would hand
    /// back the same screen every time, with no way to choose another.
    fn pick_screen(self: &Rc<Self>, last: bool) {
        if self.picking.get() || self.st.borrow().phase != Phase::Idle {
            return;
        }
        let pick = self.pick.get() + 1;
        self.pick.set(pick);
        self.picking.set(true);
        self.update_buttons();
        let (token, cursor) = {
            let st = self.st.borrow();
            (st.cfg.screen_restore_token.clone().filter(|_| last), st.cfg.show_cursor)
        };
        let a = self.clone();
        glib::spawn_future_local(async move {
            let picked = crate::portal::pick(token, cursor).await;
            if a.pick.get() != pick {
                return; // recording started meanwhile; dropping it ends the share
            }
            a.picking.set(false);
            match picked {
                Ok(share) => {
                    // Stop using the old share before dropping it.
                    a.engine.borrow_mut().shutdown();
                    let id = a.share.get() + 1;
                    a.share.set(id);
                    let what = if share.is_window { "Window" } else { "Screen" };
                    let size = share.size.map(|(w, h)| format!(" · {w}×{h}")).unwrap_or_default();
                    a.ui.screen_row.set_subtitle(&format!("{what} picked{size}"));
                    a.ui.last_screen_btn.set_visible(false);
                    let closed = share.closed();
                    {
                        let mut st = a.st.borrow_mut();
                        st.cfg.screen_restore_token = share.restore_token.clone();
                        st.screen = Some(share);
                        st.cfg.save();
                    }
                    let b = Rc::downgrade(&a);
                    glib::spawn_future_local(async move {
                        closed.await;
                        if let Some(b) = b.upgrade().filter(|b| b.share.get() == id) {
                            b.screen_share_ended();
                        }
                    });
                    a.restart_preview();
                }
                Err(e) => {
                    // The old share, if any, is still running.
                    if last {
                        a.st.borrow_mut().cfg.screen_restore_token = None;
                        a.ui.last_screen_btn.set_visible(false);
                    }
                    match crate::portal::explain(&e) {
                        crate::portal::Why::Cancelled => a.toast("Screen picking was cancelled."),
                        crate::portal::Why::Other(msg) => a.toast(&msg),
                        crate::portal::Why::Missing(msg) => {
                            a.ui.screen_row.set_subtitle("This desktop isn't offering screen sharing");
                            let d = adw::AlertDialog::new(Some("Screen sharing isn't available"), Some(&msg));
                            d.add_response("ok", "OK");
                            d.present(Some(&a.ui.win));
                        }
                    }
                }
            }
            a.update_buttons();
        });
    }

    /// Record or Test was pressed while the desktop's picker is still open (or
    /// never answered): go on without it rather than keeping the button locked.
    fn abandon_pick(&self) {
        if self.picking.replace(false) {
            self.pick.set(self.pick.get() + 1);
        }
    }

    /// The desktop's Stop button was pressed, or the shared window closed.
    fn screen_share_ended(&self) {
        self.st.borrow_mut().screen = None;
        self.ui.screen_row.set_subtitle("Sharing ended. Choose again.");
        self.ui.last_screen_btn.set_visible(self.st.borrow().cfg.screen_restore_token.is_some());
        if self.st.borrow().phase == Phase::Idle {
            self.toast("The desktop stopped sharing the screen.");
            self.restart_preview();
        } else {
            self.toast("The screen stopped sharing. Still recording everything else.");
        }
    }

    // ---------------- record / test ----------------

    fn file_name(&self) -> String {
        let chosen = self.chosen();
        let st = self.st.borrow();
        let codec = chosen.map_or(Codec::from_id(&st.cfg.codec), |c| c.info.codec);
        let enc = chosen.map(|c| c.info.short).unwrap_or("none");
        let q = Quality::from_id(&st.cfg.quality).label();
        let stamp = chrono::Local::now().format("%Y-%m-%d_%H-%M-%S");
        format!("React_{stamp}_{}-{}_{}.mkv", codec.tag(), enc.replace(' ', ""), q)
    }

    fn start_failed(&self, e: Problem, path: PathBuf) {
        let _ = std::fs::remove_file(path);
        self.toast(&match e.part {
            Part::Core => e.msg,
            Part::Camera => "Not recording: no picture from the camera. Fix it, or set Camera to None.".into(),
            Part::Mic => "Not recording: the mic isn't answering. Pick another, or None.".into(),
            Part::Desktop => "Not recording: desktop audio isn't answering. Turn it off to go on.".into(),
            Part::Screen => "Not recording: the screen isn't coming through. Choose it again.".into(),
            p => format!("Not recording. {}: {}", p.label(), e.msg),
        });
        self.restart_preview();
    }

    /// The encoder is installed but won't run here. On Auto, move on to the
    /// next one. True if there is one to try.
    fn next_encoder(&self) -> bool {
        let (codec, choice) = {
            let st = self.st.borrow();
            (Codec::from_id(&st.cfg.codec), st.cfg.encoder.clone())
        };
        let Some(bad) = self.engine.borrow().encoder else { return false };
        if choice != "auto" {
            self.toast(&format!("{} couldn't start here. Set Encoder to Auto or pick another.", bad.short));
            return false;
        }
        encoders::mark_broken(bad.element);
        self.refresh_encoders();
        self.update_banner();
        match encoders::resolve(codec, "auto") {
            Some(n) if n.info.element != bad.element => {
                let to = if n.info.codec == bad.codec {
                    n.info.short.to_string()
                } else {
                    format!("{} ({})", n.info.codec.label(), n.info.short)
                };
                self.toast(&format!("{} couldn't start here. Switched to {to}; press Record again.", bad.short));
                true
            }
            _ => false,
        }
    }

    fn toggle_record(self: &Rc<Self>) {
        self.abandon_pick();
        let phase = self.st.borrow().phase.clone();
        match phase {
            Phase::Idle => {
                if !self.encoder_ready() {
                    return;
                }
                let dir = self.st.borrow().cfg.output_dir();
                if let Err(e) = std::fs::create_dir_all(&dir) {
                    self.toast(&format!("Can't create {}: {e}", dir.display()));
                    return;
                }
                let path = dir.join(self.file_name());
                match self.start_engine(Mode::Record(path.clone()), &self.plan(false)) {
                    Ok(()) => {
                        self.take.set(self.take.get() + 1);
                        self.st.borrow_mut().phase = Phase::Recording { started: Instant::now(), path };
                        self.hold_awake(true);
                    }
                    Err(e) => self.start_failed(e, path),
                }
                self.update_buttons();
            }
            Phase::Recording { path, .. } => {
                self.st.borrow_mut().phase = Phase::Finishing { path, test: false };
                self.engine.borrow().finish();
                self.update_buttons();
                self.finish_watchdog();
            }
            _ => {}
        }
    }

    fn toggle_test(self: &Rc<Self>) {
        self.abandon_pick();
        let phase = self.st.borrow().phase.clone();
        match phase {
            Phase::Idle => {
                if !self.encoder_ready() {
                    return;
                }
                let dir = glib::user_cache_dir().join("phosphor-react");
                let _ = std::fs::create_dir_all(&dir);
                let path = dir.join("test-take.mkv");
                let _ = std::fs::remove_file(&path);
                match self.start_engine(Mode::Test(path.clone()), &self.plan(false)) {
                    Ok(()) => {
                        let take = self.take.get() + 1;
                        self.take.set(take);
                        self.st.borrow_mut().phase = Phase::Testing { path };
                        self.hold_awake(true);
                        self.toast("Test take: talk normally, and clap once where the camera sees your hands.");
                        let a = self.clone();
                        glib::timeout_add_local_once(Duration::from_secs(TEST_SECONDS as u64), move || {
                            // Stopped early and tested again? This timer isn't for that take.
                            if a.take.get() == take && matches!(a.st.borrow().phase, Phase::Testing { .. }) {
                                a.toggle_test();
                            }
                        });
                    }
                    Err(e) => self.start_failed(e, path),
                }
                self.update_buttons();
            }
            Phase::Testing { path } => {
                self.st.borrow_mut().phase = Phase::Finishing { path, test: true };
                self.engine.borrow().finish();
                self.update_buttons();
                self.finish_watchdog();
            }
            Phase::PlayingTest { path } => {
                self.end_test_playback(path);
            }
            _ => {}
        }
    }

    /// If the file never finishes (a source hung), stop anyway: MKV is readable
    /// up to the last written cluster. A slow encoder that's still writing gets
    /// all the time it needs.
    fn finish_watchdog(self: &Rc<Self>) {
        let a = self.clone();
        let take = self.take.get();
        let (mut size, mut still) = (0, 0);
        glib::timeout_add_local(Duration::from_secs(1), move || {
            let Phase::Finishing { path, .. } = a.st.borrow().phase.clone() else {
                return glib::ControlFlow::Break;
            };
            if a.take.get() != take {
                return glib::ControlFlow::Break;
            }
            let now = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            still = if now == size { still + 1 } else { 0 };
            size = now;
            if still >= 8 {
                a.events.borrow_mut().push_back(Event::Eos);
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
    }

    /// A take ended, well or badly: free everything and go back to preview.
    fn take_over(&self) {
        self.engine.borrow_mut().shutdown();
        crate::memory::give_back();
        self.events.borrow_mut().clear();
        self.hold_awake(false);
        self.st.borrow_mut().phase = Phase::Idle;
        self.update_buttons();
        self.restart_preview();
    }

    fn handle_events(self: &Rc<Self>) {
        if self.engine.borrow().take_file_done() {
            self.events.borrow_mut().push_back(Event::Eos);
        }
        loop {
            let ev = self.events.borrow_mut().pop_front();
            let Some(ev) = ev else { break };
            let phase = self.st.borrow().phase.clone();
            match (ev, phase) {
                (Event::Eos, Phase::Finishing { path, test: false }) => {
                    self.take_over();
                    self.post_process(path);
                }
                (Event::Eos, Phase::Finishing { path, test: true }) => {
                    // Nothing to compare without both a mic and a camera.
                    let plan = self.plan(false);
                    let clap = (plan.mic.is_some() && plan.camera_path.is_some())
                        .then(|| self.engine.borrow().clap_result());
                    self.st.borrow_mut().clap_offer = clap;
                    let r = self.engine.borrow_mut().play_file(&path);
                    self.events.borrow_mut().clear();
                    match r {
                        Ok(()) => self.st.borrow_mut().phase = Phase::PlayingTest { path },
                        Err(e) => {
                            self.toast(&e);
                            self.end_test_playback(path);
                        }
                    }
                    self.update_buttons();
                }
                (Event::Eos, Phase::PlayingTest { path }) => self.end_test_playback(path),
                (Event::MissingPlugin(what), Phase::PlayingTest { .. }) => {
                    eprintln!("phosphor-react: can't show the test take: missing {what}");
                    self.toast_no_playback();
                }
                (Event::Error(p), Phase::Idle) => {
                    // The rest of the preview is still running unless the core
                    // broke. A camera gets one more try with looser settings.
                    let exact = self.plan(true).camera_mode.is_some();
                    if p.part.is_source() {
                        if self.lose_source(&p, exact) {
                            self.run_preview();
                        }
                    } else {
                        self.toast(&p.msg);
                        self.engine.borrow_mut().shutdown();
                    }
                }
                // A source died mid-take (cable pulled, app closed): keep the
                // recording going with what's left.
                (Event::Error(p), Phase::Recording { .. } | Phase::Testing { .. } | Phase::Finishing { .. })
                    if p.part.is_source() =>
                {
                    let mut st = self.st.borrow_mut();
                    if !st.lost.contains(&p.part) {
                        st.lost.push(p.part);
                    }
                    drop(st);
                    self.engine.borrow().hide(p.part);
                    self.toast(&format!("{} lost. Still recording everything else.", p.part.label()));
                }
                (Event::Error(p), Phase::Recording { path, .. } | Phase::Finishing { path, test: false }) => {
                    let empty = self.engine.borrow().stats.encoded_frames.load(Ordering::Relaxed) == 0;
                    if !(p.part == Part::Encoder && empty && self.next_encoder()) {
                        self.toast(&format!("Recording stopped: {}", p.msg));
                    }
                    self.take_over();
                    if empty {
                        let _ = std::fs::remove_file(&path);
                        self.finish_closing();
                    } else {
                        self.post_process(path);
                    }
                }
                (Event::Error(p), Phase::Testing { path } | Phase::Finishing { path, test: true }) => {
                    if !(p.part == Part::Encoder && self.next_encoder()) {
                        self.toast(&p.msg);
                    }
                    self.end_test_playback(path);
                }
                (Event::Error(p), Phase::PlayingTest { path }) => {
                    self.toast(&p.msg);
                    self.end_test_playback(path);
                }
                _ => {}
            }
        }
    }

    /// The window was closed during a take; everything is saved now.
    fn finish_closing(&self) {
        if self.closing.get() && self.jobs.get() == 0 {
            self.ui.win.close();
        }
    }

    fn end_test_playback(self: &Rc<Self>, path: PathBuf) {
        self.take_over();
        let _ = std::fs::remove_file(&path);
        let offer = self.st.borrow_mut().clap_offer.take();
        match offer {
            Some(Ok(r)) => self.offer_offset(r.offset_ms),
            Some(Err(e)) => self.toast(&format!("Test done. Clap sync: {e}")),
            None => {}
        }
    }

    fn offer_offset(self: &Rc<Self>, ms: i64) {
        // Half a frame either way is as close as a clap can measure.
        if (ms - self.st.borrow().cfg.av_offset_ms).abs() <= 17 {
            self.toast("Clap sync: picture and sound already match.");
            return;
        }
        let body = if ms >= 0 {
            format!("The camera lags the mic by about {ms} ms. Delay the mic by {ms} ms so your lips match?")
        } else {
            format!("The mic lags the camera by about {} ms. Delay the camera to match?", -ms)
        };
        let d = adw::AlertDialog::new(Some("Clap sync"), Some(&body));
        d.add_responses(&[("keep", "Keep current"), ("apply", "Apply")]);
        d.set_response_appearance("apply", adw::ResponseAppearance::Suggested);
        d.set_default_response(Some("apply"));
        let a = self.clone();
        d.connect_response(None, move |_, resp| {
            if resp == "apply" {
                a.st.borrow_mut().cfg.av_offset_ms = ms;
                a.ui.offset_row.set_value(ms as f64);
                a.save();
                a.toast("A/V offset saved. Run Test again to hear it.");
            }
        });
        d.present(Some(&self.ui.win));
    }

    /// Optional lossless remuxes after a recording: MOV master, MP4 copy.
    fn post_process(self: &Rc<Self>, mkv: PathBuf) {
        let (mut mov, mut mp4) = {
            let c = &self.st.borrow().cfg;
            (c.mov_master, c.also_mp4)
        };
        // MP4 and MOV can't hold VP8: the MKV is the recording.
        let vp8 = (mov || mp4) && self.chosen().is_some_and(|c| !c.info.codec.fits_mp4());
        if vp8 {
            (mov, mp4) = (false, false);
        }
        let a = self.clone();
        self.jobs.set(self.jobs.get() + 1);
        if mov || mp4 {
            self.toast("Converting the recording (no re-encode)…");
        }
        glib::spawn_future_local(async move {
            let mut master = mkv.clone();
            let mut notes: Vec<String> = Vec::new();
            if vp8 {
                notes.push("kept as MKV: MP4 and MOV can't hold VP8".into());
            }
            if mp4 {
                let src = mkv.clone();
                let out = mkv.with_extension("mp4");
                let r = gio::spawn_blocking(move || remux::run(&src, &out, Target::Mp4Opus)).await;
                match r {
                    Ok(Ok(())) => notes.push("MP4 copy".into()),
                    Ok(Err(e)) => notes.push(format!("MP4 failed: {e}")),
                    Err(_) => notes.push("MP4 failed".into()),
                }
            }
            if mov {
                let src = mkv.clone();
                let out = mkv.with_extension("mov");
                let out2 = out.clone();
                let r = gio::spawn_blocking(move || remux::run(&src, &out2, Target::MovPcm)).await;
                match r {
                    Ok(Ok(())) => {
                        let _ = std::fs::remove_file(&mkv);
                        master = out;
                    }
                    Ok(Err(e)) => notes.push(format!("MOV failed, kept MKV: {e}")),
                    Err(_) => notes.push("MOV failed, kept MKV".into()),
                }
            }
            let name = master.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            a.st.borrow_mut().last_clip = Some(master);
            let extra = if notes.is_empty() { String::new() } else { format!(" ({})", notes.join(", ")) };
            let t = adw::Toast::new(&format!("Saved {name}{extra}"));
            t.set_use_markup(false);
            t.set_button_label(Some("Play"));
            t.set_action_name(Some("app.play-last"));
            t.set_timeout(10);
            a.ui.toasts.add_toast(t);
            a.jobs.set(a.jobs.get() - 1);
            a.finish_closing();
        });
    }

    fn change_folder(self: &Rc<Self>) {
        let d = gtk::FileDialog::builder().title("Where to save recordings").build();
        let dir = self.st.borrow().cfg.output_dir();
        if dir.is_dir() {
            d.set_initial_folder(Some(&gio::File::for_path(dir)));
        }
        let a = self.clone();
        d.select_folder(Some(&self.ui.win), gio::Cancellable::NONE, move |r| {
            let Some(p) = r.ok().and_then(|f| f.path()) else { return };
            a.ui.folder_row.set_subtitle(&glib::markup_escape_text(&p.to_string_lossy()));
            {
                let mut st = a.st.borrow_mut();
                st.cfg.output_dir = Some(p);
                st.free = None;
            }
            a.save();
        });
    }

    fn play_last(&self) {
        let Some(p) = self.st.borrow().last_clip.clone() else {
            self.toast("Nothing recorded yet this session.");
            return;
        };
        gtk::FileLauncher::new(Some(&gio::File::for_path(&p))).launch(
            Some(&self.ui.win),
            gio::Cancellable::NONE,
            |_| {},
        );
    }

    fn open_folder(&self) {
        let dir = self.st.borrow().cfg.output_dir();
        let _ = std::fs::create_dir_all(&dir);
        gtk::FileLauncher::new(Some(&gio::File::for_path(&dir))).launch(
            Some(&self.ui.win),
            gio::Cancellable::NONE,
            |_| {},
        );
    }

    // ---------------- timers ----------------

    fn start_timers(self: &Rc<Self>) {
        // Preview frames + engine events, ~30 Hz.
        let a = self.clone();
        glib::timeout_add_local(Duration::from_millis(33), move || {
            if QUIT_ASKED.swap(false, Ordering::AcqRel) {
                a.ui.win.close();
            }
            a.handle_events();
            if let Some((w, h, stride, bytes)) = a.engine.borrow().pull_preview() {
                let tex = gdk::MemoryTexture::new(w, h, gdk::MemoryFormat::R8g8b8a8, &bytes, stride);
                a.ui.picture.set_paintable(Some(&tex));
            }
            let stats = a.engine.borrow().stats.clone();
            a.ui.mic_meter.set_value(db_to_meter(stats.mic_db()));
            a.ui.desk_meter.set_value(db_to_meter(stats.desk_db()));
            glib::ControlFlow::Continue
        });

        // Ready light, timer and stats, 1 Hz.
        let a = self.clone();
        glib::timeout_add_local(Duration::from_millis(1000), move || {
            a.tick();
            a.look_for_camera();
            a.look_for_screen();
            glib::ControlFlow::Continue
        });
    }

    /// A capture card is always "plugged in", so nothing announces that the
    /// camera on its cable was switched on. While its picture is missing, check
    /// every few seconds and bring it back. The rest of the preview carries on.
    fn look_for_camera(self: &Rc<Self>) {
        let path = {
            let st = self.st.borrow();
            if st.phase != Phase::Idle || !st.lost.contains(&Part::Camera) || self.ticks.get() % 5 != 0 {
                return;
            }
            match st.camera() {
                Some(c) => c.path.clone(),
                None if engine::fake_sources() => String::new(),
                None => return,
            }
        };
        if self.checking.replace(true) {
            return;
        }
        let a = self.clone();
        glib::spawn_future_local(async move {
            let ok = gio::spawn_blocking(move || engine::camera_answers(&path)).await.unwrap_or(false);
            a.checking.set(false);
            let wanted = {
                let st = a.st.borrow();
                st.phase == Phase::Idle && st.lost.contains(&Part::Camera)
            };
            if ok && wanted && !a.closing.get() {
                {
                    let mut st = a.st.borrow_mut();
                    st.lost.retain(|p| *p != Part::Camera);
                    // The modes read at start may be from before the signal.
                    st.camera_loose = true;
                }
                a.run_preview();
            }
        });
    }

    /// Free space where recordings go. Only looks: the folder is made when
    /// something is recorded.
    fn free_bytes(&self) -> Option<u64> {
        let mut dir = self.st.borrow().cfg.output_dir();
        while !dir.exists() {
            dir = dir.parent()?.to_path_buf();
        }
        gio::File::for_path(&dir)
            .query_filesystem_info("filesystem::free", gio::Cancellable::NONE)
            .ok()
            .map(|i| i.attribute_uint64("filesystem::free"))
    }

    fn tick(self: &Rc<Self>) {
        // Every few seconds is plenty, and kinder to a network folder.
        let n = self.ticks.get();
        self.ticks.set(n + 1);
        if n % 5 == 0 || self.st.borrow().free.is_none() {
            let f = self.free_bytes();
            self.st.borrow_mut().free = f;
        }
        let stats = self.engine.borrow().stats.clone();
        let now = engine::now_ms();
        let mut st = self.st.borrow_mut();

        // --- REC pill
        match &st.phase {
            Phase::Recording { started, .. } => {
                let s = started.elapsed().as_secs();
                self.ui.rec_pill.set_label(&format!("REC {:02}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60));
                // On the button too: mini mode hides the preview and its timer.
                rec_face(&self.ui.record_btn, "media-playback-stop-symbolic", &format!("Stop {}:{:02}", s / 60, s % 60));
            }
            Phase::Testing { .. } => self.ui.rec_pill.set_label("TEST TAKE"),
            _ => {}
        }

        // --- status bar
        let frames = stats.encoded_frames.load(Ordering::Relaxed);
        let fps = frames.saturating_sub(st.last_frames);
        st.last_frames = frames;
        let dropped = stats.dropped_frames.load(Ordering::Relaxed);
        let cpu = st.cpu.sample().map(|c| format!("{c:.0}%")).unwrap_or("–".into());
        let gpu = match self.gpu.load(Ordering::Relaxed) {
            g if g >= 0 => format!("{g}%"),
            _ => "–".into(),
        };
        let wanted = Codec::from_id(&st.cfg.codec);
        let enc = encoders::resolve(wanted, &st.cfg.encoder).map(|c| c.info);
        let codec = enc.map_or(wanted, |e| e.codec);
        let enc_label = enc
            .map(|e| format!("{} · {} ({})", codec.label(), e.short, e.runs_on))
            .unwrap_or_else(|| "no encoder".to_string());
        let kbps = Quality::from_id(&st.cfg.quality).kbps(codec, st.cfg.fps) as u64;
        let tracks = if st.cfg.separate_tracks && st.cfg.desktop_audio && st.mic().is_some() { 2 } else { 1 };
        let bytes_per_min = (kbps + 2304 * tracks) * 1000 / 8 * 60;
        let new_drops = dropped.saturating_sub(st.last_dropped);
        st.last_dropped = dropped;
        let free = st.free;
        drop(st);
        let st = self.st.borrow();
        let remain = free.map(|f| human_minutes(f / bytes_per_min.max(1))).unwrap_or("?".into());
        let recording = !matches!(st.phase, Phase::Idle | Phase::PlayingTest { .. });
        let live = if recording {
            format!("   encode {fps} fps · dropped {dropped}")
        } else {
            String::new()
        };
        // --- ready light
        let mut bad: Vec<String> = Vec::new();
        let mut warn: Vec<String> = Vec::new();
        if enc.is_none() {
            bad.push("No video encoder (see Recording hardware in the menu)".into());
        }
        let layout = Layout::from_id(&st.cfg.layout);
        for p in &st.lost {
            bad.push(if *p == Part::Camera && st.phase == Phase::Idle {
                "No picture from the camera: is it on, and the cable in? Checking…".into()
            } else {
                format!("{} lost", p.label())
            });
        }
        if st.cfg.camera_path.is_some() && !st.lost.contains(&Part::Camera) {
            let last = stats.last_camera_ms.load(Ordering::Relaxed);
            if st.camera().is_none() {
                bad.push("Camera unplugged".into());
            } else if (last == 0 || now.saturating_sub(last) > 2000) && !matches!(st.phase, Phase::PlayingTest { .. }) {
                bad.push("No picture from the camera: is it on, and the cable in?".into());
            }
        } else if st.cfg.camera_path.is_none() {
            warn.push("No camera".into());
        }
        if st.screen.is_none() && layout != Layout::Cam {
            warn.push("No screen picked".into());
        }
        match st.mic() {
            None => warn.push("No mic".into()),
            Some(m) if !m.is_phosphor() => warn.push("Mic isn't Phosphor Mic".into()),
            _ => {}
        }
        if let Phase::Recording { started, .. } = &st.phase {
            if started.elapsed().as_secs() > 6 && frames == 0 {
                bad.push("Nothing is being recorded".into());
            } else if new_drops > 0 || (started.elapsed().as_secs() > 5 && (fps as i32) < st.cfg.fps * 8 / 10) {
                // Slow encoding shows up as too few frames a second, whether or
                // not a queue overflowed.
                bad.push(format!("Only {fps} fps: this PC can't keep up. Try another encoder or Compact"));
            }
        }
        if now.saturating_sub(stats.last_clip_ms.load(Ordering::Relaxed)) < 3000 {
            bad.push("Clipping: turn the mic down".into());
        }
        let full = matches!(st.phase, Phase::Recording { .. }) && free.is_some_and(|f| f < DISK_STOP_BYTES);
        if let Some(f) = free {
            if f < 2 * 1024 * 1024 * 1024 {
                bad.push("Less than 2 GB free".into());
            }
        }
        let r = &self.ui.ready;
        for c in ["ready-ok", "ready-warn", "ready-bad"] {
            r.remove_css_class(c);
        }
        if !bad.is_empty() {
            r.add_css_class("ready-bad");
            r.set_label(&bad.join(" · "));
        } else if !warn.is_empty() {
            r.add_css_class("ready-warn");
            r.set_label(&warn.join(" · "));
        } else {
            r.add_css_class("ready-ok");
            r.set_label(if recording { "All good" } else { "Ready" });
        }
        let mini = !self.ui.preview_area.is_visible();
        let trouble = match bad.is_empty() {
            false if mini => format!("{} · ", bad.join(" · ")),
            _ => String::new(),
        };
        self.ui.status.set_label(&format!(
            "{trouble}{enc_label}{live} · CPU {cpu} · GPU {gpu} · {remain} left on disk"
        ));
        if st.phase == Phase::Idle {
            if bad.is_empty() && warn.is_empty() {
                self.ui.record_btn.add_css_class("suggested-action");
            } else {
                self.ui.record_btn.remove_css_class("suggested-action");
            }
        } else {
            self.ui.record_btn.remove_css_class("suggested-action");
        }
        drop(st);
        if full {
            self.toast("Recording stopped and saved: the disk is almost full.");
            self.toggle_record();
        }
    }

    fn watch_devices(self: &Rc<Self>) {
        let Some(bus) = Some(self.monitor.bus()) else { return };
        let a = Rc::downgrade(self);
        let guard = bus.add_watch_local(move |_, msg| {
            use gst::MessageView;
            if matches!(msg.view(), MessageView::DeviceAdded(_) | MessageView::DeviceRemoved(_)) {
                if let Some(a) = a.upgrade() {
                    // Let both providers settle, then refill the lists once.
                    let a2 = a.clone();
                    glib::timeout_add_local_once(Duration::from_millis(400), move || {
                        // Only what's in use matters: other gadgets coming and
                        // going shouldn't blink the preview.
                        let used = |a: &App| {
                            let st = a.st.borrow();
                            (st.camera().map(|c| c.path.clone()), st.mic().map(|m| m.name.clone()))
                        };
                        let before = used(&a2);
                        a2.refresh_devices();
                        if before != used(&a2) || !a2.st.borrow().lost.is_empty() {
                            a2.restart_preview();
                        }
                    });
                }
            }
            glib::ControlFlow::Continue
        });
        if let Ok(g) = guard {
            *self._monitor_watch.borrow_mut() = Some(g);
        }
    }

    // ---------------- dialogs ----------------

    fn lens_dialog(self: &Rc<Self>, existing: Option<LensProfile>) {
        let editing = existing.is_some();
        let mut p = existing.clone().unwrap_or(LensProfile {
            name: String::new(),
            squeeze: 1.33,
            coverage: "full-frame".into(),
            already_desqueezed: false,
        });
        if p.squeeze < 1.0 {
            p.squeeze = 1.0;
        }
        let page = adw::PreferencesPage::new();
        let grp = adw::PreferencesGroup::builder()
            .description("Set it once per lens. Switching lenses is then one click.")
            .build();
        let name = adw::EntryRow::builder().title("Name (e.g. Sirui 1.33× AF)").text(&p.name).build();
        let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 1.0, 2.0, 0.01);
        scale.set_digits(2);
        scale.set_draw_value(true);
        scale.set_value_pos(gtk::PositionType::Left);
        scale.set_hexpand(true);
        scale.set_width_request(320);
        for s in SNAPS {
            scale.add_mark(s, gtk::PositionType::Bottom, Some(&format!("{s}")));
        }
        scale.set_value(p.squeeze);
        // Snap points are magnets, not limits: odd factors still work.
        scale.connect_value_changed(|s| {
            let v = s.value();
            if let Some(snap) = SNAPS.iter().find(|x| (v - **x).abs() < 0.012 && (v - **x).abs() > 1e-9) {
                s.set_value(*snap);
            }
        });
        let squeeze_row = adw::ActionRow::builder().title("Squeeze").build();
        squeeze_row.add_suffix(&scale);
        let (cov_row, _) = combo("Coverage", &["Full-frame lens", "S35 lens on full frame (crop vignette)"]);
        cov_row.set_subtitle("Use the S35 setting only if the camera itself is NOT in APS-C crop mode");
        cov_row.set_selected(if Coverage::from_id(&p.coverage) == Coverage::S35OnFullFrame { 1 } else { 0 });
        let desq = adw::SwitchRow::builder()
            .title("Signal already desqueezed")
            .subtitle("Turn on if the camera stretches the HDMI picture itself")
            .active(p.already_desqueezed)
            .build();
        grp.add(&name);
        grp.add(&squeeze_row);
        grp.add(&cov_row);
        grp.add(&desq);
        page.add(&grp);

        let save = gtk::Button::with_label("Save");
        save.add_css_class("suggested-action");
        let delete = gtk::Button::with_label("Delete");
        delete.add_css_class("destructive-action");
        delete.set_visible(editing);
        let btns = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        btns.set_halign(gtk::Align::End);
        btns.set_margin_end(18);
        btns.set_margin_bottom(18);
        btns.append(&delete);
        btns.append(&save);
        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        content.append(&page);
        content.append(&btns);
        let tv = adw::ToolbarView::new();
        tv.add_top_bar(&adw::HeaderBar::new());
        tv.set_content(Some(&content));
        let dialog = adw::Dialog::builder()
            .title(if editing { "Edit lens" } else { "New lens" })
            .content_width(560)
            .child(&tv)
            .build();

        let a = self.clone();
        let d = dialog.clone();
        let old_name = existing.as_ref().map(|l| l.name.clone());
        // Lenses are told apart by name. Saving over another one would throw
        // away its settings without a word, so Save waits for a free name.
        let taken: Vec<String> =
            self.st.borrow().cfg.lenses.iter().map(|l| l.name.clone()).filter(|n| Some(n) != old_name.as_ref()).collect();
        let check = {
            let (save, row) = (save.clone(), name.clone());
            move || {
                let n = row.text().trim().to_string();
                let dup = taken.contains(&n);
                save.set_sensitive(!n.is_empty() && !dup);
                row.set_title(if dup { "Another lens already has this name" } else { "Name (e.g. Sirui 1.33× AF)" });
                if dup {
                    row.add_css_class("error");
                } else {
                    row.remove_css_class("error");
                }
            }
        };
        check();
        name.connect_changed(move |_| check());
        save.connect_clicked(move |_| {
            let n = name.text().trim().to_string();
            let prof = LensProfile {
                name: n.clone(),
                squeeze: (scale.value() * 100.0).round() / 100.0,
                coverage: if cov_row.selected() == 1 { "s35-on-ff" } else { "full-frame" }.into(),
                already_desqueezed: desq.is_active(),
            };
            {
                let mut st = a.st.borrow_mut();
                let key = old_name.clone().unwrap_or(n.clone());
                if let Some(slot) = st.cfg.lenses.iter_mut().find(|l| l.name == key) {
                    *slot = prof.clone();
                } else {
                    st.cfg.lenses.push(prof.clone());
                }
                st.cfg.lens = prof.name.clone();
                st.cfg.save();
            }
            a.refresh_lenses();
            a.engine.borrow().set_lens(prof.geom());
            d.close();
        });
        let a = self.clone();
        let d = dialog.clone();
        let old = existing.map(|l| l.name);
        delete.connect_clicked(move |_| {
            if let Some(n) = &old {
                let mut st = a.st.borrow_mut();
                st.cfg.lenses.retain(|l| &l.name != n);
                st.cfg.lens = LensProfile::spherical().name;
                st.cfg.save();
                let g = st.cfg.lens().geom();
                drop(st);
                a.refresh_lenses();
                a.engine.borrow().set_lens(g);
            }
            d.close();
        });
        dialog.present(Some(&self.ui.win));
    }

    // ---------------- recording hardware ----------------

    /// The start-up test of the encoders has finished.
    fn hardware_checked(self: &Rc<Self>) {
        self.refresh_encoders();
        self.update_banner();
        // Only if the test changed which encoder a take would use.
        let now = self.chosen().map(|c| c.info.element);
        if now != self.engine.borrow().encoder.map(|e| e.element) {
            self.restart_preview();
        }
    }

    /// Show the notice bar while there is advice the person hasn't waved off.
    fn update_banner(&self) {
        let off = self.st.borrow().cfg.hardware_hints_off.clone();
        let first = hardware::advise(&hardware::Facts::gather()).into_iter().find(|a| !off.iter().any(|k| k == a.key));
        match first {
            Some(a) => {
                self.ui.banner.set_title(&a.title);
                self.ui.banner.set_revealed(true);
            }
            None => self.ui.banner.set_revealed(false),
        }
    }

    /// Start a program and forget about it. False if it isn't installed.
    fn launch(program: &str, args: &[&str]) -> bool {
        hardware::on_path(program) && std::process::Command::new(program).args(args).spawn().is_ok()
    }

    /// Phosphor Drivers' page in the desktop's software app: Discover on KDE,
    /// GNOME Software elsewhere, whichever is installed.
    fn show_in_software(app_id: &str) -> bool {
        let kde = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().to_uppercase().contains("KDE");
        let discover = || Self::launch("plasma-discover", &["--application", &format!("appstream://{app_id}")]);
        let gnome = || Self::launch("gnome-software", &[&format!("--details={app_id}")]);
        if kde {
            discover() || gnome()
        } else {
            gnome() || discover()
        }
    }

    fn copy_row(self: &Rc<Self>, text: &str) -> adw::ActionRow {
        let row = adw::ActionRow::builder().title(text).use_markup(false).title_selectable(true).build();
        row.add_css_class("monospace");
        let b = gtk::Button::from_icon_name("edit-copy-symbolic");
        b.set_tooltip_text(Some("Copy"));
        b.set_valign(gtk::Align::Center);
        b.add_css_class("flat");
        let (a, t) = (self.clone(), text.to_string());
        b.connect_clicked(move |_| {
            a.ui.win.clipboard().set_text(&t);
            a.toast("Copied. Paste it into a terminal.");
        });
        row.add_suffix(&b);
        row
    }

    /// What's in this PC, what a take uses now, and what would make it better.
    /// Only looks: nothing here installs anything or asks for a password.
    fn show_hardware(self: &Rc<Self>) {
        let f = hardware::Facts::gather();
        let advice = hardware::advise(&f);
        let page = adw::PreferencesPage::new();
        let dialog = adw::Dialog::builder().title("Recording hardware").content_width(600).content_height(640).build();

        let g = adw::PreferencesGroup::builder().title("Graphics in this PC").build();
        if f.gpus.is_empty() {
            g.add(&adw::ActionRow::builder().title("No graphics card found").subtitle("This PC's hardware list couldn't be read.").build());
        }
        for gpu in &f.gpus {
            g.add(&adw::ActionRow::builder().title(&gpu.name).subtitle(f.gpu_state(gpu)).use_markup(false).build());
        }
        page.add(&g);

        let g = adw::PreferencesGroup::builder().title("A recording made now").build();
        let row = match self.chosen() {
            Some(c) => {
                let on = if c.info.runs_on == "GPU" { "on the graphics card" } else { "on the processor" };
                let sub = match c.instead_of {
                    Some(w) => format!("You asked for {}, which this PC can't record yet.", w.label()),
                    None => "As chosen under Output.".to_string(),
                };
                adw::ActionRow::builder().title(format!("{}, {on} ({})", c.info.codec.label(), c.info.short)).subtitle(sub).build()
            }
            None => adw::ActionRow::builder().title("Nothing: no video encoder works here").build(),
        };
        g.add(&row);
        page.add(&g);

        if advice.is_empty() {
            page.add(&adw::PreferencesGroup::builder().title("Nothing to set up").description("This PC records with what it has.").build());
        }
        for a in &advice {
            let g = adw::PreferencesGroup::builder().title(&a.title).description(&a.body).build();
            match &a.fix {
                Fix::OpenDrivers | Fix::GetDrivers => {
                    let have = a.fix == Fix::OpenDrivers;
                    let row = adw::ActionRow::builder()
                        .title("Phosphor Drivers")
                        .subtitle(if have { "Installed on this PC" } else { "Free, from the same place as this app" })
                        .build();
                    let b = gtk::Button::with_label(if have { "Open" } else { "Get it" });
                    b.set_valign(gtk::Align::Center);
                    b.add_css_class("suggested-action");
                    let (app, d, grp) = (self.clone(), dialog.clone(), g.clone());
                    b.connect_clicked(move |_| {
                        if have {
                            if Self::launch("phosphor-drivers", &[]) {
                                d.close();
                            } else {
                                app.toast("Phosphor Drivers didn't start.");
                            }
                        } else if Self::show_in_software("io.github.the_cate_tech.PhosphorDrivers") {
                            d.close();
                        } else {
                            // No software app here: the command does the same.
                            grp.add(&app.copy_row("sudo dnf install phosphor-drivers"));
                        }
                    });
                    row.add_suffix(&b);
                    g.add(&row);
                }
                Fix::Commands(list) => {
                    for c in list {
                        g.add(&self.copy_row(c));
                    }
                }
                Fix::Nothing => {}
            }
            page.add(&g);
        }

        if !advice.is_empty() {
            let g = adw::PreferencesGroup::new();
            let row = adw::ActionRow::builder()
                .title("After setting something up")
                .subtitle("Close Phosphor React and open it again; it looks at the PC when it starts.")
                .build();
            let off = gtk::Button::with_label("Don't remind me");
            off.set_valign(gtk::Align::Center);
            let (app, d) = (self.clone(), dialog.clone());
            let keys: Vec<String> = advice.iter().map(|a| a.key.to_string()).collect();
            off.connect_clicked(move |_| {
                {
                    let mut st = app.st.borrow_mut();
                    for k in &keys {
                        if !st.cfg.hardware_hints_off.contains(k) {
                            st.cfg.hardware_hints_off.push(k.clone());
                        }
                    }
                    st.cfg.save();
                }
                app.update_banner();
                d.close();
            });
            row.add_suffix(&off);
            g.add(&row);
            page.add(&g);
        }

        let tv = adw::ToolbarView::new();
        tv.add_top_bar(&adw::HeaderBar::new());
        tv.set_content(Some(&page));
        dialog.set_child(Some(&tv));
        dialog.present(Some(&self.ui.win));
    }

    /// The desktop agreed to share, but is any picture arriving? Four seconds
    /// after a start with none, start the preview over once; if that doesn't
    /// help, say so instead of showing a black box with no explanation.
    fn look_for_screen(self: &Rc<Self>) {
        let share = self.share.get();
        {
            let st = self.st.borrow();
            let eng = self.engine.borrow();
            if st.screen.is_none()
                || st.lost.contains(&Part::Screen)
                || matches!(st.phase, Phase::PlayingTest { .. })
                || eng.stats.last_screen_ms.load(Ordering::Relaxed) != 0
                || eng.running_for() < Duration::from_secs(4)
            {
                return;
            }
        }
        let step = match self.screen_check.get() {
            (id, n) if id == share => n,
            _ => 0,
        };
        let idle = self.st.borrow().phase == Phase::Idle;
        match step {
            0 if idle => {
                self.screen_check.set((share, 1));
                eprintln!("phosphor-react: no picture from the shared screen after 4 s; starting the preview again");
                self.restart_preview();
            }
            0 | 1 => {
                self.screen_check.set((share, 2));
                self.ui.screen_row.set_subtitle("Shared, but no picture is arriving");
                self.toast(if idle {
                    "No picture from the desktop yet. If you shared a window, bring it back on screen; otherwise choose again."
                } else {
                    "The screen isn't coming through. Still recording everything else."
                });
            }
            _ => {}
        }
    }

    fn show_diagnostics(&self) {
        let mut text = crate::diagnostics::report();
        let st = self.st.borrow();
        text.push_str("\nThis session\n");
        text.push_str(&format!(
            "  Screen picked: {}\n",
            st.screen.as_ref().map(|s| format!("node {}", s.node_id)).unwrap_or("no".into())
        ));
        text.push_str(&format!("  Cameras: {}\n", st.cameras.len()));
        for c in &st.cameras {
            text.push_str(&format!("    {} {}\n", c.path, c.label));
        }
        text.push_str(&format!(
            "  Phosphor Mic running: {}\n",
            if st.mics.iter().any(Mic::is_phosphor) { "yes" } else { "no" }
        ));
        text.push_str(&format!("  Recordings: {}\n", st.cfg.output_dir().display()));
        drop(st);
        let view = gtk::TextView::new();
        view.set_editable(false);
        view.set_monospace(true);
        view.set_wrap_mode(gtk::WrapMode::WordChar);
        view.set_left_margin(12);
        view.set_right_margin(12);
        view.set_top_margin(12);
        view.buffer().set_text(&text);
        let scroll = gtk::ScrolledWindow::builder().child(&view).vexpand(true).build();
        let copy = gtk::Button::with_label("Copy");
        let t = text.clone();
        copy.connect_clicked(move |b| b.clipboard().set_text(&t));
        let header = adw::HeaderBar::new();
        header.pack_start(&copy);
        let tv = adw::ToolbarView::new();
        tv.add_top_bar(&header);
        tv.set_content(Some(&scroll));
        let d = adw::Dialog::builder()
            .title("Diagnostics")
            .content_width(720)
            .content_height(560)
            .child(&tv)
            .build();
        d.present(Some(&self.ui.win));
    }

    fn show_about(&self) {
        let about = adw::AboutDialog::builder()
            .application_name("Phosphor React")
            .application_icon(APP_ID)
            .developer_name(crate::BYLINE)
            .version(env!("CARGO_PKG_VERSION"))
            .license_type(gtk::License::Gpl30)
            .copyright("© 2026 Dennis Walter Godowsky")
            .website("https://github.com/The-Cate-Tech/phosphor-react")
            .issue_url("https://github.com/The-Cate-Tech/phosphor-react/issues")
            .comments("Hop on and record: camera + screen, four fixed 1080p layouts, anamorphic desqueeze. 100% local, zero telemetry.")
            .build();
        about.present(Some(&self.ui.win));
    }
}
