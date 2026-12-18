mod artwork;
mod island;
mod lyrics;
mod rpc_client;
mod visualizer;

use am_core::config::AppConfig;
use am_core::dsp::{builtin_dsp_presets, EQ_FREQUENCIES};
use am_core::ipc::LiveTrackState;
use am_core::layout::{LayoutConfig, LayoutPreset};
use am_theming::{extract_chameleon_hex, ThemeManager};
use artwork::{load_picture_async, resolve_artwork_url};
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, CenterBox, ContentFit, CssProvider, Entry, EventControllerKey,
    EventControllerMotion, FlowBox, Label, ListBox, ListBoxRow, Orientation, Overflow, Overlay,
    Picture, PolicyType, Scale, ScrolledWindow, SearchEntry, SelectionMode, Stack, Switch,
};
use libadwaita as adw;
use libadwaita::prelude::*;
use lyrics::{fetch_synced_lyrics, LyricLine};
use rpc_client::{rpc_call, spawn_event_listener, DaemonEvent};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime};
use visualizer::FftVisualizer;

const POLISH_CSS: &str = include_str!("style.css");

#[derive(Debug, Clone)]
struct CliOpts {
    mode: String,
    edge: String,
    opacity: Option<f64>,
    layout: Option<LayoutPreset>,
    app_id: Option<String>,
}

impl CliOpts {
    fn parse() -> Self {
        let mut mode = "main".to_string();
        let mut edge = "top".to_string();
        let mut opacity = None;
        let mut layout = None;
        let mut app_id = None;

        let mut args = std::env::args().skip(1);
        while let Some(a) = args.next() {
            if let Some(v) = a.strip_prefix("--mode=") {
                mode = v.to_string();
            } else if a == "--mini" {
                mode = "mini".into();
            } else if a == "--island" {
                mode = "island".into();
            } else if let Some(v) = a.strip_prefix("--edge=") {
                edge = v.to_string();
            } else if let Some(v) = a.strip_prefix("--window-opacity=") {
                opacity = v.parse::<f64>().ok();
            } else if a == "--window-opacity" {
                if let Some(v) = args.next() {
                    opacity = v.parse::<f64>().ok();
                }
            } else if let Some(v) = a.strip_prefix("--layout=") {
                layout = LayoutPreset::from_name(v);
            } else if let Some(v) = a.strip_prefix("--app-id=") {
                app_id = Some(v.to_string());
            }
        }
        Self {
            mode,
            edge,
            opacity,
            layout,
            app_id,
        }
    }
}

#[derive(Debug, Clone)]
struct MediaItem {
    id: String,
    title: String,
    subtitle: String,
    album: String,
    artwork_url: String,
    duration_secs: u64,
    play_kind: String, // "song" | "playlist" | "album"
    is_library: bool,
}

#[derive(Debug, Clone)]
struct DaemonSnapshot {
    connected: bool,
    worker_connected: bool,
    authorized: bool,
    daemon_rss_mb: f64,
    track: LiveTrackState,
}

fn fmt_time(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

fn self_rss_mb() -> f64 {
    if let Ok(statm) = std::fs::read_to_string("/proc/self/statm") {
        if let Some(pages) = statm
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse::<u64>().ok())
        {
            return ((pages * 4096) as f64) / (1024.0 * 1024.0);
        }
    }
    0.0
}

fn load_css_into_provider(
    provider: &CssProvider,
    tm: &ThemeManager,
    chameleon: Option<&str>,
    opacity: f64,
) {
    let mut css = tm
        .active()
        .to_gtk4_css(&tm.active_font().css, chameleon, opacity);
    css.push('\n');
    css.push_str(POLISH_CSS);
    let custom_path = AppConfig::config_dir().join("custom.css");
    if let Ok(custom) = std::fs::read_to_string(custom_path) {
        css.push('\n');
        css.push_str(&custom);
    }
    provider.load_from_string(&css);
}

fn parse_media_items(arr: &[Value], play_kind: &str, is_library: bool, art_px: u32) -> Vec<MediaItem> {
    arr.iter()
        .filter_map(|item| {
            let id = item.get("id")?.as_str()?.to_string();
            let attrs = item.get("attributes")?;
            let title = attrs
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("Untitled")
                .to_string();
            let subtitle = attrs
                .get("artistName")
                .or_else(|| attrs.get("curatorName"))
                .and_then(|v| v.as_str())
                .unwrap_or(if play_kind == "playlist" { "Playlist" } else { "" })
                .to_string();
            let album = attrs
                .get("albumName")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let art_tpl = attrs
                .pointer("/artwork/url")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let artwork_url = resolve_artwork_url(art_tpl, art_px);
            let duration_secs = attrs
                .get("durationInMillis")
                .and_then(|v| v.as_u64())
                .map(|ms| ms / 1000)
                .unwrap_or(0);
            Some(MediaItem {
                id,
                title,
                subtitle,
                album,
                artwork_url,
                duration_secs,
                play_kind: play_kind.to_string(),
                is_library,
            })
        })
        .collect()
}

/// Builds a compact horizontal song row with 40x40 rounded thumbnail, album column & duration.
fn build_song_row(item: &MediaItem) -> ListBoxRow {
    let row = ListBoxRow::new();
    let h = GtkBox::new(Orientation::Horizontal, 12);
    h.add_css_class("amfl-song-row");
    h.set_valign(Align::Center);

    // 40x40 rounded thumbnail
    let thumb_frame = GtkBox::new(Orientation::Vertical, 0);
    thumb_frame.set_size_request(40, 40);
    thumb_frame.set_overflow(Overflow::Hidden);
    thumb_frame.add_css_class("amfl-row-thumb");
    let pic = Picture::new();
    pic.set_size_request(40, 40);
    pic.set_content_fit(ContentFit::Cover);
    load_picture_async(&pic, item.artwork_url.clone());
    thumb_frame.append(&pic);

    // Play button
    let play_b = Button::from_icon_name("media-playback-start-symbolic");
    play_b.add_css_class("amfl-skip-btn");
    let id_c = item.id.clone();
    let kind_c = item.play_kind.clone();
    play_b.connect_clicked(move |_| {
        let (i, k) = (id_c.clone(), kind_c.clone());
        std::thread::spawn(move || {
            let _ = rpc_call("playback.play_id", json!({ "kind": k, "id": i }));
        });
    });

    // Title + Artist stack
    let meta = GtkBox::new(Orientation::Vertical, 2);
    meta.set_hexpand(true);
    let t_lbl = Label::new(Some(&item.title));
    t_lbl.set_halign(Align::Start);
    t_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    t_lbl.add_css_class("amfl-row-title");
    let a_lbl = Label::new(Some(&item.subtitle));
    a_lbl.set_halign(Align::Start);
    a_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    a_lbl.add_css_class("amfl-row-sub");
    meta.append(&t_lbl);
    meta.append(&a_lbl);

    // Album column
    let alb_lbl = Label::new(Some(&item.album));
    alb_lbl.set_halign(Align::Start);
    alb_lbl.set_width_chars(20);
    alb_lbl.set_max_width_chars(24);
    alb_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    alb_lbl.add_css_class("amfl-row-sub");

    // Duration column
    let dur_str = if item.duration_secs > 0 {
        fmt_time(item.duration_secs as f64)
    } else {
        "—".into()
    };
    let dur_lbl = Label::new(Some(&dur_str));
    dur_lbl.set_halign(Align::End);
    dur_lbl.set_width_chars(5);
    dur_lbl.add_css_class("amfl-row-dur");

    h.append(&thumb_frame);
    h.append(&play_b);
    h.append(&meta);
    h.append(&alb_lbl);
    h.append(&dur_lbl);
    row.set_child(Some(&h));
    row
}

