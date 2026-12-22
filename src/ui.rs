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
use crate::engine::{self, Engine, Event, Mode, Plan};
use crate::layout::{Coverage, Layout};
use crate::portal::ScreenShare;
use crate::remux::{self, Target};
use crate::sysload::{self, Cpu};
use crate::theme::{Look, Themer};
use crate::APP_ID;

const TEST_SECONDS: u32 = 10;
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

fn human_minutes(min: u64) -> String {
    if min >= 120 {
        format!("{} h", min / 60)
    } else {
        format!("{min} min")
    }
}

pub fn build(app: &adw::Application) {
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
    let record_btn = gtk::Button::with_label("● Record");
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
    left.append(&overlay);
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
        .title("Screen or window")
        .subtitle("Nothing picked yet")
        .build();
    let pick_btn = gtk::Button::with_label("Choose…");
    pick_btn.set_valign(gtk::Align::Center);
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
    let (codec_row, _) = combo("Codec", &[Codec::H264.label(), Codec::Av1.label()]);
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

    let status = gtk::Label::new(Some(""));
    status.add_css_class("status-bar");
    status.add_css_class("dim-label");
    status.set_xalign(0.0);
    status.set_ellipsize(gtk::pango::EllipsizeMode::End);

    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.append(&main);
    body.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    body.append(&status);

    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&body));

    // ---------- header ----------
    let header = adw::HeaderBar::new();
    let menu = gio::Menu::new();
    menu.append(Some("Play last clip"), Some("app.play-last"));
    menu.append(Some("Open recordings folder"), Some("app.open-folder"));
    menu.append(Some("Diagnostics"), Some("app.diagnostics"));
    menu.append(Some("About Phosphor React"), Some("app.about"));
    let menu_btn = gtk::MenuButton::builder()
        .icon_name("open-menu-symbolic")
        .menu_model(&menu)
        .build();
    let mini_btn = gtk::ToggleButton::builder()
        .icon_name("view-restore-symbolic")
        .tooltip_text("Mini mode: just the controls, so you can work while recording")
        .build();
    header.pack_end(&menu_btn);
    header.pack_end(&mini_btn);
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&header);
    tv.set_content(Some(&toasts));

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
        }),
        engine: RefCell::new(engine),
        events,
        monitor,
        gpu: sysload::gpu_watch(),
        updating: Cell::new(true),
        _themer: themer,
        _monitor_watch: RefCell::new(None),
    });

    app_rc.load_widgets_from_config();
    app_rc.refresh_devices();
    app_rc.refresh_encoders();
    app_rc.updating.set(false);
    app_rc.connect_signals(&pick_btn, &lens_new, &lens_edit, &tune_btn, &folder_btn, &mini_btn);
    app_rc.install_actions(app);
    app_rc.start_timers();
    app_rc.watch_devices();
    app_rc.restart_preview();

    let a = app_rc.clone();
    win.connect_close_request(move |_| {
        a.engine.borrow_mut().shutdown();
        a.st.borrow().cfg.save();
        glib::Propagation::Proceed
    });
    win.present();
}

impl App {
    fn toast(&self, msg: &str) {
        let t = adw::Toast::new(msg);
        t.set_timeout(6);
        self.ui.toasts.add_toast(t);
    }

    /// The test take recorded fine but there's nothing here to decode it.
    /// It plays sound only; say why, and where the fix is.
    fn toast_no_playback(&self) {
        let codec = Codec::from_id(&self.st.borrow().cfg.codec);
        let t = adw::Toast::new(&format!(
            "The test recorded fine, but this PC can't show {} video. Playing sound only.",
            codec.label()
        ));
        t.set_timeout(12);
        t.set_button_label(Some("How to fix"));
        t.set_action_name(Some("app.diagnostics"));
        self.ui.toasts.add_toast(t);
    }

