use crate::rpc_client::{rpc_call, DaemonEvent};
use crate::visualizer::FftVisualizer;
use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Button, Label, Orientation};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use libadwaita as adw;
use serde_json::json;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::mpsc;

/// Builds a Hyprland / Wayland Dynamic-Island-style floating pill anchored to any screen edge
/// using `gtk4-layer-shell`.
pub fn build_dynamic_island(
    app: &adw::Application,
    edge_name: &str,
    ev_rx: mpsc::Receiver<DaemonEvent>,
) {
    let win = gtk4::ApplicationWindow::builder()
        .application(app)
        .title("Apple Music Island")
        .decorated(false)
        .resizable(false)
        .build();
    win.add_css_class("amfl-transparent");

    if gtk4_layer_shell::is_supported() {
        win.init_layer_shell();
        win.set_layer(Layer::Top);
        win.set_namespace(Some("apple-music-island"));
        win.set_keyboard_mode(KeyboardMode::None);
        match edge_name.to_lowercase().as_str() {
            "bottom" => {
                win.set_anchor(Edge::Bottom, true);
                win.set_margin(Edge::Bottom, 12);
            }
            "left" => {
                win.set_anchor(Edge::Left, true);
                win.set_margin(Edge::Left, 12);
            }
            "right" => {
                win.set_anchor(Edge::Right, true);
                win.set_margin(Edge::Right, 12);
            }
            _ => {
                win.set_anchor(Edge::Top, true);
                win.set_margin(Edge::Top, 10);
            }
        }
    }

    let pill = GtkBox::new(Orientation::Horizontal, 10);
    pill.add_css_class("amfl-island");
    pill.set_halign(Align::Center);
    pill.set_valign(Align::Center);

    let title_lbl = Label::new(Some("Apple Music"));
    title_lbl.set_max_width_chars(28);
    title_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);

    let viz = Rc::new(FftVisualizer::new(72, 18));

    let controls = GtkBox::new(Orientation::Horizontal, 4);
    let prev_btn = Button::from_icon_name("media-skip-backward-symbolic");
    let play_btn = Button::from_icon_name("media-playback-start-symbolic");
    play_btn.add_css_class("amfl-accent-btn");
    let next_btn = Button::from_icon_name("media-skip-forward-symbolic");

    prev_btn.connect_clicked(|_| {
        std::thread::spawn(|| {
            let _ = rpc_call("playback.previous", json!({}));
        });
    });
    play_btn.connect_clicked(|_| {
        std::thread::spawn(|| {
            let _ = rpc_call("playback.toggle", json!({}));
        });
    });
    next_btn.connect_clicked(|_| {
        std::thread::spawn(|| {
            let _ = rpc_call("playback.next", json!({}));
        });
    });

    controls.append(&prev_btn);
    controls.append(&play_btn);
    controls.append(&next_btn);
    controls.set_visible(false);

    // Click to toggle expanded Dynamic Island controls
    let expanded = Rc::new(Cell::new(false));
    let expand_btn = Button::from_icon_name("audio-x-generic-symbolic");
    expand_btn.add_css_class("flat");
    {
        let exp = expanded.clone();
        let ctrls = controls.clone();
        expand_btn.connect_clicked(move |_| {
            let next = !exp.get();
            exp.set(next);
            ctrls.set_visible(next);
        });
    }

    pill.append(&expand_btn);
    pill.append(&title_lbl);
    pill.append(&viz.area);
    pill.append(&controls);

    win.set_child(Some(&pill));
    win.present();

    let rx = Rc::new(ev_rx);
    gtk4::glib::timeout_add_local(std::time::Duration::from_millis(45), move || {
        while let Ok(ev) = rx.try_recv() {
            match ev {
                DaemonEvent::TrackState(t) => {
                    let label = if t.title.is_empty() {
                        "Apple Music".into()
                    } else if t.artist.is_empty() {
                        t.title
                    } else {
                        format!("{} — {}", t.title, t.artist)
                    };
                    title_lbl.set_text(&label);
                    play_btn.set_icon_name(if t.status == "Playing" {
                        "media-playback-pause-symbolic"
                    } else {
                        "media-playback-start-symbolic"
                    });
                }
                DaemonEvent::Fft(bars) => {
                    viz.update_bars(&bars);
                }
                _ => {}
            }
        }
        gtk4::glib::ControlFlow::Continue
    });
}