/// Builds a 160x160 artwork card with hover play-button overlay for Playlists, Albums, and Recently Added.
fn build_artwork_card(item: &MediaItem) -> GtkBox {
    let card = GtkBox::new(Orientation::Vertical, 0);
    card.set_size_request(180, -1);
    card.add_css_class("amfl-art-card");

    let overlay = Overlay::new();

    let cover_frame = GtkBox::new(Orientation::Vertical, 0);
    cover_frame.set_size_request(160, 160);
    cover_frame.set_overflow(Overflow::Hidden);
    cover_frame.add_css_class("amfl-card-cover-frame");

    let pic = Picture::new();
    pic.set_size_request(160, 160);
    pic.set_content_fit(ContentFit::Cover);
    load_picture_async(&pic, item.artwork_url.clone());
    cover_frame.append(&pic);
    overlay.set_child(Some(&cover_frame));

    let play_btn = Button::from_icon_name("media-playback-start-symbolic");
    play_btn.add_css_class("amfl-card-play");
    play_btn.set_halign(Align::End);
    play_btn.set_valign(Align::End);
    play_btn.set_margin_end(10);
    play_btn.set_margin_bottom(10);
    let id_c = item.id.clone();
    let kind_c = item.play_kind.clone();
    play_btn.connect_clicked(move |_| {
        let (i, k) = (id_c.clone(), kind_c.clone());
        std::thread::spawn(move || {
            let _ = rpc_call("playback.play_id", json!({ "kind": k, "id": i }));
        });
    });
    overlay.add_overlay(&play_btn);

    let title_lbl = Label::new(Some(&item.title));
    title_lbl.set_halign(Align::Start);
    title_lbl.set_max_width_chars(20);
    title_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    title_lbl.add_css_class("amfl-card-title");

    let sub_lbl = Label::new(Some(&item.subtitle));
    sub_lbl.set_halign(Align::Start);
    sub_lbl.set_max_width_chars(20);
    sub_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    sub_lbl.add_css_class("amfl-card-sub");

    card.append(&overlay);
    card.append(&title_lbl);
    card.append(&sub_lbl);
    card
}

fn main() {
    let opts = CliOpts::parse();

    let resolved_app_id = opts.app_id.clone().unwrap_or_else(|| match opts.mode.as_str() {
        "mini" => "com.applemusic.Linux.Mini".into(),
        "island" => "com.applemusic.Linux.Island".into(),
        _ => "com.applemusic.Linux".into(),
    });

    let app = adw::Application::builder()
        .application_id(&resolved_app_id)
        .build();

    let opts_rc = Rc::new(opts);
    app.connect_activate(move |app| {
        let mut layout_cfg = LayoutConfig::load();
        if let Some(op) = opts_rc.opacity {
            layout_cfg.window_opacity = op.clamp(0.15, 1.0);
        }
        if let Some(lp) = opts_rc.layout {
            layout_cfg.active = lp;
        }
        if opts_rc.edge != "top" {
            layout_cfg.island_edge = opts_rc.edge.clone();
        }

        let app_cfg = AppConfig::load();
        let mut tm = ThemeManager::default();
        tm.load_spicetify_dir(&AppConfig::themes_dir());
        tm.select_by_name(&app_cfg.active_theme);
        tm.select_font(&app_cfg.active_font);

        let provider = CssProvider::new();
        load_css_into_provider(&provider, &tm, None, layout_cfg.window_opacity);
        if let Some(display) = gdk::Display::default() {
            gtk4::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }

        let ev_rx = spawn_event_listener();

        match opts_rc.mode.as_str() {
            "island" => island::build_dynamic_island(app, &layout_cfg.island_edge, ev_rx),
            "mini" => build_mini_window(app, ev_rx, provider, tm, layout_cfg),
            _ => build_main_window(app, ev_rx, provider, tm, app_cfg, layout_cfg),
        }
    });

    app.run_with_args::<&str>(&[]);
}

fn build_mini_window(
    app: &adw::Application,
    ev_rx: mpsc::Receiver<DaemonEvent>,
    _provider: CssProvider,
    tm: ThemeManager,
    layout_cfg: LayoutConfig,
) {
    let win = adw::ApplicationWindow::builder()
        .application(app)
        .title("Apple Music Mini")
        .default_width(380)
        .default_height(126)
        .resizable(false)
        .build();
    win.add_css_class("amfl-transparent");

    let root = GtkBox::new(Orientation::Vertical, 8);
    root.set_margin_top(12);
    root.set_margin_bottom(12);
    root.set_margin_start(14);
    root.set_margin_end(14);

    let top = GtkBox::new(Orientation::Horizontal, 10);
    let title_lbl = Label::new(Some("Apple Music"));
    title_lbl.set_hexpand(true);
    title_lbl.set_halign(Align::Start);
    title_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    title_lbl.add_css_class("amfl-bar-title");

    let prev = Button::from_icon_name("media-skip-backward-symbolic");
    prev.add_css_class("amfl-skip-btn");
    let play = Button::from_icon_name("media-playback-start-symbolic");
    play.add_css_class("amfl-play-btn");
    let next = Button::from_icon_name("media-skip-forward-symbolic");
    next.add_css_class("amfl-skip-btn");

    prev.connect_clicked(|_| {
        std::thread::spawn(|| {
            let _ = rpc_call("playback.previous", json!({}));
        });
    });
    play.connect_clicked(|_| {
        std::thread::spawn(|| {
            let _ = rpc_call("playback.toggle", json!({}));
        });
    });
    next.connect_clicked(|_| {
        std::thread::spawn(|| {
            let _ = rpc_call("playback.next", json!({}));
        });
    });

    top.append(&title_lbl);
    top.append(&prev);
    top.append(&play);
    top.append(&next);

    let viz = Rc::new(FftVisualizer::new(340, 32));
    viz.set_accent_hex(&tm.active().accent);

    let last_activity = Rc::new(Cell::new(Instant::now()));
    let motion = EventControllerMotion::new();
    {
        let la = last_activity.clone();
        motion.connect_motion(move |_, _, _| la.set(Instant::now()));
    }
    win.add_controller(motion);

    root.append(&top);
    root.append(&viz.area);
    win.set_content(Some(&root));
    win.present();

    let rx = Rc::new(ev_rx);
    let idle_secs = layout_cfg.idle_timeout_secs;
    let idle_enabled = layout_cfg.idle_visualizer_mode;
    glib::timeout_add_local(Duration::from_millis(45), move || {
        while let Ok(ev) = rx.try_recv() {
            match ev {
                DaemonEvent::TrackState(t) => {
                    let s = if t.title.is_empty() {
                        "Apple Music".into()
                    } else {
                        format!("{} — {}", t.title, t.artist)
                    };
                    title_lbl.set_text(&s);
                    play.set_icon_name(if t.status == "Playing" {
                        "media-playback-pause-symbolic"
                    } else {
                        "media-playback-start-symbolic"
                    });
                }
                DaemonEvent::Fft(bars) => viz.update_bars(&bars),
                _ => {}
            }
        }
        if idle_enabled {
            let is_idle = last_activity.get().elapsed() >= Duration::from_secs(idle_secs);
            prev.set_visible(!is_idle);
            next.set_visible(!is_idle);
        }
        glib::ControlFlow::Continue
    });
}

