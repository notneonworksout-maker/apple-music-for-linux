use am_core::dsp::builtin_dsp_presets;
use am_core::ipc::{daemon_socket_path, LiveTrackState, RpcRequest, RpcResponse};
use anyhow::{anyhow, Result};
use crossterm::event::{self, Event, KeyCode};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Direction, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::widgets::{BarChart, Block, Borders, Gauge, List, ListItem, ListState, Paragraph, Wrap};
use ratatui::Terminal;
use serde_json::{json, Value};
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::sync::mpsc;
use std::time::Duration;

fn rpc(method: &str, params: Value) -> Result<Value> {
    let sock = daemon_socket_path();
    let mut stream = UnixStream::connect(&sock)
        .map_err(|e| anyhow!("Cannot reach apple-music-daemon: {e}"))?;
    stream.set_read_timeout(Some(Duration::from_secs(12)))?;
    let req = RpcRequest::request(1, method, params);
    let mut line = serde_json::to_string(&req)?;
    line.push('\n');
    stream.write_all(line.as_bytes())?;
    stream.flush()?;
    let mut reader = BufReader::new(stream);
    let mut resp_line = String::new();
    reader.read_line(&mut resp_line)?;
    let resp: RpcResponse = serde_json::from_str(resp_line.trim())?;
    if let Some(err) = resp.error {
        return Err(anyhow!("{}", err.message));
    }
    Ok(resp.result.unwrap_or(Value::Null))
}

enum TuiEvent {
    Track(LiveTrackState),
    Fft(Vec<u64>),
}