    fn plan(&self) -> Plan {
        let st = self.st.borrow();
        let c = &st.cfg;
        Plan {
            camera_path: c.camera_path.clone(),
            mirror: c.mirror,
            lens: c.lens().geom(),
            layout: Layout::from_id(&c.layout),
            mic: c.mic.clone(),
            desktop_audio: c.desktop_audio,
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

    fn restart_preview(&self) {
        if self.st.borrow().phase != Phase::Idle {
            return;
        }
        let plan = self.plan();
        let st = self.st.borrow();
        let res = self.engine.borrow_mut().start(Mode::Preview, &plan, st.screen.as_ref());
        drop(st);
        if let Err(e) = res {
            self.toast(&e);
        }
        self.update_buttons();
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
        self.ui.codec_row.set_selected(if Codec::from_id(&c.codec) == Codec::Av1 { 1 } else { 0 });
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
        let mut cam_items = vec!["None".to_string()];
        cam_items.extend(cams.iter().map(|c| format!("{} ({})", c.label, c.path)));
        refill(&self.ui.cam_list, &cam_items);
        let cam_sel = st
            .cfg
            .camera_path
            .as_ref()
            .and_then(|p| cams.iter().position(|c| &c.path == p))
            .map(|i| i + 1)
            .unwrap_or(0);
        self.ui.cam_row.set_selected(cam_sel as u32);
        if cam_sel == 0 && st.cfg.camera_path.is_some() && !cams.is_empty() {
            // Remembered camera is unplugged: keep the setting for when it returns.
        }

        let mut mic_items = vec!["None".to_string()];
        mic_items.extend(mics.iter().map(|m| m.label.clone()));
        refill(&self.ui.mic_list, &mic_items);
        // Phosphor Mic wins when it's running and nothing else was chosen on purpose.
        let phosphor = mics.iter().position(Mic::is_phosphor);
        let chosen = st.cfg.mic.as_ref().and_then(|n| mics.iter().position(|m| &m.name == n));
        let mic_sel = match (chosen, phosphor) {
            (Some(i), _) => Some(i),
            (None, Some(p)) => Some(p),
            (None, None) => if mics.is_empty() { None } else { Some(0) },
        };
        if let Some(i) = mic_sel {
            st.cfg.mic = Some(mics[i].name.clone());
        }
        self.ui.mic_row.set_selected(mic_sel.map(|i| i as u32 + 1).unwrap_or(0));
        st.cameras = cams;
        st.mics = mics;
        drop(st);
        self.updating.set(was);
    }

    fn refresh_encoders(&self) {
        let was = self.updating.replace(true);
        let mut st = self.st.borrow_mut();
        let codec = Codec::from_id(&st.cfg.codec);
        let encs = encoders::available(codec);
        let mut items = vec!["Auto".to_string()];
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
                rb.set_label("● Record");
                rb.set_sensitive(true);
                tb.set_label("Test");
                tb.set_sensitive(true);
                self.ui.rec_pill.set_label("PREVIEW");
                self.ui.rec_pill.remove_css_class("live");
            }
            Phase::Recording { .. } => {
                rb.set_label("■ Stop");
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
                rb.set_label(if test { "● Record" } else { "Saving…" });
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
        let busy = phase != Phase::Idle;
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
        pick_btn: &gtk::Button,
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
            let path = if i == 0 { None } else { a.st.borrow().cameras.get(i - 1).map(|c| c.path.clone()) };
            a.st.borrow_mut().cfg.camera_path = path;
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
            let name = if i == 0 { None } else { a.st.borrow().mics.get(i - 1).map(|m| m.name.clone()) };
            a.st.borrow_mut().cfg.mic = name;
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
            let c = if r.selected() == 1 { Codec::Av1 } else { Codec::H264 };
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
        pick_btn.connect_clicked(move |_| a.pick_screen());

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
            if std::process::Command::new("phosphor-mic").spawn().is_err() {
                a.toast("Couldn't start Phosphor Mic. Is it installed and on your PATH?");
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
                a.ui.win.set_default_size(620, 140);
                a.ui.win.unmaximize();
            } else {
                a.ui.win.set_default_size(1400, 860);
            }
        });
    }