fn build_main_window(
    app: &adw::Application,
    ev_rx: mpsc::Receiver<DaemonEvent>,
    provider: CssProvider,
    tm: ThemeManager,
    app_cfg: AppConfig,
    layout_cfg: LayoutConfig,
) {
    let tm_rc = Rc::new(RefCell::new(tm));
    let layout_rc = Rc::new(RefCell::new(layout_cfg));
    let chameleon_hex: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let current_track = Rc::new(RefCell::new(LiveTrackState::default()));
    let synced_lyrics: Rc<RefCell<Vec<LyricLine>>> = Rc::new(RefCell::new(Vec::new()));
    let last_art_url = Rc::new(RefCell::new(String::new()));
    let last_lyrics_id = Rc::new(RefCell::new(String::new()));
    let last_activity = Rc::new(Cell::new(Instant::now()));
    let is_scrubbing = Rc::new(Cell::new(false));
    let sidebar_playlists_loaded = Rc::new(Cell::new(false));

    let win = adw::ApplicationWindow::builder()
        .application(app)
        .title("Apple Music")
        .default_width(1140)
        .default_height(740)
        .build();
    win.set_size_request(840, 560);
    win.add_css_class("amfl-window");
    win.add_css_class("amfl-transparent");

    let motion = EventControllerMotion::new();
    {
        let la = last_activity.clone();
        motion.connect_motion(move |_, _, _| la.set(Instant::now()));
    }
    win.add_controller(motion);

    let outer = GtkBox::new(Orientation::Vertical, 0);

    // --- Header Bar (clean spacing, Linux Ctrl+K Search) ---
    let header = adw::HeaderBar::new();
    let header_title = Label::new(Some("Apple Music"));
    header_title.add_css_class("amfl-bar-title");
    header.set_title_widget(Some(&header_title));

    let sidebar_toggle_btn = Button::from_icon_name("sidebar-show-symbolic");
    sidebar_toggle_btn.set_tooltip_text(Some("Toggle Sidebar (Ctrl+B)"));
    header.pack_start(&sidebar_toggle_btn);

    let auth_btn = Button::with_label("Sign in");
    auth_btn.add_css_class("amfl-accent-btn");
    let (error_tx, error_rx) = mpsc::channel::<String>();
    let bind_action = |button: &Button, method: &'static str| {
        let errors = error_tx.clone();
        button.connect_clicked(move |_| {
            let errors = errors.clone();
            std::thread::spawn(move || {
                if let Err(err) = rpc_call(method, json!({})) {
                    let _ = errors.send(err.to_string());
                }
            });
        });
    };
    bind_action(&auth_btn, "auth.login");
    header.pack_end(&auth_btn);

    let cmd_btn = Button::with_label("Ctrl+K Search");
    cmd_btn.set_tooltip_text(Some("Open Command Palette (Ctrl+K)"));
    cmd_btn.set_margin_end(6);
    header.pack_end(&cmd_btn);

    outer.append(&header);

    // --- Main Split: Fixed 220px Sidebar + Content Stack ---
    let body = GtkBox::new(Orientation::Horizontal, 0);
    body.set_vexpand(true);

    let sidebar = GtkBox::new(Orientation::Vertical, 2);
    sidebar.add_css_class("amfl-sidebar");
    sidebar.set_width_request(220);
    sidebar.set_hexpand(false);

    let stack = Stack::new();
    stack.set_hexpand(true);
    stack.set_vexpand(true);
    stack.set_transition_type(gtk4::StackTransitionType::Crossfade);

    let nav_heading = Label::new(Some("APPLE MUSIC"));
    nav_heading.set_halign(Align::Start);
    nav_heading.add_css_class("amfl-sidebar-heading");
    sidebar.append(&nav_heading);

    let nav_buttons: Rc<RefCell<Vec<(String, Button)>>> = Rc::new(RefCell::new(Vec::new()));
    let nav_items = [
        ("discover", "♫  Search & Discover"),
        ("library", "▤  Library"),
        ("lyrics", "❝  Synced Lyrics"),
        ("dsp", "🎚  Studio EQ & DSP"),
        ("appearance", "✦  Themes & Layouts"),
    ];

    let set_active_nav: Rc<dyn Fn(&str)> = {
        let btns = nav_buttons.clone();
        let st = stack.clone();
        Rc::new(move |target: &str| {
            st.set_visible_child_name(target);
            for (name, btn) in btns.borrow().iter() {
                if name == target {
                    btn.add_css_class("amfl-nav-active");
                } else {
                    btn.remove_css_class("amfl-nav-active");
                }
            }
        })
    };

    for (idx, (page, label)) in nav_items.iter().enumerate() {
        let btn = Button::new();
        let lbl = Label::new(Some(label));
        lbl.set_halign(Align::Start);
        btn.set_child(Some(&lbl));
        btn.add_css_class("amfl-nav-btn");
        if idx == 0 {
            btn.add_css_class("amfl-nav-active");
        }
        let setter = set_active_nav.clone();
        let p = (*page).to_string();
        btn.connect_clicked(move |_| setter(&p));
        sidebar.append(&btn);
        nav_buttons.borrow_mut().push(((*page).to_string(), btn));
    }

    // Sidebar Pinned / Recent Playlists section with 20x20 thumbnails
    let pl_heading = Label::new(Some("PLAYLISTS"));
    pl_heading.set_halign(Align::Start);
    pl_heading.add_css_class("amfl-sidebar-heading");
    sidebar.append(&pl_heading);

    let sidebar_pl_box = GtkBox::new(Orientation::Vertical, 2);
    let sidebar_pl_placeholder = Label::new(Some("Sign in to load playlists"));
    sidebar_pl_placeholder.set_halign(Align::Start);
    sidebar_pl_placeholder.set_margin_start(10);
    sidebar_pl_placeholder.add_css_class("amfl-row-sub");
    sidebar_pl_box.append(&sidebar_pl_placeholder);

    let sidebar_pl_scroll = ScrolledWindow::builder()
        .vexpand(true)
        .hscrollbar_policy(PolicyType::Never)
        .child(&sidebar_pl_box)
        .build();
    sidebar.append(&sidebar_pl_scroll);

    // Bottom-left Live Daemon Status Pill
    let status_pill = GtkBox::new(Orientation::Horizontal, 7);
    status_pill.add_css_class("amfl-status-pill");
    status_pill.set_valign(Align::End);
    let status_dot = Label::new(Some("●"));
    status_dot.add_css_class("amfl-status-dot-warn");
    let status_lbl = Label::new(Some("Checking daemon…"));
    status_lbl.set_halign(Align::Start);
    status_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    status_lbl.add_css_class("amfl-dim");
    status_pill.append(&status_dot);
    status_pill.append(&status_lbl);
    sidebar.append(&status_pill);

    // --- Page 1: Search & Discover (compact 40x40 song rows) ---
    let discover_box = GtkBox::new(Orientation::Vertical, 12);
    discover_box.add_css_class("amfl-page");

    let disc_hdr = Label::new(Some("Search & Discover"));
    disc_hdr.set_halign(Align::Start);
    disc_hdr.add_css_class("amfl-section-title");
    discover_box.append(&disc_hdr);

    let search_entry = SearchEntry::new();
    search_entry.set_placeholder_text(Some("Search songs, albums, or artists…"));
    let search_list = ListBox::new();
    search_list.set_selection_mode(SelectionMode::None);
    let search_scroll = ScrolledWindow::builder()
        .vexpand(true)
        .hscrollbar_policy(PolicyType::Never)
        .child(&search_list)
        .build();

    let (search_tx, search_rx) = mpsc::channel::<Vec<MediaItem>>();
    {
        let stx = search_tx.clone();
        search_entry.connect_activate(move |entry| {
            let q = entry.text().to_string();
            if q.trim().is_empty() {
                return;
            }
            let tx = stx.clone();
            std::thread::spawn(move || {
                if let Ok(val) = rpc_call(
                    "api.search",
                    json!({ "query": q, "types": ["songs"], "limit": 25 }),
                ) {
                    if let Some(arr) = val.pointer("/results/songs/data").and_then(|v| v.as_array())
                    {
                        let items = parse_media_items(arr, "song", false, 80);
                        let _ = tx.send(items);
                    }
                }
            });
        });
    }
    discover_box.append(&search_entry);
    discover_box.append(&search_scroll);
    stack.add_named(&discover_box, Some("discover"));

    // --- Page 2: Library (160x160 Artwork Card Grids for Playlists/Albums/Recent, 40x40 Table for Songs) ---
    let lib_box = GtkBox::new(Orientation::Vertical, 14);
    lib_box.add_css_class("amfl-page");

    let lib_title = Label::new(Some("Library"));
    lib_title.set_halign(Align::Start);
    lib_title.add_css_class("amfl-section-title");
    lib_box.append(&lib_title);

    let lib_hdr = GtkBox::new(Orientation::Horizontal, 8);
    let lib_content_stack = Stack::new();
    lib_content_stack.set_vexpand(true);

    let lib_grid = FlowBox::new();
    lib_grid.set_selection_mode(SelectionMode::None);
    lib_grid.set_homogeneous(true);
    lib_grid.set_min_children_per_line(4);
    lib_grid.set_max_children_per_line(6);
    lib_grid.set_row_spacing(16);
    lib_grid.set_column_spacing(16);
    lib_grid.set_valign(Align::Start);

    let lib_grid_scroll = ScrolledWindow::builder()
        .vexpand(true)
        .hscrollbar_policy(PolicyType::Never)
        .child(&lib_grid)
        .build();

    let lib_songs_list = ListBox::new();
    lib_songs_list.set_selection_mode(SelectionMode::None);
    let lib_songs_scroll = ScrolledWindow::builder()
        .vexpand(true)
        .hscrollbar_policy(PolicyType::Never)
        .child(&lib_songs_list)
        .build();

    lib_content_stack.add_named(&lib_grid_scroll, Some("grid"));
    lib_content_stack.add_named(&lib_songs_scroll, Some("songs"));

    let (lib_tx, lib_rx) = mpsc::channel::<(String, Vec<MediaItem>)>();
    let seg_buttons: Rc<RefCell<Vec<(String, Button)>>> = Rc::new(RefCell::new(Vec::new()));

    for (idx, (kind, label)) in [
        ("playlists", "Playlists"),
        ("albums", "Albums"),
        ("recently_added", "Recently Added"),
        ("songs", "Songs"),
    ]
    .iter()
    .enumerate()
    {
        let b = Button::with_label(label);
        b.add_css_class("amfl-seg-btn");
        if idx == 0 {
            b.add_css_class("amfl-seg-active");
        }
        let tx = lib_tx.clone();
        let k = (*kind).to_string();
        let segs = seg_buttons.clone();
        b.connect_clicked(move |_| {
            for (name, sb) in segs.borrow().iter() {
                if name == &k {
                    sb.add_css_class("amfl-seg-active");
                } else {
                    sb.remove_css_class("amfl-seg-active");
                }
            }
            let tx2 = tx.clone();
            let k2 = k.clone();
            std::thread::spawn(move || {
                if let Ok(val) = rpc_call("api.library", json!({ "kind": k2, "limit": 50 })) {
                    if let Some(arr) = val.get("data").and_then(|v| v.as_array()) {
                        let play_kind = match k2.as_str() {
                            "playlists" => "playlist",
                            "albums" | "recently_added" => "album",
                            _ => "song",
                        };
                        let px = if k2 == "songs" { 80 } else { 320 };
                        let items = parse_media_items(arr, play_kind, true, px);
                        let _ = tx2.send((k2, items));
                    }
                }
            });
        });
        lib_hdr.append(&b);
        seg_buttons.borrow_mut().push(((*kind).to_string(), b));
    }

    lib_box.append(&lib_hdr);
    lib_box.append(&lib_content_stack);
    stack.add_named(&lib_box, Some("library"));

    // --- Page 3: Synced Lyrics ---
    let lyrics_box = GtkBox::new(Orientation::Vertical, 12);
    lyrics_box.add_css_class("amfl-page");
    let lyr_hdr = Label::new(Some("Synced Lyrics"));
    lyr_hdr.set_halign(Align::Start);
    lyr_hdr.add_css_class("amfl-section-title");
    lyrics_box.append(&lyr_hdr);

    let lyrics_container = GtkBox::new(Orientation::Vertical, 6);
    lyrics_container.set_halign(Align::Center);
    lyrics_container.append(&Label::new(Some(
        "Play a track to display word-by-word Apple TTML / LRCLIB synced lyrics.",
    )));
    lyrics_box.append(
        &ScrolledWindow::builder()
            .vexpand(true)
            .hscrollbar_policy(PolicyType::Never)
            .child(&lyrics_container)
            .build(),
    );
    stack.add_named(&lyrics_box, Some("lyrics"));

    // --- Page 4: Studio DSP & EQ ---
    let dsp_box = GtkBox::new(Orientation::Vertical, 14);
    dsp_box.add_css_class("amfl-page");

    let dsp_title = Label::new(Some("Studio EQ & Audio DSP"));
    dsp_title.set_halign(Align::Start);
    dsp_title.add_css_class("amfl-section-title");
    dsp_box.append(&dsp_title);

    let preset_flow = FlowBox::new();
    preset_flow.set_selection_mode(SelectionMode::None);
    preset_flow.set_max_children_per_line(5);
    preset_flow.set_row_spacing(8);
    preset_flow.set_column_spacing(8);
    for preset in builtin_dsp_presets() {
        let short = preset.name.replace("AutoEQ: ", "");
        let b = Button::with_label(&short);
        b.add_css_class("amfl-seg-btn");
        let full_name = preset.name.clone();
        b.connect_clicked(move |_| {
            let n = full_name.clone();
            std::thread::spawn(move || {
                let _ = rpc_call("dsp.set_preset", json!({ "name": n }));
            });
        });
        preset_flow.insert(&b, -1);
    }
    dsp_box.append(&preset_flow);

    let eq_grid = GtkBox::new(Orientation::Horizontal, 14);
    eq_grid.set_halign(Align::Center);
    eq_grid.set_margin_top(12);
    for (idx, freq) in EQ_FREQUENCIES.iter().enumerate() {
        let col = GtkBox::new(Orientation::Vertical, 4);
        let scale = Scale::with_range(Orientation::Vertical, -12.0, 12.0, 0.5);
        scale.set_inverted(true);
        scale.set_value(app_cfg.dsp.bands_db[idx] as f64);
        scale.set_height_request(160);
        scale.connect_value_changed(move |s| {
            let v = s.value();
            std::thread::spawn(move || {
                let _ = rpc_call("dsp.set_eq", json!({ "band": idx, "gain_db": v }));
            });
        });
        let lbl = if *freq >= 1000 {
            format!("{}k", freq / 1000)
        } else {
            format!("{freq}")
        };
        col.append(&scale);
        col.append(&Label::new(Some(&lbl)));
        eq_grid.append(&col);
    }
    dsp_box.append(&eq_grid);

    let toggles_row = GtkBox::new(Orientation::Horizontal, 18);
    toggles_row.set_halign(Align::Center);
    toggles_row.set_margin_top(10);

    let sc_sw = Switch::new();
    sc_sw.set_active(app_cfg.dsp.soundcheck);
    sc_sw.connect_state_set(|_, active| {
        std::thread::spawn(move || {
            let _ = rpc_call("dsp.set_config", json!({ "soundcheck": active }));
        });
        glib::Propagation::Proceed
    });
    toggles_row.append(&Label::new(Some("Sound Check")));
    toggles_row.append(&sc_sw);

    let sp_sw = Switch::new();
    sp_sw.set_active(app_cfg.dsp.spatializer);
    sp_sw.connect_state_set(|_, active| {
        std::thread::spawn(move || {
            let _ = rpc_call("dsp.set_config", json!({ "spatializer": active }));
        });
        glib::Propagation::Proceed
    });
    toggles_row.append(&Label::new(Some("HRTF Spatializer")));
    toggles_row.append(&sp_sw);

    let cf_scale = Scale::with_range(Orientation::Horizontal, 0.0, 12.0, 1.0);
    cf_scale.set_value(app_cfg.dsp.crossfade_secs as f64);
    cf_scale.set_width_request(130);
    cf_scale.connect_value_changed(|s| {
        let secs = s.value();
        std::thread::spawn(move || {
            let _ = rpc_call("dsp.set_config", json!({ "crossfade_secs": secs }));
        });
    });
    toggles_row.append(&Label::new(Some("Crossfade (s)")));
    toggles_row.append(&cf_scale);
    dsp_box.append(&toggles_row);

    stack.add_named(
        &ScrolledWindow::builder()
            .vexpand(true)
            .hscrollbar_policy(PolicyType::Never)
            .child(&dsp_box)
            .build(),
        Some("dsp"),
    );

    // --- Page 5: Appearance & Layouts ---
    let app_box = GtkBox::new(Orientation::Vertical, 14);
    app_box.add_css_class("amfl-page");

    let app_title = Label::new(Some("Themes & Layouts"));
    app_title.set_halign(Align::Start);
    app_title.add_css_class("amfl-section-title");
    app_box.append(&app_title);

    let theme_flow = FlowBox::new();
    theme_flow.set_selection_mode(SelectionMode::None);
    theme_flow.set_max_children_per_line(4);
    theme_flow.set_row_spacing(8);
    theme_flow.set_column_spacing(8);
    let theme_names: Vec<String> = tm_rc.borrow().themes.iter().map(|t| t.name.clone()).collect();
    for name in theme_names {
        let b = Button::with_label(&name);
        b.add_css_class("amfl-seg-btn");
        let tm_c = tm_rc.clone();
        let prov_c = provider.clone();
        let lay_c = layout_rc.clone();
        let cham_c = chameleon_hex.clone();
        let n = name.clone();
        b.connect_clicked(move |_| {
            let mut tm = tm_c.borrow_mut();
            tm.select_by_name(&n);
            let op = lay_c.borrow().window_opacity;
            let cham = if lay_c.borrow().chameleon_mode {
                cham_c.borrow().clone()
            } else {
                None
            };
            load_css_into_provider(&prov_c, &tm, cham.as_deref(), op);
            let n2 = n.clone();
            std::thread::spawn(move || {
                let _ = rpc_call("theme.select", json!({ "name": n2 }));
            });
        });
        theme_flow.insert(&b, -1);
    }
    app_box.append(&theme_flow);

    let layout_lbl = Label::new(Some("Modular Layouts (layout.toml)"));
    layout_lbl.set_halign(Align::Start);
    layout_lbl.add_css_class("amfl-subtitle");
    app_box.append(&layout_lbl);

    let layout_flow = FlowBox::new();
    layout_flow.set_selection_mode(SelectionMode::None);
    layout_flow.set_max_children_per_line(4);
    layout_flow.set_row_spacing(8);
    layout_flow.set_column_spacing(8);

    let apply_layout_fn: Rc<dyn Fn(LayoutPreset)> = {
        let lay_c = layout_rc.clone();
        let sb = sidebar.clone();
        let hdr = header.clone();
        let set_nav = set_active_nav.clone();
        let sl = search_list.clone();
        Rc::new(move |preset: LayoutPreset| {
            {
                let mut l = lay_c.borrow_mut();
                l.active = preset;
                let _ = l.save();
            }
            sl.remove_css_class("amfl-dense");
            match preset {
                LayoutPreset::AppleClean => {
                    sb.set_visible(true);
                    hdr.set_visible(true);
                }
                LayoutPreset::SpotifyDense => {
                    sb.set_visible(true);
                    hdr.set_visible(true);
                    sl.add_css_class("amfl-dense");
                }
                LayoutPreset::FocusLyrics => {
                    sb.set_visible(false);
                    hdr.set_visible(true);
                    set_nav("lyrics");
                }
                LayoutPreset::MinimalTiling => {
                    sb.set_visible(false);
                    hdr.set_visible(false);
                }
            }
        })
    };

    for preset in LayoutPreset::all() {
        let b = Button::with_label(preset.as_str());
        b.add_css_class("amfl-seg-btn");
        let f = apply_layout_fn.clone();
        let p = *preset;
        b.connect_clicked(move |_| f(p));
        layout_flow.insert(&b, -1);
    }
    app_box.append(&layout_flow);

    let opt_row = GtkBox::new(Orientation::Horizontal, 16);
    let cham_sw = Switch::new();
    cham_sw.set_active(layout_rc.borrow().chameleon_mode);
    {
        let lay_c = layout_rc.clone();
        let tm_c = tm_rc.clone();
        let prov_c = provider.clone();
        let cham_c = chameleon_hex.clone();
        cham_sw.connect_state_set(move |_, active| {
            lay_c.borrow_mut().chameleon_mode = active;
            let _ = lay_c.borrow().save();
            let cham = if active { cham_c.borrow().clone() } else { None };
            load_css_into_provider(
                &prov_c,
                &tm_c.borrow(),
                cham.as_deref(),
                lay_c.borrow().window_opacity,
            );
            glib::Propagation::Proceed
        });
    }
    opt_row.append(&Label::new(Some("Chameleon Album-Art Mode")));
    opt_row.append(&cham_sw);

    let op_scale = Scale::with_range(Orientation::Horizontal, 0.35, 1.0, 0.05);
    op_scale.set_value(layout_rc.borrow().window_opacity);
    op_scale.set_width_request(140);
    {
        let lay_c = layout_rc.clone();
        let tm_c = tm_rc.clone();
        let prov_c = provider.clone();
        let cham_c = chameleon_hex.clone();
        op_scale.connect_value_changed(move |s| {
            let v = s.value();
            lay_c.borrow_mut().window_opacity = v;
            let _ = lay_c.borrow().save();
            let cham = if lay_c.borrow().chameleon_mode {
                cham_c.borrow().clone()
            } else {
                None
            };
            load_css_into_provider(&prov_c, &tm_c.borrow(), cham.as_deref(), v);
        });
    }
    opt_row.append(&Label::new(Some("Compositor Opacity")));
    opt_row.append(&op_scale);
    app_box.append(&opt_row);

    stack.add_named(
        &ScrolledWindow::builder()
            .vexpand(true)
            .hscrollbar_policy(PolicyType::Never)
            .child(&app_box)
            .build(),
        Some("appearance"),
    );

    body.append(&sidebar);
    body.append(&stack);
    outer.append(&body);

    // =========================================================================
    // Bottom Player Bar: STRICT 84px height, 3-Column gtk4::CenterBox
    // =========================================================================
    let player_bar = CenterBox::new();
    player_bar.set_vexpand(false);
    player_bar.set_hexpand(true);
    player_bar.set_height_request(84);
    player_bar.set_valign(Align::End);
    player_bar.add_css_class("amfl-player-bar");

    // --- LEFT COLUMN: 56x56 rounded album art + stacked bold title & muted artist/album ---
    let left_col = GtkBox::new(Orientation::Horizontal, 12);
    left_col.set_valign(Align::Center);
    left_col.set_width_request(250);

    let bar_art_frame = GtkBox::new(Orientation::Vertical, 0);
    bar_art_frame.set_size_request(56, 56);
    bar_art_frame.set_overflow(Overflow::Hidden);
    bar_art_frame.add_css_class("amfl-bar-art-frame");
    let art_pic = Picture::new();
    art_pic.set_size_request(56, 56);
    art_pic.set_content_fit(ContentFit::Cover);
    bar_art_frame.append(&art_pic);

    let track_meta = GtkBox::new(Orientation::Vertical, 2);
    track_meta.set_valign(Align::Center);
    let np_title = Label::new(Some("Apple Music"));
    np_title.set_halign(Align::Start);
    np_title.set_max_width_chars(24);
    np_title.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    np_title.add_css_class("amfl-bar-title");

    let np_artist = Label::new(Some("Press Ctrl+K to search"));
    np_artist.set_halign(Align::Start);
    np_artist.set_max_width_chars(26);
    np_artist.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    np_artist.add_css_class("amfl-bar-sub");

    track_meta.append(&np_title);
    track_meta.append(&np_artist);
    left_col.append(&bar_art_frame);
    left_col.append(&track_meta);

    // --- CENTER COLUMN: Prev (28) + Play/Pause (36) + Next (28) above horizontal scrub bar ---
    let center_col = GtkBox::new(Orientation::Vertical, 4);
    center_col.set_valign(Align::Center);
    center_col.set_halign(Align::Center);

    let ctrl_row = GtkBox::new(Orientation::Horizontal, 12);
    ctrl_row.set_halign(Align::Center);
    let prev_btn = Button::from_icon_name("media-skip-backward-symbolic");
    prev_btn.add_css_class("amfl-skip-btn");
    let play_btn = Button::from_icon_name("media-playback-start-symbolic");
    play_btn.add_css_class("amfl-play-btn");
    let next_btn = Button::from_icon_name("media-skip-forward-symbolic");
    next_btn.add_css_class("amfl-skip-btn");

    let shuffle_btn = Button::from_icon_name("media-playlist-shuffle-symbolic");
    let repeat_btn = Button::from_icon_name("media-playlist-repeat-symbolic");
    for button in [&shuffle_btn, &repeat_btn] {
        button.add_css_class("amfl-skip-btn");
    }
    let update_modes = {
        let shuffle = shuffle_btn.clone();
        let repeat = repeat_btn.clone();
        move |track: &LiveTrackState| {
            for (button, active) in [(&shuffle, track.shuffle), (&repeat, matches!(track.repeat.as_str(), "one" | "all"))] {
                if active {
                    button.add_css_class("amfl-mode-active");
                } else {
                    button.remove_css_class("amfl-mode-active");
                }
            }
            shuffle.set_tooltip_text(Some(if track.shuffle { "Shuffle on" } else { "Shuffle off" }));
            repeat.set_icon_name(if track.repeat == "one" {
                "media-playlist-repeat-song-symbolic"
            } else {
                "media-playlist-repeat-symbolic"
            });
            repeat.set_tooltip_text(Some(match track.repeat.as_str() {
                "one" => "Repeat one",
                "all" => "Repeat all",
                _ => "Repeat off",
            }));
        }
    };
    update_modes(&LiveTrackState::default());
    bind_action(&shuffle_btn, "playback.toggle_shuffle");
    bind_action(&repeat_btn, "playback.cycle_repeat");
    bind_action(&prev_btn, "playback.previous");
    bind_action(&play_btn, "playback.toggle");
    bind_action(&next_btn, "playback.next");

    ctrl_row.append(&shuffle_btn);
    ctrl_row.append(&prev_btn);
    ctrl_row.append(&play_btn);
    ctrl_row.append(&next_btn);
    ctrl_row.append(&repeat_btn);

    let scrub_row = GtkBox::new(Orientation::Horizontal, 8);
    scrub_row.set_valign(Align::Center);
    let cur_time_lbl = Label::new(Some("0:00"));
    cur_time_lbl.add_css_class("amfl-scrub-time");
    cur_time_lbl.set_width_chars(4);

    let scrub_scale = Scale::with_range(Orientation::Horizontal, 0.0, 100.0, 1.0);
    scrub_scale.set_draw_value(false);
    scrub_scale.set_width_request(300);
    scrub_scale.add_css_class("amfl-scrub");
    {
        let track_c = current_track.clone();
        let scrub_flag = is_scrubbing.clone();
        scrub_scale.connect_change_value(move |_, _, val| {
            scrub_flag.set(true);
            let dur = track_c.borrow().duration_secs;
            if dur > 0.0 {
                let target = (val.clamp(0.0, 100.0) / 100.0) * dur;
                std::thread::spawn(move || {
                    let _ = rpc_call("playback.seek", json!({ "position_secs": target }));
                });
            }
            scrub_flag.set(false);
            glib::Propagation::Proceed
        });
    }

    let tot_time_lbl = Label::new(Some("0:00"));
    tot_time_lbl.add_css_class("amfl-scrub-time");
    tot_time_lbl.set_width_chars(4);

    scrub_row.append(&cur_time_lbl);
    scrub_row.append(&scrub_scale);
    scrub_row.append(&tot_time_lbl);

    center_col.append(&ctrl_row);
    center_col.append(&scrub_row);

    // --- RIGHT COLUMN: Compact 120x32 FFT visualizer + Volume slider + Queue/Lyrics toggles ---
    let right_col = GtkBox::new(Orientation::Horizontal, 10);
    right_col.set_valign(Align::Center);
    right_col.set_halign(Align::End);

    let bar_viz = Rc::new(FftVisualizer::new(120, 32));
    bar_viz.set_accent_hex(&tm_rc.borrow().active().accent);

    let vol_icon = gtk4::Image::from_icon_name("audio-volume-high-symbolic");
    let vol_scale = Scale::with_range(Orientation::Horizontal, 0.0, 1.0, 0.02);
    vol_scale.set_draw_value(false);
    vol_scale.set_value(1.0);
    vol_scale.set_width_request(86);
    vol_scale.add_css_class("amfl-vol");
    // Keep commands ordered and collapse slider motion while the worker is busy.
    let (volume_tx, volume_rx) = mpsc::channel::<f64>();
    let volume_errors = error_tx.clone();
    std::thread::spawn(move || {
        while let Ok(first) = volume_rx.recv() {
            let volume = volume_rx.try_iter().last().unwrap_or(first);
            if let Err(err) = rpc_call("playback.set_volume", json!({ "volume": volume })) {
                let _ = volume_errors.send(err.to_string());
            }
        }
    });
    let volume_handler = vol_scale.connect_value_changed(move |s| {
        let _ = volume_tx.send(s.value());
    });
    let sync_volume = {
        let slider = vol_scale.clone();
        let icon = vol_icon.clone();
        move |volume: f64| {
            slider.block_signal(&volume_handler);
            slider.set_value(volume);
            slider.unblock_signal(&volume_handler);
            icon.set_icon_name(Some(if volume <= 0.0 {
                "audio-volume-muted-symbolic"
            } else if volume < 0.33 {
                "audio-volume-low-symbolic"
            } else if volume < 0.67 {
                "audio-volume-medium-symbolic"
            } else {
                "audio-volume-high-symbolic"
            }));
        }
    };

    let lyrics_quick_btn = Button::from_icon_name("format-justify-center-symbolic");
    lyrics_quick_btn.add_css_class("amfl-skip-btn");
    lyrics_quick_btn.set_tooltip_text(Some("Synced Lyrics (Ctrl+L)"));
    {
        let sn = set_active_nav.clone();
        lyrics_quick_btn.connect_clicked(move |_| sn("lyrics"));
    }

    let eq_quick_btn = Button::from_icon_name("multimedia-equalizer-symbolic");
    eq_quick_btn.add_css_class("amfl-skip-btn");
    eq_quick_btn.set_tooltip_text(Some("Studio EQ & DSP"));
    {
        let sn = set_active_nav.clone();
        eq_quick_btn.connect_clicked(move |_| sn("dsp"));
    }

    right_col.append(&bar_viz.area);
    right_col.append(&vol_icon);
    right_col.append(&vol_scale);
    right_col.append(&lyrics_quick_btn);
    right_col.append(&eq_quick_btn);

    player_bar.set_start_widget(Some(&left_col));
    player_bar.set_center_widget(Some(&center_col));
    player_bar.set_end_widget(Some(&right_col));
    outer.append(&player_bar);

    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&outer));
    win.set_content(Some(&toasts));

    let initial_layout = layout_rc.borrow().active;
    apply_layout_fn(initial_layout);

    {
        let sb = sidebar.clone();
        sidebar_toggle_btn.connect_clicked(move |_| sb.set_visible(!sb.is_visible()));
    }

    // --- Ctrl+K Command Palette ---
    let open_palette: Rc<dyn Fn()> = {
        let parent_win = win.clone();
        let sn = set_active_nav.clone();
        let apply_l = apply_layout_fn.clone();
        let tm_c = tm_rc.clone();
        let prov_c = provider.clone();
        let lay_c = layout_rc.clone();
        let cham_c = chameleon_hex.clone();
        let se_c = search_entry.clone();
        Rc::new(move || {
            let dlg = gtk4::Window::builder()
                .transient_for(&parent_win)
                .modal(true)
                .title("Command Palette (Ctrl+K)")
                .default_width(500)
                .default_height(220)
                .build();
            let box_p = GtkBox::new(Orientation::Vertical, 10);
            box_p.add_css_class("amfl-palette");

            let entry = Entry::new();
            entry.set_placeholder_text(Some(
                "Type song to search, or: eq <preset>, theme <name>, layout <name>, login",
            ));
            let hint = Label::new(Some(
                "Commands: 'eq Bass Boost' • 'theme True OLED' • 'layout focus-lyrics' • 'login' • or any song name",
            ));
            hint.add_css_class("amfl-dim");
            hint.set_wrap(true);

            let d_close = dlg.clone();
            let sn2 = sn.clone();
            let al2 = apply_l.clone();
            let tm2 = tm_c.clone();
            let p2 = prov_c.clone();
            let l2 = lay_c.clone();
            let c2 = cham_c.clone();
            let se2 = se_c.clone();
            entry.connect_activate(move |e| {
                let raw = e.text().to_string();
                let t = raw.trim();
                if let Some(eq_name) = t.strip_prefix("eq ") {
                    let n = eq_name.trim().to_string();
                    std::thread::spawn(move || {
                        let _ = rpc_call("dsp.set_preset", json!({ "name": n }));
                    });
                } else if let Some(th_name) = t.strip_prefix("theme ") {
                    let n = th_name.trim().to_string();
                    if tm2.borrow_mut().select_by_name(&n) {
                        let cham = if l2.borrow().chameleon_mode {
                            c2.borrow().clone()
                        } else {
                            None
                        };
                        load_css_into_provider(
                            &p2,
                            &tm2.borrow(),
                            cham.as_deref(),
                            l2.borrow().window_opacity,
                        );
                    }
                } else if let Some(lay_name) = t.strip_prefix("layout ") {
                    if let Some(lp) = LayoutPreset::from_name(lay_name) {
                        al2(lp);
                    }
                } else if t.eq_ignore_ascii_case("login") {
                    std::thread::spawn(|| {
                        let _ = rpc_call("auth.login", json!({}));
                    });
                } else if !t.is_empty() {
                    sn2("discover");
                    se2.set_text(t);
                    se2.emit_activate();
                }
                d_close.close();
            });

            box_p.append(&entry);
            box_p.append(&hint);
            dlg.set_child(Some(&box_p));
            dlg.present();
            entry.grab_focus();
        })
    };

    {
        let op = open_palette.clone();
        cmd_btn.connect_clicked(move |_| op());
    }

    let key_ctrl = EventControllerKey::new();
    {
        let op = open_palette.clone();
        let sb = sidebar.clone();
        let sn = set_active_nav.clone();
        key_ctrl.connect_key_pressed(move |_, key, _, mods| {
            if mods.contains(gdk::ModifierType::CONTROL_MASK) {
                match key {
                    gdk::Key::k | gdk::Key::K => {
                        op();
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::b | gdk::Key::B => {
                        sb.set_visible(!sb.is_visible());
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::l | gdk::Key::L => {
                        sn("lyrics");
                        return glib::Propagation::Stop;
                    }
                    _ => {}
                }
            }
            glib::Propagation::Proceed
        });
    }
    win.add_controller(key_ctrl);

    // Async channels for album art + Chameleon, lyrics, sidebar playlists, and live daemon health
    let (art_tx, art_rx) = mpsc::channel::<(Vec<u8>, Option<String>)>();
    let (lyr_tx, lyr_rx) = mpsc::channel::<Vec<LyricLine>>();
    let (snap_tx, snap_rx) = mpsc::channel::<DaemonSnapshot>();
    let (sb_pl_tx, sb_pl_rx) = mpsc::channel::<Vec<MediaItem>>();

    // Background daemon health poller (updates bottom-left green dot & RAM immediately + every 4s)
    {
        let tx = snap_tx.clone();
        std::thread::spawn(move || loop {
            let snap = match rpc_call("daemon.status", json!({})) {
                Ok(v) => DaemonSnapshot {
                    connected: true,
                    worker_connected: v
                        .get("worker_connected")
                        .and_then(|x| x.as_bool())
                        .unwrap_or(false),
                    authorized: v
                        .get("authorized")
                        .and_then(|x| x.as_bool())
                        .unwrap_or(false),
                    daemon_rss_mb: v
                        .get("daemon_rss_mb")
                        .and_then(|x| x.as_f64())
                        .unwrap_or(0.0),
                    track: v
                        .get("track")
                        .and_then(|t| serde_json::from_value::<LiveTrackState>(t.clone()).ok())
                        .unwrap_or_default(),
                },
                Err(_) => DaemonSnapshot {
                    connected: false,
                    worker_connected: false,
                    authorized: false,
                    daemon_rss_mb: 0.0,
                    track: LiveTrackState::default(),
                },
            };
            if tx.send(snap).is_err() {
                break;
            }
            std::thread::sleep(Duration::from_secs(4));
        });
    }

    let custom_css_path = AppConfig::config_dir().join("custom.css");
    let last_css_mtime = Rc::new(Cell::new(
        std::fs::metadata(&custom_css_path)
            .and_then(|m| m.modified())
            .ok(),
    ));

    win.present();

    let rx = Rc::new(ev_rx);
    let srx = Rc::new(search_rx);
    let lrx = Rc::new(lib_rx);
    let arx = Rc::new(art_rx);
    let lyr_rx_rc = Rc::new(lyr_rx);
    let snap_rx_rc = Rc::new(snap_rx);
    let sb_pl_rx_rc = Rc::new(sb_pl_rx);

    glib::timeout_add_local(Duration::from_millis(45), move || {
        while let Ok(message) = error_rx.try_recv() {
            toasts.add_toast(adw::Toast::new(&glib::markup_escape_text(&message)));
        }
        // 0. Live Daemon Status & RAM indicator
        while let Ok(snap) = snap_rx_rc.try_recv() {
            if snap.connected {
                let total_mb = (snap.daemon_rss_mb + self_rss_mb()).round() as u32;
                update_modes(&snap.track);
                sync_volume(snap.track.volume);
                auth_btn.set_sensitive(snap.worker_connected && !snap.authorized);
                if snap.worker_connected {
                    status_dot.remove_css_class("amfl-status-dot-warn");
                    status_dot.add_css_class("amfl-status-dot-ok");
                    status_lbl.set_text(&format!("Connected • {total_mb} MB"));
                } else {
                    status_dot.remove_css_class("amfl-status-dot-ok");
                    status_dot.add_css_class("amfl-status-dot-warn");
                    status_lbl.set_text("Audio worker offline");
                }
                auth_btn.set_label(if snap.authorized { "✓ Signed In" } else { "Sign in" });

                if snap.authorized && !sidebar_playlists_loaded.get() {
                    sidebar_playlists_loaded.set(true);
                    let tx_sb = sb_pl_tx.clone();
                    let tx_lib = lib_tx.clone();
                    std::thread::spawn(move || {
                        if let Ok(val) =
                            rpc_call("api.library", json!({ "kind": "playlists", "limit": 24 }))
                        {
                            if let Some(arr) = val.get("data").and_then(|v| v.as_array()) {
                                let sb_items = parse_media_items(arr, "playlist", true, 48);
                                let grid_items = parse_media_items(arr, "playlist", true, 320);
                                let _ = tx_sb.send(sb_items);
                                let _ = tx_lib.send(("playlists".into(), grid_items));
                            }
                        }
                    });
                }

                if !snap.track.title.is_empty() && current_track.borrow().title.is_empty() {
                    np_title.set_text(&snap.track.title);
                    np_artist.set_text(&snap.track.artist);
                    *current_track.borrow_mut() = snap.track;
                }
            } else {
                status_dot.remove_css_class("amfl-status-dot-ok");
                status_dot.add_css_class("amfl-status-dot-warn");
                auth_btn.set_sensitive(false);
                status_lbl.set_text("Daemon Offline");
            }
        }

        // 1. Daemon real-time events
        while let Ok(ev) = rx.try_recv() {
            match ev {
                DaemonEvent::TrackState(t) => {
                    update_modes(&t);
                    sync_volume(t.volume);
                    let title = if t.title.is_empty() {
                        "Apple Music"
                    } else {
                        &t.title
                    };
                    let sub = if t.artist.is_empty() {
                        "Not Playing".to_string()
                    } else if t.album.is_empty() {
                        t.artist.clone()
                    } else {
                        format!("{} — {}", t.artist, t.album)
                    };
                    np_title.set_text(title);
                    np_artist.set_text(&sub);
                    cur_time_lbl.set_text(&fmt_time(t.position_secs));
                    tot_time_lbl.set_text(&fmt_time(t.duration_secs));
                    if !is_scrubbing.get() && t.duration_secs > 0.0 {
                        scrub_scale
                            .set_value((t.position_secs / t.duration_secs * 100.0).clamp(0.0, 100.0));
                    }
                    play_btn.set_icon_name(if t.status == "Playing" {
                        "media-playback-pause-symbolic"
                    } else {
                        "media-playback-start-symbolic"
                    });

                    if !t.artwork_url.is_empty() && *last_art_url.borrow() != t.artwork_url {
                        *last_art_url.borrow_mut() = t.artwork_url.clone();
                        let url = t.artwork_url.clone();
                        let tx = art_tx.clone();
                        std::thread::spawn(move || {
                            if let Ok(resp) = reqwest::blocking::get(&url) {
                                if let Ok(bytes) = resp.bytes() {
                                    let hex = image::load_from_memory(&bytes).ok().and_then(|img| {
                                        let small = img.thumbnail(48, 48).to_rgb8();
                                        extract_chameleon_hex(small.as_raw(), 3)
                                    });
                                    let _ = tx.send((bytes.to_vec(), hex));
                                }
                            }
                        });
                    }

                    let key = format!("{}::{}", t.id, t.title);
                    if !t.title.is_empty() && *last_lyrics_id.borrow() != key {
                        *last_lyrics_id.borrow_mut() = key;
                        let (tid, tt, ta, talb) = (
                            t.id.clone(),
                            t.title.clone(),
                            t.artist.clone(),
                            t.album.clone(),
                        );
                        let tx = lyr_tx.clone();
                        std::thread::spawn(move || {
                            let lines = fetch_synced_lyrics(&tid, &tt, &ta, &talb);
                            let _ = tx.send(lines);
                        });
                    }

                    let lines = synced_lyrics.borrow();
                    if !lines.is_empty() {
                        let mut active_idx = 0;
                        for (i, l) in lines.iter().enumerate() {
                            if l.start_secs <= t.position_secs + 0.25 {
                                active_idx = i;
                            }
                        }
                        let mut child = lyrics_container.first_child();
                        let mut idx = 0;
                        while let Some(w) = child {
                            if idx == active_idx {
                                w.add_css_class("amfl-lyric-active");
                            } else {
                                w.remove_css_class("amfl-lyric-active");
                            }
                            child = w.next_sibling();
                            idx += 1;
                        }
                    }

                    *current_track.borrow_mut() = t;
                }
                DaemonEvent::Fft(bars) => bar_viz.update_bars(&bars),
                DaemonEvent::AuthChanged { authorized } => {
                    auth_btn.set_sensitive(!authorized);
                    auth_btn.set_label(if authorized { "✓ Signed In" } else { "Sign in" });
                    if authorized {
                        sidebar_playlists_loaded.set(false);
                    }
                }
                DaemonEvent::RaiseUi => win.present(),
                DaemonEvent::OpenEq => {
                    set_active_nav("dsp");
                    win.present();
                }
                DaemonEvent::ThemeChanged(name) => {
                    if tm_rc.borrow_mut().select_by_name(&name) {
                        let cham = if layout_rc.borrow().chameleon_mode {
                            chameleon_hex.borrow().clone()
                        } else {
                            None
                        };
                        load_css_into_provider(
                            &provider,
                            &tm_rc.borrow(),
                            cham.as_deref(),
                            layout_rc.borrow().window_opacity,
                        );
                    }
                }
                _ => {}
            }
        }

        // 2. Sidebar Playlists (20x20 thumbnails)
        while let Ok(items) = sb_pl_rx_rc.try_recv() {
            while let Some(c) = sidebar_pl_box.first_child() {
                sidebar_pl_box.remove(&c);
            }
            for item in items.into_iter().take(15) {
                let btn = Button::new();
                btn.add_css_class("amfl-sidebar-playlist-btn");
                let row = GtkBox::new(Orientation::Horizontal, 8);
                row.set_valign(Align::Center);

                let thumb_frame = GtkBox::new(Orientation::Vertical, 0);
                thumb_frame.set_size_request(20, 20);
                thumb_frame.set_overflow(Overflow::Hidden);
                thumb_frame.add_css_class("amfl-mini-thumb");
                let pic = Picture::new();
                pic.set_size_request(20, 20);
                pic.set_content_fit(ContentFit::Cover);
                load_picture_async(&pic, item.artwork_url.clone());
                thumb_frame.append(&pic);

                let lbl = Label::new(Some(&item.title));
                lbl.set_halign(Align::Start);
                lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                row.append(&thumb_frame);
                row.append(&lbl);
                btn.set_child(Some(&row));

                let id_c = item.id.clone();
                btn.connect_clicked(move |_| {
                    let i = id_c.clone();
                    std::thread::spawn(move || {
                        let _ = rpc_call("playback.play_id", json!({ "kind": "playlist", "id": i }));
                    });
                });
                sidebar_pl_box.append(&btn);
            }
        }

        // 3. Search results (compact 40x40 song rows)
        while let Ok(items) = srx.try_recv() {
            while let Some(c) = search_list.first_child() {
                search_list.remove(&c);
            }
            for item in &items {
                search_list.append(&build_song_row(item));
            }
        }

        // 4. Library view: 160x160 Artwork Card Grid for Playlists/Albums/Recent, 40x40 Table for Songs
        while let Ok((kind, items)) = lrx.try_recv() {
            if kind == "songs" {
                while let Some(c) = lib_songs_list.first_child() {
                    lib_songs_list.remove(&c);
                }
                for item in &items {
                    lib_songs_list.append(&build_song_row(item));
                }
                lib_content_stack.set_visible_child_name("songs");
            } else {
                while let Some(c) = lib_grid.first_child() {
                    lib_grid.remove(&c);
                }
                for item in &items {
                    lib_grid.insert(&build_artwork_card(item), -1);
                }
                lib_content_stack.set_visible_child_name("grid");
            }
        }

        // 5. Album art + Chameleon dynamic tint
        while let Ok((bytes, hex_opt)) = arx.try_recv() {
            if let Ok(tex) = gdk::Texture::from_bytes(&glib::Bytes::from(&bytes)) {
                art_pic.set_paintable(Some(&tex));
            }
            if let Some(hex) = hex_opt {
                *chameleon_hex.borrow_mut() = Some(hex.clone());
                if layout_rc.borrow().chameleon_mode {
                    bar_viz.set_accent_hex(&hex);
                    load_css_into_provider(
                        &provider,
                        &tm_rc.borrow(),
                        Some(&hex),
                        layout_rc.borrow().window_opacity,
                    );
                }
            }
        }

        // 6. Synced Lyrics
        while let Ok(lines) = lyr_rx_rc.try_recv() {
            while let Some(c) = lyrics_container.first_child() {
                lyrics_container.remove(&c);
            }
            if lines.is_empty() {
                lyrics_container.append(&Label::new(Some("No synced lyrics found for this track.")));
            } else {
                for line in &lines {
                    let lbl = Label::new(Some(&line.text));
                    lbl.add_css_class("amfl-lyric-line");
                    lbl.set_wrap(true);
                    lyrics_container.append(&lbl);
                }
            }
            *synced_lyrics.borrow_mut() = lines;
        }

        // 7. Hot-reload custom.css
        let cur_mtime: Option<SystemTime> = std::fs::metadata(&custom_css_path)
            .and_then(|m| m.modified())
            .ok();
        if cur_mtime != last_css_mtime.get() {
            last_css_mtime.set(cur_mtime);
            let cham = if layout_rc.borrow().chameleon_mode {
                chameleon_hex.borrow().clone()
            } else {
                None
            };
            load_css_into_provider(
                &provider,
                &tm_rc.borrow(),
                cham.as_deref(),
                layout_rc.borrow().window_opacity,
            );
        }

        // 8. 5s Idle Mode on player bar
        if layout_rc.borrow().idle_visualizer_mode {
            let idle = last_activity.get().elapsed()
                >= Duration::from_secs(layout_rc.borrow().idle_timeout_secs);
            shuffle_btn.set_visible(!idle);
            repeat_btn.set_visible(!idle);
            prev_btn.set_visible(!idle);
            next_btn.set_visible(!idle);
        }

        glib::ControlFlow::Continue
    });
}