fn spawn_sub() -> mpsc::Receiver<TuiEvent> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || loop {
        if let Ok(mut stream) = UnixStream::connect(daemon_socket_path()) {
            let sub = RpcRequest::request(1, "events.subscribe", json!({}));
            if let Ok(mut line) = serde_json::to_string(&sub) {
                line.push('\n');
                let _ = stream.write_all(line.as_bytes());
                let _ = stream.flush();
            }
            let reader = BufReader::new(stream);
            for line in reader.lines().flatten() {
                if let Ok(val) = serde_json::from_str::<Value>(line.trim()) {
                    let method = val.get("method").and_then(|v| v.as_str()).unwrap_or("");
                    let params = val.get("params").cloned().unwrap_or(Value::Null);
                    if method == "event.track_state" {
                        if let Ok(t) = serde_json::from_value::<LiveTrackState>(params) {
                            let _ = tx.send(TuiEvent::Track(t));
                        }
                    } else if method == "event.fft" {
                        if let Some(arr) = params.get("bars").and_then(|v| v.as_array()) {
                            let bars = arr
                                .iter()
                                .filter_map(|v| v.as_f64().map(|f| (f.clamp(0.0, 1.0) * 100.0) as u64))
                                .collect();
                            let _ = tx.send(TuiEvent::Fft(bars));
                        }
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_secs(1));
    });
    rx
}

struct TuiState {
    track: LiveTrackState,
    fft_bars: Vec<u64>,
    results: Vec<(String, String, String)>, // (id, title, artist)
    list_state: ListState,
    search_mode: bool,
    search_buf: String,
    show_lyrics: bool,
    lyrics_text: String,
    eq_idx: usize,
    status_msg: String,
}

impl Default for TuiState {
    fn default() -> Self {
        let mut ls = ListState::default();
        ls.select(Some(0));
        Self {
            track: LiveTrackState::default(),
            fft_bars: vec![12; 16],
            results: vec![],
            list_state: ls,
            search_mode: false,
            search_buf: String::new(),
            show_lyrics: false,
            lyrics_text: "Press 'l' while playing to load synced lyrics.".into(),
            eq_idx: 0,
            status_msg: "Vim keys: j/k move | / search | Enter play | Space pause | n/p skip | e EQ | l lyrics | q quit".into(),
        }
    }
}

fn fmt_time(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

fn main() -> Result<()> {
    if std::env::args().any(|a| a == "--version" || a == "-V") {
        println!("am-tui 0.4.0");
        return Ok(());
    }

    let mut app = TuiState::default();
    if let Ok(st) = rpc("daemon.status", json!({})) {
        if let Some(tr) = st.get("track") {
            if let Ok(t) = serde_json::from_value::<LiveTrackState>(tr.clone()) {
                app.track = t;
            }
        }
    }
    let ev_rx = spawn_sub();

    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let presets = builtin_dsp_presets();

    let run_res: Result<()> = (|| -> Result<()> {
        loop {
        while let Ok(ev) = ev_rx.try_recv() {
            match ev {
                TuiEvent::Track(t) => app.track = t,
                TuiEvent::Fft(b) => {
                    if !b.is_empty() {
                        app.fft_bars = b;
                    }
                }
            }
        }

        terminal.draw(|f| {
            let chunks = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Length(3),
                    Constraint::Min(8),
                    Constraint::Length(5),
                    Constraint::Length(4),
                    Constraint::Length(2),
                ])
                .split(f.area());

            // Top Search / Header Bar
            let hdr_title = if app.search_mode {
                format!(" / Search: {}_ (Enter to run, Esc cancel) ", app.search_buf)
            } else {
                format!(
                    " Apple Music TUI (am-tui)  •  EQ: {}  •  Press '/' to search ",
                    presets[app.eq_idx % presets.len()].name
                )
            };
            let hdr = Paragraph::new(hdr_title).block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_style(Style::default().fg(Color::LightRed)),
            );
            f.render_widget(hdr, chunks[0]);

            // Middle: Search Results / Track List OR Synced Lyrics + Artwork Card
            let mid = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([Constraint::Percentage(65), Constraint::Percentage(35)])
                .split(chunks[1]);

            if app.show_lyrics {
                let lyr = Paragraph::new(app.lyrics_text.as_str())
                    .wrap(Wrap { trim: true })
                    .block(Block::default().title(" Synced Lyrics (l) ").borders(Borders::ALL));
                f.render_widget(lyr, mid[0]);
            } else {
                let items: Vec<ListItem> = if app.results.is_empty() {
                    vec![ListItem::new("Press '/' to search Apple Music catalog (e.g. /Daft Punk)")]
                } else {
                    app.results
                        .iter()
                        .map(|(_, t, a)| ListItem::new(format!("♫ {t} — {a}")))
                        .collect()
                };
                let list = List::new(items)
                    .block(Block::default().title(" Tracks (j/k, Enter) ").borders(Borders::ALL))
                    .highlight_style(
                        Style::default()
                            .fg(Color::Black)
                            .bg(Color::LightRed)
                            .add_modifier(Modifier::BOLD),
                    );
                f.render_stateful_widget(list, mid[0], &mut app.list_state);
            }

            // Right Pane: Now Playing + Album Art Summary
            let art_info = format!(
                "Title:  {}\nArtist: {}\nAlbum:  {}\nState:  {}\nVol:    {}%\nArt:    {}",
                if app.track.title.is_empty() { "Idle" } else { &app.track.title },
                app.track.artist,
                app.track.album,
                if app.track.status.is_empty() { "Stopped" } else { &app.track.status },
                (app.track.volume * 100.0).round() as u32,
                if app.track.artwork_url.is_empty() { "—" } else { "Loaded (Kitty/Sixel ready)" }
            );
            let card = Paragraph::new(art_info)
                .wrap(Wrap { trim: true })
                .block(Block::default().title(" Now Playing ").borders(Borders::ALL));
            f.render_widget(card, mid[1]);

            // FFT Audio Visualizer
            let bar_data: Vec<(&str, u64)> = app
                .fft_bars
                .iter()
                .take(16)
                .map(|&v| ("", v))
                .collect();
            let chart = BarChart::default()
                .block(Block::default().title(" Live FFT Visualizer ").borders(Borders::ALL))
                .data(&bar_data)
                .bar_width(3)
                .bar_gap(1)
                .max(100)
                .bar_style(Style::default().fg(Color::LightRed));
            f.render_widget(chart, chunks[2]);

            // Progress Gauge
            let ratio = if app.track.duration_secs > 0.0 {
                (app.track.position_secs / app.track.duration_secs).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let gauge = Gauge::default()
                .block(Block::default().title(" Progress ").borders(Borders::ALL))
                .gauge_style(Style::default().fg(Color::LightRed))
                .ratio(ratio)
                .label(format!(
                    "{} / {}",
                    fmt_time(app.track.position_secs),
                    fmt_time(app.track.duration_secs)
                ));
            f.render_widget(gauge, chunks[3]);

            // Status / Keybindings Bar
            let footer = Paragraph::new(app.status_msg.as_str())
                .style(Style::default().fg(Color::DarkGray));
            f.render_widget(footer, chunks[4]);
        })?;

        if event::poll(Duration::from_millis(60))? {
            if let Event::Key(k) = event::read()? {
                if app.search_mode {
                    match k.code {
                        KeyCode::Esc => app.search_mode = false,
                        KeyCode::Backspace => {
                            app.search_buf.pop();
                        }
                        KeyCode::Enter => {
                            app.search_mode = false;
                            let q = app.search_buf.trim().to_string();
                            if !q.is_empty() {
                                if let Ok(r) = rpc(
                                    "api.search",
                                    json!({ "query": q, "types": ["songs"], "limit": 20 }),
                                ) {
                                    app.results.clear();
                                    if let Some(arr) =
                                        r.pointer("/results/songs/data").and_then(|v| v.as_array())
                                    {
                                        for it in arr {
                                            let id = it.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                                            let t = it.pointer("/attributes/name").and_then(|v| v.as_str()).unwrap_or("").to_string();
                                            let a = it.pointer("/attributes/artistName").and_then(|v| v.as_str()).unwrap_or("").to_string();
                                            if !id.is_empty() {
                                                app.results.push((id, t, a));
                                            }
                                        }
                                    }
                                    app.list_state.select(Some(0));
                                    app.status_msg = format!("Found {} tracks for '{q}'", app.results.len());
                                }
                            }
                        }
                        KeyCode::Char(c) => app.search_buf.push(c),
                        _ => {}
                    }
                    continue;
                }

                match k.code {
                    KeyCode::Char('q') => break,
                    KeyCode::Char('/') => {
                        app.search_mode = true;
                        app.search_buf.clear();
                    }
                    KeyCode::Char('j') | KeyCode::Down => {
                        let len = app.results.len();
                        if len > 0 {
                            let i = app.list_state.selected().unwrap_or(0);
                            app.list_state.select(Some((i + 1) % len));
                        }
                    }
                    KeyCode::Char('k') | KeyCode::Up => {
                        let len = app.results.len();
                        if len > 0 {
                            let i = app.list_state.selected().unwrap_or(0);
                            app.list_state.select(Some(if i == 0 { len - 1 } else { i - 1 }));
                        }
                    }
                    KeyCode::Enter => {
                        if let Some(idx) = app.list_state.selected() {
                            if let Some((id, title, _)) = app.results.get(idx).cloned() {
                                let _ = rpc("playback.play_id", json!({ "kind": "song", "id": id }));
                                app.status_msg = format!("Playing: {title}");
                            }
                        }
                    }
                    KeyCode::Char(' ') => {
                        let _ = rpc("playback.toggle", json!({}));
                    }
                    KeyCode::Char('n') => {
                        let _ = rpc("playback.next", json!({}));
                    }
                    KeyCode::Char('p') => {
                        let _ = rpc("playback.previous", json!({}));
                    }
                    KeyCode::Char('+') | KeyCode::Char('=') => {
                        let v = (app.track.volume + 0.05).min(1.0);
                        let _ = rpc("playback.set_volume", json!({ "volume": v }));
                    }
                    KeyCode::Char('-') => {
                        let v = (app.track.volume - 0.05).max(0.0);
                        let _ = rpc("playback.set_volume", json!({ "volume": v }));
                    }
                    KeyCode::Char('e') => {
                        app.eq_idx = (app.eq_idx + 1) % presets.len();
                        let name = &presets[app.eq_idx].name;
                        let _ = rpc("dsp.set_preset", json!({ "name": name }));
                        app.status_msg = format!("Switched EQ preset -> {name}");
                    }
                    KeyCode::Char('l') => {
                        app.show_lyrics = !app.show_lyrics;
                        if app.show_lyrics && !app.track.id.is_empty() {
                            if let Ok(r) = rpc("api.lyrics", json!({ "id": app.track.id })) {
                                app.lyrics_text = r
                                    .pointer("/data/0/attributes/ttml")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("No TTML lyrics available for this track.")
                                    .to_string();
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        }
        Ok(())
    })();

    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    terminal.show_cursor()?;
    run_res
}