    fn install_actions(self: &Rc<Self>, app: &adw::Application) {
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
        add("play-last", Box::new(move || a.play_last()));
        let a = self.clone();
        add("open-folder", Box::new(move || a.open_folder()));
        let a = self.clone();
        add("diagnostics", Box::new(move || a.show_diagnostics()));
        let a = self.clone();
        add("about", Box::new(move || a.show_about()));
        for (i, l) in Layout::ALL.iter().enumerate() {
            let a = self.clone();
            add(&format!("layout-{}", l.id()), Box::new(move || a.ui.layout_btns[i].set_active(true)));
            app.set_accels_for_action(&format!("app.layout-{}", l.id()), &[&format!("<Alt>{}", i + 1)]);
        }
        app.set_accels_for_action("app.record", &["<Control>r"]);
        app.set_accels_for_action("app.test", &["<Control>t"]);
    }

    // ---------------- screen picker ----------------

    fn pick_screen(self: &Rc<Self>) {
        let (token, cursor) = {
            let st = self.st.borrow();
            (st.cfg.screen_restore_token.clone(), st.cfg.show_cursor)
        };
        let a = self.clone();
        glib::spawn_future_local(async move {
            // Drop the old share first so the portal doesn't stack sessions.
            a.engine.borrow_mut().shutdown();
            a.st.borrow_mut().screen = None;
            match crate::portal::pick(token, cursor).await {
                Ok(share) => {
                    let what = if share.is_window { "Window" } else { "Screen" };
                    let size = share.size.map(|(w, h)| format!(" · {w}×{h}")).unwrap_or_default();
                    a.ui.screen_row.set_subtitle(&format!("{what} picked{size}"));
                    let mut st = a.st.borrow_mut();
                    if share.restore_token.is_some() {
                        st.cfg.screen_restore_token = share.restore_token.clone();
                    }
                    st.screen = Some(share);
                    st.cfg.save();
                }
                Err(e) => {
                    // A stale restore token is the usual cause; forget it.
                    a.st.borrow_mut().cfg.screen_restore_token = None;
                    a.toast(&e);
                }
            }
            a.restart_preview();
        });
    }

    // ---------------- record / test ----------------

    fn file_name(&self) -> String {
        let st = self.st.borrow();
        let codec = Codec::from_id(&st.cfg.codec);
        let enc = encoders::pick(codec, &st.cfg.encoder).map(|e| e.short).unwrap_or("none");
        let q = Quality::from_id(&st.cfg.quality).label();
        let stamp = chrono::Local::now().format("%Y-%m-%d_%H-%M-%S");
        format!("React_{stamp}_{}-{}_{}.mkv", codec.tag(), enc.replace(' ', ""), q)
    }

    fn toggle_record(self: &Rc<Self>) {
        let phase = self.st.borrow().phase.clone();
        match phase {
            Phase::Idle => {
                let codec = Codec::from_id(&self.st.borrow().cfg.codec);
                if encoders::pick(codec, "auto").is_none() {
                    self.toast(encoders::install_hint(codec));
                    return;
                }
                let dir = self.st.borrow().cfg.output_dir();
                if let Err(e) = std::fs::create_dir_all(&dir) {
                    self.toast(&format!("Can't create {}: {e}", dir.display()));
                    return;
                }
                let path = dir.join(self.file_name());
                let plan = self.plan();
                let res = {
                    let st = self.st.borrow();
                    self.engine.borrow_mut().start(Mode::Record(path.clone()), &plan, st.screen.as_ref())
                };
                match res {
                    Ok(()) => {
                        self.st.borrow_mut().phase = Phase::Recording { started: Instant::now(), path };
                    }
                    Err(e) => {
                        self.toast(&e);
                        self.restart_preview();
                    }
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
        let phase = self.st.borrow().phase.clone();
        match phase {
            Phase::Idle => {
                let codec = Codec::from_id(&self.st.borrow().cfg.codec);
                if encoders::pick(codec, "auto").is_none() {
                    self.toast(encoders::install_hint(codec));
                    return;
                }
                let dir = glib::user_cache_dir().join("phosphor-react");
                let _ = std::fs::create_dir_all(&dir);
                let path = dir.join("test-take.mkv");
                let _ = std::fs::remove_file(&path);
                let plan = self.plan();
                let res = {
                    let st = self.st.borrow();
                    self.engine.borrow_mut().start(Mode::Test(path.clone()), &plan, st.screen.as_ref())
                };
                match res {
                    Ok(()) => {
                        self.st.borrow_mut().phase = Phase::Testing { path };
                        self.toast("Test take: talk normally, and clap once where the camera sees your hands.");
                        let a = self.clone();
                        glib::timeout_add_local_once(Duration::from_secs(TEST_SECONDS as u64), move || {
                            if matches!(a.st.borrow().phase, Phase::Testing { .. }) {
                                a.toggle_test();
                            }
                        });
                    }
                    Err(e) => {
                        self.toast(&e);
                        self.restart_preview();
                    }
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

    /// If EOS never arrives (a source hung), stop anyway: MKV is readable
    /// up to the last written cluster.
    fn finish_watchdog(self: &Rc<Self>) {
        let a = self.clone();
        glib::timeout_add_local_once(Duration::from_secs(8), move || {
            if matches!(a.st.borrow().phase, Phase::Finishing { .. }) {
                a.events.borrow_mut().push_back(Event::Eos);
            }
        });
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
                    self.engine.borrow_mut().shutdown();
                    self.st.borrow_mut().phase = Phase::Idle;
                    self.update_buttons();
                    self.restart_preview();
                    self.post_process(path);
                }
                (Event::Eos, Phase::Finishing { path, test: true }) => {
                    let clap = self.engine.borrow().clap_result();
                    self.st.borrow_mut().clap_offer = Some(clap);
                    let r = self.engine.borrow_mut().play_file(&path);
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
                (Event::Error(e), phase) => {
                    eprintln!("phosphor-react: {e}");
                    match phase {
                        Phase::Recording { path, .. } | Phase::Finishing { path, test: false } => {
                            self.toast(&format!("Recording stopped: {e}"));
                            self.engine.borrow_mut().shutdown();
                            self.st.borrow_mut().phase = Phase::Idle;
                            self.update_buttons();
                            self.restart_preview();
                            if path.exists() {
                                self.post_process(path);
                            }
                        }
                        Phase::Idle => {
                            self.toast(&e);
                            self.engine.borrow_mut().shutdown();
                        }
                        Phase::Testing { path } | Phase::Finishing { path, test: true } | Phase::PlayingTest { path } => {
                            self.toast(&e);
                            self.end_test_playback(path);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn end_test_playback(self: &Rc<Self>, path: PathBuf) {
        self.engine.borrow_mut().shutdown();
        let _ = std::fs::remove_file(&path);
        self.st.borrow_mut().phase = Phase::Idle;
        self.update_buttons();
        self.restart_preview();
        let offer = self.st.borrow_mut().clap_offer.take();
        match offer {
            Some(Ok(r)) => self.offer_offset(r.offset_ms),
            Some(Err(e)) => self.toast(&format!("Test done. Clap sync: {e}")),
            None => {}
        }
    }

    fn offer_offset(self: &Rc<Self>, ms: i64) {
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
        let (mov, mp4) = {
            let c = &self.st.borrow().cfg;
            (c.mov_master, c.also_mp4)
        };
        let a = self.clone();
        glib::spawn_future_local(async move {
            let mut master = mkv.clone();
            let mut notes: Vec<String> = Vec::new();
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
            t.set_button_label(Some("Play"));
            t.set_action_name(Some("app.play-last"));
            t.set_timeout(10);
            a.ui.toasts.add_toast(t);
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
            glib::ControlFlow::Continue
        });
    }

    fn free_bytes(&self) -> Option<u64> {
        let dir = self.st.borrow().cfg.output_dir();
        let _ = std::fs::create_dir_all(&dir);
        gio::File::for_path(&dir)
            .query_filesystem_info("filesystem::free", gio::Cancellable::NONE)
            .ok()
            .map(|i| i.attribute_uint64("filesystem::free"))
    }

    fn tick(&self) {
        let stats = self.engine.borrow().stats.clone();
        let now = engine::now_ms();
        let mut st = self.st.borrow_mut();

        // --- REC pill
        match &st.phase {
            Phase::Recording { started, .. } => {
                let s = started.elapsed().as_secs();
                self.ui.rec_pill.set_label(&format!("● REC {:02}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60));
            }
            Phase::Testing { .. } => self.ui.rec_pill.set_label("● TEST TAKE"),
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
        let codec = Codec::from_id(&st.cfg.codec);
        let enc = encoders::pick(codec, &st.cfg.encoder);
        let enc_label = enc
            .map(|e| format!("{} · {} ({})", codec.label(), e.short, e.runs_on))
            .unwrap_or_else(|| format!("{} · no encoder", codec.label()));
        let kbps = Quality::from_id(&st.cfg.quality).kbps(codec, st.cfg.fps) as u64;
        let tracks = if st.cfg.separate_tracks && st.cfg.desktop_audio && st.cfg.mic.is_some() { 2 } else { 1 };
        let bytes_per_min = (kbps + 2304 * tracks) * 1000 / 8 * 60;
        drop(st);
        let free = self.free_bytes();
        let st = self.st.borrow();
        let remain = free.map(|f| human_minutes(f / bytes_per_min.max(1))).unwrap_or("?".into());
        let recording = !matches!(st.phase, Phase::Idle | Phase::PlayingTest { .. });
        let live = if recording {
            format!("   encode {fps} fps · dropped {dropped}")
        } else {
            String::new()
        };
        self.ui.status.set_label(&format!(
            "{enc_label}{live} · CPU {cpu} · GPU {gpu} · {remain} left on disk"
        ));

        // --- ready light
        let mut bad: Vec<String> = Vec::new();
        let mut warn: Vec<String> = Vec::new();
        if enc.is_none() {
            bad.push(format!("No {} encoder (see Diagnostics)", codec.label()));
        }
        if st.cfg.camera_path.is_some() {
            let last = stats.last_camera_ms.load(Ordering::Relaxed);
            if last == 0 || now.saturating_sub(last) > 2000 {
                bad.push("Camera: no signal".into());
            }
            let lens = st.cfg.lens();
            if lens.squeeze > 1.0 {
                // Fine, just make it visible.
            }
        }
        let layout = Layout::from_id(&st.cfg.layout);
        if st.screen.is_none() && layout != Layout::Cam {
            warn.push("No screen picked".into());
        }
        match st.cfg.mic.as_deref() {
            None => warn.push("No mic".into()),
            Some(n) if n != devices::PHOSPHOR_MIC_NODE => warn.push("Mic isn't Phosphor Mic".into()),
            _ => {}
        }
        if now.saturating_sub(stats.last_clip_ms.load(Ordering::Relaxed)) < 3000 {
            bad.push("Clipping: turn the mic down".into());
        }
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
            r.set_label(&format!("● {}", bad.join(" · ")));
        } else if !warn.is_empty() {
            r.add_css_class("ready-warn");
            r.set_label(&format!("● {}", warn.join(" · ")));
        } else {
            r.add_css_class("ready-ok");
            r.set_label("● Ready");
        }
        if st.phase == Phase::Idle {
            if bad.is_empty() && warn.is_empty() {
                self.ui.record_btn.add_css_class("suggested-action");
            } else {
                self.ui.record_btn.remove_css_class("suggested-action");
            }
        } else {
            self.ui.record_btn.remove_css_class("suggested-action");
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
                        let before = a2.st.borrow().cfg.mic.clone();
                        let cam_before = a2.st.borrow().cameras.clone();
                        a2.refresh_devices();
                        let changed = before != a2.st.borrow().cfg.mic || cam_before != a2.st.borrow().cameras;
                        if changed && a2.st.borrow().phase == Phase::Idle {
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
        save.connect_clicked(move |_| {
            let n = name.text().trim().to_string();
            if n.is_empty() {
                a.toast("Give the lens a name.");
                return;
            }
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
            .developer_name("Dennis Walter Godowsky")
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
