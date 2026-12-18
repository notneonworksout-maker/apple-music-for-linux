mod discord_rpc;
mod history;
mod scrobbler;

use am_core::config::AppConfig;
use am_core::dsp::{builtin_dsp_presets, DspConfig, EQ_FREQUENCIES};
use am_core::ipc::{
    daemon_socket_path, runtime_dir, worker_socket_path, LiveTrackState, RpcRequest, RpcResponse,
};
use am_theming::ThemeManager;
use anyhow::{anyhow, Result};
use discord_rpc::DiscordRpc;
use history::PlayHistoryDb;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{broadcast, mpsc, oneshot, Mutex};
use zbus::{dbus_interface, zvariant::Value as ZValue, ConnectionBuilder, SignalContext};

struct WorkerConnection {
    tx: mpsc::UnboundedSender<String>,
    pending: Mutex<HashMap<u64, oneshot::Sender<RpcResponse>>>,
    next_id: AtomicU64,
}

impl WorkerConnection {
    fn new(tx: mpsc::UnboundedSender<String>) -> Self {
        Self {
            tx,
            pending: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
        }
    }

    async fn call(&self, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let req = RpcRequest::request(id, method, params);
        let line = serde_json::to_string(&req)?;

        let (resp_tx, resp_rx) = oneshot::channel();
        self.pending.lock().await.insert(id, resp_tx);

        if self.tx.send(line).is_err() {
            self.pending.lock().await.remove(&id);
            return Err(anyhow!("Headless audio worker disconnected"));
        }

        let seconds = if method == "auth.login" { 300 } else { 20 };
        match tokio::time::timeout(std::time::Duration::from_secs(seconds), resp_rx).await {
            Ok(Ok(resp)) => {
                if let Some(err) = resp.error {
                    Err(anyhow!("Worker RPC error ({}): {}", err.code, err.message))
                } else {
                    Ok(resp.result.unwrap_or(Value::Null))
                }
            }
            Ok(Err(_)) => Err(anyhow!("Worker closed before responding")),
            Err(_) => {
                self.pending.lock().await.remove(&id);
                Err(anyhow!("Worker RPC timeout for method '{method}'"))
            }
        }
    }

    fn notify(&self, method: &str, params: Value) {
        let req = RpcRequest::notification(method, params);
        if let Ok(line) = serde_json::to_string(&req) {
            let _ = self.tx.send(line);
        }
    }
}

struct DaemonState {
    track: RwLock<LiveTrackState>,
    authorized: RwLock<bool>,
    storefront: RwLock<String>,
    widevine_version: RwLock<String>,
    config: RwLock<AppConfig>,
    themes: RwLock<ThemeManager>,
    worker: Mutex<Option<Arc<WorkerConnection>>>,
    events_tx: broadcast::Sender<String>,
    dbus_conn: Mutex<Option<zbus::Connection>>,
    discord: Mutex<DiscordRpc>,
    history: Mutex<Option<PlayHistoryDb>>,
    last_recorded_track: RwLock<String>,
}

impl DaemonState {
    fn new() -> Arc<Self> {
        let config = AppConfig::load();
        let mut themes = ThemeManager::default();
        themes.load_spicetify_dir(&AppConfig::themes_dir());
        themes.select_by_name(&config.active_theme);
        themes.select_font(&config.active_font);
        let (events_tx, _) = broadcast::channel(128);
        let history_db = PlayHistoryDb::open().ok();

        Arc::new(Self {
            track: RwLock::new(LiveTrackState::default()),
            authorized: RwLock::new(false),
            storefront: RwLock::new(String::new()),
            widevine_version: RwLock::new(String::new()),
            config: RwLock::new(config),
            themes: RwLock::new(themes),
            worker: Mutex::new(None),
            events_tx,
            dbus_conn: Mutex::new(None),
            discord: Mutex::new(DiscordRpc::new()),
            history: Mutex::new(history_db),
            last_recorded_track: RwLock::new(String::new()),
        })
    }

    async fn call_worker(&self, method: &str, params: Value) -> Result<Value> {
        let worker = self.worker.lock().await.clone();
        match worker {
            Some(w) => w.call(method, params).await,
            None => Err(anyhow!("Headless Widevine audio worker is not connected")),
        }
    }

    async fn notify_worker(&self, method: &str, params: Value) {
        if let Some(w) = self.worker.lock().await.clone() {
            w.notify(method, params);
        }
    }

    async fn is_worker_connected(&self) -> bool {
        self.worker.lock().await.is_some()
    }

    fn broadcast_event(&self, method: &str, params: Value) {
        let msg = RpcRequest::notification(method, params);
        if let Ok(line) = serde_json::to_string(&msg) {
            let _ = self.events_tx.send(line);
        }
    }
}

struct MediaPlayer2 {
    state: Arc<DaemonState>,
}

#[dbus_interface(name = "org.mpris.MediaPlayer2")]
impl MediaPlayer2 {
    fn raise(&self) {
        self.state.broadcast_event("event.raise_ui", json!({}));
    }

    fn quit(&self) {
        let st = self.state.clone();
        tokio::spawn(async move {
            st.notify_worker("worker.shutdown", json!({})).await;
            std::process::exit(0);
        });
    }

    #[dbus_interface(property)]
    fn can_quit(&self) -> bool {
        true
    }

    #[dbus_interface(property)]
    fn can_raise(&self) -> bool {
        true
    }

    #[dbus_interface(property)]
    fn has_track_list(&self) -> bool {
        false
    }

    #[dbus_interface(property)]
    fn identity(&self) -> &'static str {
        "Apple Music"
    }

    #[dbus_interface(property)]
    fn desktop_entry(&self) -> &'static str {
        "com.applemusic.Linux"
    }

    #[dbus_interface(property)]
    fn supported_uri_schemes(&self) -> Vec<String> {
        vec!["https".into(), "itmss".into()]
    }

    #[dbus_interface(property)]
    fn supported_mime_types(&self) -> Vec<String> {
        vec!["audio/aac".into(), "audio/mp4".into(), "audio/flac".into()]
    }
}

struct MediaPlayer2Player {
    state: Arc<DaemonState>,
}

fn track_path(id: &str) -> String {
    let safe: String = id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
    format!("/org/applemusic/track/{}", if safe.is_empty() { "0" } else { &safe })
}

#[dbus_interface(name = "org.mpris.MediaPlayer2.Player")]
impl MediaPlayer2Player {
    fn next(&self) {
        let st = self.state.clone();
        tokio::spawn(async move {
            let _ = st.call_worker("playback.next", json!({})).await;
        });
    }

    fn previous(&self) {
        let st = self.state.clone();
        tokio::spawn(async move {
            let _ = st.call_worker("playback.previous", json!({})).await;
        });
    }

    fn pause(&self) {
        let st = self.state.clone();
        tokio::spawn(async move {
            let _ = st.call_worker("playback.pause", json!({})).await;
        });
    }

    fn play_pause(&self) {
        let st = self.state.clone();
        tokio::spawn(async move {
            let _ = st.call_worker("playback.toggle", json!({})).await;
        });
    }

    fn stop(&self) {
        let st = self.state.clone();
        tokio::spawn(async move {
            let _ = st.call_worker("playback.stop", json!({})).await;
        });
    }

    fn play(&self) {
        let st = self.state.clone();
        tokio::spawn(async move {
            let _ = st.call_worker("playback.play", json!({})).await;
        });
    }

    fn seek(&self, offset: i64) {
        let st = self.state.clone();
        tokio::spawn(async move {
            let params = json!({ "offset_secs": offset as f64 / 1_000_000.0 });
            let _ = st.call_worker("playback.seek_relative", params).await;
        });
    }

    fn set_position(&self, track_id: zbus::zvariant::ObjectPath<'_>, position_us: i64) {
        let Ok(track) = self.state.track.read() else { return };
        if track.id.is_empty() || track_id.as_str() != track_path(&track.id)
            || position_us < 0 || position_us as f64 > track.duration_secs * 1_000_000.0
        {
            return;
        }
        let secs = (position_us as f64) / 1_000_000.0;
        let st = self.state.clone();
        tokio::spawn(async move {
            let _ = st
                .call_worker("playback.seek", json!({ "position_secs": secs }))
                .await;
        });
    }

    #[dbus_interface(property)]
    fn playback_status(&self) -> String {
        self.state
            .track
            .read()
            .map(|s| {
                if s.status.is_empty() {
                    "Stopped".into()
                } else {
                    s.status.clone()
                }
            })
            .unwrap_or_else(|_| "Stopped".into())
    }

    #[dbus_interface(property)]
    fn volume(&self) -> f64 {
        self.state.track.read().map(|s| s.volume).unwrap_or(1.0)
    }

    #[dbus_interface(property)]
    fn set_volume(&self, value: f64) {
        let vol = value.clamp(0.0, 1.0);
        let st = self.state.clone();
        tokio::spawn(async move {
            let _ = st
                .call_worker("playback.set_volume", json!({ "volume": vol }))
                .await;
        });
    }

    #[dbus_interface(property)]
    fn position(&self) -> i64 {
        self.state
            .track
            .read()
            .map(|s| (s.position_secs * 1_000_000.0) as i64)
            .unwrap_or(0)
    }

    #[dbus_interface(property)]
    fn metadata(&self) -> HashMap<String, ZValue<'static>> {
        let mut map = HashMap::new();
        if let Ok(s) = self.state.track.read() {
            if !s.id.is_empty() {
                let path_str = track_path(&s.id);
                if let Ok(obj) = zbus::zvariant::ObjectPath::try_from(path_str) {
                    map.insert("mpris:trackid".into(), ZValue::from(obj));
                }
            }
            if !s.title.is_empty() {
                map.insert("xesam:title".into(), ZValue::from(s.title.clone()));
            }
            if !s.album.is_empty() {
                map.insert("xesam:album".into(), ZValue::from(s.album.clone()));
            }
            if !s.artist.is_empty() {
                map.insert("xesam:artist".into(), ZValue::from(vec![s.artist.clone()]));
            }
            if !s.artwork_url.is_empty() {
                map.insert("mpris:artUrl".into(), ZValue::from(s.artwork_url.clone()));
            }
            if s.duration_secs > 0.0 {
                map.insert(
                    "mpris:length".into(),
                    ZValue::from((s.duration_secs * 1_000_000.0) as i64),
                );
            }
        }
        map
    }

    #[dbus_interface(property)]
    fn can_go_next(&self) -> bool {
        true
    }

    #[dbus_interface(property)]
    fn can_go_previous(&self) -> bool {
        true
    }

    #[dbus_interface(property)]
    fn can_play(&self) -> bool {
        true
    }

    #[dbus_interface(property)]
    fn can_pause(&self) -> bool {
        true
    }

    #[dbus_interface(property)]
    fn can_seek(&self) -> bool {
        self.state.track.read().map(|t| t.duration_secs > 0.0).unwrap_or(false)
    }

    #[dbus_interface(property)]
    fn can_control(&self) -> bool {
        true
    }
}

struct AppleMusicDaemonDbus {
    state: Arc<DaemonState>,
}

#[dbus_interface(name = "org.applemusic.Linux.Daemon")]
impl AppleMusicDaemonDbus {
    fn open_mini(&self) {
        self.state.broadcast_event("event.toggle_mini", json!({}));
    }

    fn open_eq(&self) {
        self.state.broadcast_event("event.open_eq", json!({}));
    }

    fn cycle_eq_preset(&self) -> String {
        let presets = builtin_dsp_presets();
        let next_name = self
            .state
            .config
            .write()
            .ok()
            .map(|mut cfg| {
                let idx = presets
                    .iter()
                    .position(|p| p.name.eq_ignore_ascii_case(&cfg.dsp.active_preset))
                    .map(|i| (i + 1) % presets.len())
                    .unwrap_or(0);
                let name = presets[idx].name.clone();
                cfg.dsp.apply_preset(&name);
                cfg.dsp.clamp_all();
                let _ = cfg.save();
                let dsp_val = serde_json::to_value(&cfg.dsp).unwrap_or(Value::Null);
                let st = self.state.clone();
                tokio::spawn(async move {
                    let _ = st.call_worker("dsp.apply_config", dsp_val.clone()).await;
                    st.broadcast_event("event.dsp_changed", dsp_val);
                });
                name
            })
            .unwrap_or_else(|| "Flat".into());
        next_name
    }

    #[dbus_interface(property)]
    fn active_eq_preset(&self) -> String {
        self.state
            .config
            .read()
            .map(|c| c.dsp.active_preset.clone())
            .unwrap_or_else(|_| "Flat".into())
    }

    #[dbus_interface(property)]
    fn accent_color(&self) -> String {
        self.state
            .themes
            .read()
            .map(|tm| tm.active().accent.clone())
            .unwrap_or_else(|_| "#fa233b".into())
    }
}

fn daemon_rss_mb() -> f64 {
    if let Ok(statm) = std::fs::read_to_string("/proc/self/statm") {
        if let Some(pages) = statm.split_whitespace().nth(1).and_then(|s| s.parse::<u64>().ok()) {
            return ((pages * 4096) as f64) / (1024.0 * 1024.0);
        }
    }
    0.0
}

fn read_custom_css() -> String {
    let path = AppConfig::config_dir().join("custom.css");
    std::fs::read_to_string(path).unwrap_or_default()
}

async fn emit_mpris_changes(state: &Arc<DaemonState>) {
    let conn_opt = state.dbus_conn.lock().await.clone();
    if let Some(c) = conn_opt {
        if let Ok(iface_ref) = c
            .object_server()
            .interface::<_, MediaPlayer2Player>("/org/mpris/MediaPlayer2")
            .await
        {
            if let Ok(sig_ctx) = SignalContext::new(&c, "/org/mpris/MediaPlayer2") {
                let iface = iface_ref.get().await;
                let _ = iface.playback_status_changed(&sig_ctx).await;
                let _ = iface.metadata_changed(&sig_ctx).await;
            }
        }
    }
}

async fn handle_worker_stream(stream: UnixStream, state: Arc<DaemonState>) {
    let (read_half, mut write_half) = stream.into_split();
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    let worker_conn = Arc::new(WorkerConnection::new(tx));

    {
        let mut slot = state.worker.lock().await;
        *slot = Some(worker_conn.clone());
    }
    state.broadcast_event("event.worker_status", json!({ "connected": true }));

    let writer = tokio::spawn(async move {
        while let Some(mut line) = rx.recv().await {
            line.push('\n');
            if write_half.write_all(line.as_bytes()).await.is_err() {
                break;
            }
            let _ = write_half.flush().await;
        }
    });

    let mut lines = BufReader::new(read_half).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let val: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(_) => continue,
        };

        // Check if this is an RPC Response (has "id" and no "method")
        if val.get("method").is_none() && val.get("id").is_some() {
            if let Ok(resp) = serde_json::from_value::<RpcResponse>(val) {
                if let Some(id_num) = resp.id.as_u64() {
                    if let Some(waiter) = worker_conn.pending.lock().await.remove(&id_num) {
                        let _ = waiter.send(resp);
                    }
                }
            }
            continue;
        }

        // Otherwise it's a Notification from the worker
        if let Some(method) = val.get("method").and_then(|m| m.as_str()) {
            let params = val.get("params").cloned().unwrap_or(Value::Null);
            match method {
                "event.ready" => {
                    if let Some(wv) = params.get("widevine_version").and_then(|v| v.as_str()) {
                        if let Ok(mut w) = state.widevine_version.write() {
                            *w = wv.to_string();
                        }
                    }
                    if let Some(auth) = params.get("authorized").and_then(|v| v.as_bool()) {
                        if let Ok(mut a) = state.authorized.write() {
                            *a = auth;
                        }
                    }
                    if let Some(sf) = params.get("storefront").and_then(Value::as_str) {
                        if let Ok(mut storefront) = state.storefront.write() {
                            *storefront = sf.to_string();
                        }
                    }
                    // Immediately push persisted DSP config to headless audio worker
                    if let Ok(cfg) = state.config.read() {
                        if let Ok(dsp_val) = serde_json::to_value(&cfg.dsp) {
                            let st_clone = state.clone();
                            tokio::spawn(async move {
                                st_clone.notify_worker("dsp.apply_config", dsp_val).await;
                            });
                        }
                    }
                    state.broadcast_event("event.ready", params);
                }
                "event.auth_changed" => {
                    if let Some(auth) = params.get("authorized").and_then(|v| v.as_bool()) {
                        if let Ok(mut a) = state.authorized.write() {
                            *a = auth;
                        }
                    }
                    if let Some(sf) = params.get("storefront").and_then(|v| v.as_str()) {
                        if let Ok(mut s) = state.storefront.write() {
                            *s = sf.to_string();
                        }
                    }
                    state.broadcast_event("event.auth_changed", params);
                }
                "event.track_state" => {
                    if let Ok(track) = serde_json::from_value::<LiveTrackState>(params.clone()) {
                        let should_emit_mpris = {
                            if let Ok(mut cur) = state.track.write() {
                                let changed = cur.id != track.id
                                    || cur.title != track.title
                                    || cur.status != track.status
                                    || cur.artwork_url != track.artwork_url;
                                *cur = track.clone();
                                changed
                            } else {
                                false
                            }
                        };
                        if should_emit_mpris {
                            emit_mpris_changes(&state).await;
                        }

                        // Update Discord / Vesktop Rich Presence
                        {
                            let mut drpc = state.discord.lock().await;
                            drpc.update(&track);
                        }

                        // Record to SQLite play history & trigger Last.fm / ListenBrainz scrobble once per track
                        if track.status == "Playing" && !track.title.is_empty() {
                            let rec_key = format!("{}::{}", track.id, track.title);
                            let should_record = state
                                .last_recorded_track
                                .read()
                                .map(|k| *k != rec_key)
                                .unwrap_or(false);
                            if should_record {
                                if let Ok(mut k) = state.last_recorded_track.write() {
                                    *k = rec_key;
                                }
                                if let Some(ref db) = *state.history.lock().await {
                                    let _ = db.record_play(&track);
                                }
                                if let Ok(cfg) = state.config.read() {
                                    let sc_cfg = cfg.scrobbler.clone();
                                    let t_clone = track.clone();
                                    tokio::spawn(async move {
                                        scrobbler::submit_scrobble(sc_cfg, t_clone).await;
                                    });
                                }
                            }
                        }
                    }
                    state.broadcast_event("event.track_state", params);
                }
                other => {
                    state.broadcast_event(other, params);
                }
            }
        }
    }

    writer.abort();
    worker_conn.pending.lock().await.clear();
    {
        let mut slot = state.worker.lock().await;
        if slot.as_ref().map(|w| Arc::ptr_eq(w, &worker_conn)).unwrap_or(false) {
            *slot = None;
        } else {
            return;
        }
    }
    state.broadcast_event("event.worker_status", json!({ "connected": false }));
}

async fn handle_client_stream(stream: UnixStream, state: Arc<DaemonState>) {
    let (read_half, mut write_half) = stream.into_split();
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();

    let writer = tokio::spawn(async move {
        while let Some(mut line) = rx.recv().await {
            line.push('\n');
            if write_half.write_all(line.as_bytes()).await.is_err() {
                break;
            }
            let _ = write_half.flush().await;
        }
    });

    let mut sub_task: Option<tokio::task::JoinHandle<()>> = None;
    let mut lines = BufReader::new(read_half).lines();

    while let Ok(Some(line)) = lines.next_line().await {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let req: RpcRequest = match serde_json::from_str(trimmed) {
            Ok(r) => r,
            Err(e) => {
                let err = RpcResponse::err(Value::Null, -32700, format!("Parse error: {e}"));
                if let Ok(s) = serde_json::to_string(&err) {
                    let _ = tx.send(s);
                }
                continue;
            }
        };

        let id = req.id.clone().unwrap_or(Value::Null);
        let response = match req.method.as_str() {
            "daemon.status" => {
                let track = state.track.read().map(|t| t.clone()).unwrap_or_default();
                let authorized = state.authorized.read().map(|a| *a).unwrap_or(false);
                let storefront = state.storefront.read().map(|s| s.clone()).unwrap_or_default();
                let widevine = state.widevine_version.read().map(|w| w.clone()).unwrap_or_default();
                let worker_connected = state.is_worker_connected().await;
                let (active_theme, active_font) = state
                    .themes
                    .read()
                    .map(|tm| (tm.active().clone(), tm.active_font().clone()))
                    .unwrap_or_else(|_| {
                        let d = ThemeManager::default();
                        (d.active().clone(), d.active_font().clone())
                    });

                RpcResponse::ok(
                    id,
                    json!({
                        "worker_connected": worker_connected,
                        "authorized": authorized,
                        "storefront": storefront,
                        "widevine_version": widevine,
                        "daemon_rss_mb": (daemon_rss_mb() * 10.0).round() / 10.0,
                        "track": track,
                        "active_theme": active_theme,
                        "active_font": active_font,
                    }),
                )
            }
            "events.subscribe" => {
                if sub_task.is_none() {
                    let mut b_rx = state.events_tx.subscribe();
                    let out_tx = tx.clone();
                    sub_task = Some(tokio::spawn(async move {
                        while let Ok(ev_line) = b_rx.recv().await {
                            if out_tx.send(ev_line).is_err() {
                                break;
                            }
                        }
                    }));
                }
                RpcResponse::ok(id, json!({ "subscribed": true }))
            }
            "theme.list" => {
                let payload = state.themes.read().map(|tm| {
                    let active = tm.active().clone();
                    let font = tm.active_font().clone();
                    let css = active.to_apple_music_css(&font.css);
                    json!({
                        "active": active,
                        "active_font": font,
                        "themes": tm.themes,
                        "fonts": tm.fonts,
                        "css": css,
                        "custom_css": read_custom_css(),
                    })
                });
                match payload {
                    Ok(v) => RpcResponse::ok(id, v),
                    Err(e) => RpcResponse::err(id, -32000, format!("Theme lock error: {e}")),
                }
            }
            "theme.select" => {
                let name = req
                    .params
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let mut ok = false;
                if let Ok(mut tm) = state.themes.write() {
                    if tm.select_by_name(&name) {
                        ok = true;
                        if let Ok(mut cfg) = state.config.write() {
                            cfg.active_theme = name.clone();
                            let _ = cfg.save();
                        }
                    }
                }
                if ok {
                    state.broadcast_event("event.theme_changed", json!({ "name": name }));
                    RpcResponse::ok(id, json!({ "selected": name }))
                } else {
                    RpcResponse::err(id, -32602, format!("Unknown theme: {name}"))
                }
            }
            "font.select" => {
                let font_id = req
                    .params
                    .get("id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let mut ok = false;
                if let Ok(mut tm) = state.themes.write() {
                    if tm.select_font(&font_id) {
                        ok = true;
                        if let Ok(mut cfg) = state.config.write() {
                            cfg.active_font = font_id.clone();
                            let _ = cfg.save();
                        }
                    }
                }
                if ok {
                    state.broadcast_event("event.font_changed", json!({ "id": font_id }));
                    RpcResponse::ok(id, json!({ "selected": font_id }))
                } else {
                    RpcResponse::err(id, -32602, format!("Unknown font: {font_id}"))
                }
            }
            "dsp.get_state" => {
                let dsp = state
                    .config
                    .read()
                    .map(|c| c.dsp.clone())
                    .unwrap_or_default();
                RpcResponse::ok(
                    id,
                    json!({
                        "frequencies_hz": EQ_FREQUENCIES,
                        "config": dsp,
                    }),
                )
            }
            "dsp.list_presets" => {
                RpcResponse::ok(
                    id,
                    json!({
                        "frequencies_hz": EQ_FREQUENCIES,
                        "presets": builtin_dsp_presets(),
                    }),
                )
            }
            "dsp.set_preset" => {
                let name = req
                    .params
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let updated: Option<DspConfig> = state.config.write().ok().and_then(|mut cfg| {
                    if cfg.dsp.apply_preset(&name).is_some() {
                        cfg.dsp.clamp_all();
                        let _ = cfg.save();
                        Some(cfg.dsp.clone())
                    } else {
                        None
                    }
                });
                match updated {
                    Some(dsp) => {
                        let dsp_val = serde_json::to_value(&dsp).unwrap_or(Value::Null);
                        let _ = state.call_worker("dsp.apply_config", dsp_val.clone()).await;
                        state.broadcast_event("event.dsp_changed", dsp_val.clone());
                        RpcResponse::ok(id, json!({ "config": dsp_val }))
                    }
                    None => RpcResponse::err(id, -32602, format!("Unknown DSP preset: {name}")),
                }
            }
            "dsp.set_config" | "dsp.set_eq" => {
                let updated: Option<DspConfig> = state.config.write().ok().map(|mut cfg| {
                    if let Some(enabled) = req.params.get("enabled").and_then(|v| v.as_bool()) {
                        cfg.dsp.enabled = enabled;
                    }
                    if let Some(preamp) = req.params.get("preamp_db").and_then(|v| v.as_f64()) {
                        cfg.dsp.preamp_db = preamp as f32;
                        cfg.dsp.active_preset = "Custom".into();
                    }
                    if let Some(arr) = req.params.get("bands_db").and_then(|v| v.as_array()) {
                        if arr.len() == 10 {
                            for (i, v) in arr.iter().enumerate() {
                                if let Some(f) = v.as_f64() {
                                    cfg.dsp.bands_db[i] = f as f32;
                                }
                            }
                            cfg.dsp.active_preset = "Custom".into();
                        }
                    }
                    if let Some(band_idx) = req.params.get("band").and_then(|v| v.as_u64()) {
                        if let Some(gain) = req.params.get("gain_db").and_then(|v| v.as_f64()) {
                            if (band_idx as usize) < 10 {
                                cfg.dsp.bands_db[band_idx as usize] = gain as f32;
                                cfg.dsp.active_preset = "Custom".into();
                            }
                        }
                    }
                    if let Some(sc) = req.params.get("soundcheck").and_then(|v| v.as_bool()) {
                        cfg.dsp.soundcheck = sc;
                    }
                    if let Some(sp) = req.params.get("spatializer").and_then(|v| v.as_bool()) {
                        cfg.dsp.spatializer = sp;
                    }
                    if let Some(mix) = req.params.get("spatializer_mix").and_then(|v| v.as_f64()) {
                        cfg.dsp.spatializer_mix = mix as f32;
                    }
                    if let Some(cf) = req.params.get("crossfade_secs").and_then(|v| v.as_f64()) {
                        cfg.dsp.crossfade_secs = cf as f32;
                    }
                    if let Some(fft) = req.params.get("fft_enabled").and_then(|v| v.as_bool()) {
                        cfg.dsp.fft_enabled = fft;
                    }
                    cfg.dsp.clamp_all();
                    let _ = cfg.save();
                    cfg.dsp.clone()
                });
                match updated {
                    Some(dsp) => {
                        let dsp_val = serde_json::to_value(&dsp).unwrap_or(Value::Null);
                        let _ = state.call_worker("dsp.apply_config", dsp_val.clone()).await;
                        state.broadcast_event("event.dsp_changed", dsp_val.clone());
                        RpcResponse::ok(id, json!({ "config": dsp_val }))
                    }
                    None => RpcResponse::err(id, -32000, "Failed to update DSP config"),
                }
            }
            "history.recent" => {
                let limit = req
                    .params
                    .get("limit")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(20) as usize;
                let guard = state.history.lock().await;
                match guard.as_ref().map(|db| db.recent(limit)) {
                    Some(Ok(v)) => RpcResponse::ok(id, v),
                    Some(Err(e)) => RpcResponse::err(id, -32000, e.to_string()),
                    None => RpcResponse::err(id, -32000, "SQLite history database unavailable"),
                }
            }
            "history.stats" => {
                let guard = state.history.lock().await;
                match guard.as_ref().map(|db| db.stats()) {
                    Some(Ok(v)) => RpcResponse::ok(id, v),
                    Some(Err(e)) => RpcResponse::err(id, -32000, e.to_string()),
                    None => RpcResponse::err(id, -32000, "SQLite history database unavailable"),
                }
            }
            "history.record" => {
                match serde_json::from_value::<LiveTrackState>(req.params.clone()) {
                    Ok(track) => {
                        let guard = state.history.lock().await;
                        match guard.as_ref().map(|db| db.record_play(&track)) {
                            Some(Ok(())) => RpcResponse::ok(id, json!({ "recorded": true })),
                            Some(Err(e)) => RpcResponse::err(id, -32000, e.to_string()),
                            None => RpcResponse::err(id, -32000, "SQLite history database unavailable"),
                        }
                    }
                    Err(e) => RpcResponse::err(id, -32602, format!("Invalid track payload: {e}")),
                }
            }
            "discord.status" => {
                let connected = state.discord.lock().await.is_connected();
                RpcResponse::ok(id, json!({ "connected": connected }))
            }
            method if method.starts_with("playback.")
                || method.starts_with("auth.")
                || method.starts_with("api.")
                || method.starts_with("dsp.")
                || method.starts_with("worker.") =>
            {
                match state.call_worker(method, req.params).await {
                    Ok(res) => RpcResponse::ok(id, res),
                    Err(e) => RpcResponse::err(id, -32001, e.to_string()),
                }
            }
            other => RpcResponse::err(id, -32601, format!("Unknown method: {other}")),
        };

        if req.id.is_some() {
            if let Ok(s) = serde_json::to_string(&response) {
                let _ = tx.send(s);
            }
        }
    }

    if let Some(handle) = sub_task {
        handle.abort();
    }
    writer.abort();
}

fn find_worker_paths() -> Option<(PathBuf, PathBuf)> {
    let mut roots = Vec::new();
    if let Ok(env_root) = std::env::var("AMFL_ROOT") {
        roots.push(PathBuf::from(env_root));
    }
    if let Some(home) = dirs::home_dir() {
        roots.push(home.join("apple-music-for-linux"));
    }
    if let Ok(cwd) = std::env::current_dir() {
        roots.push(cwd);
    }

    for root in roots {
        // Invoke dist/electron directly to avoid the ~54 MB Node CLI wrapper process
        let direct_electron = root.join("shell/node_modules/electron/dist/electron");
        let fallback_electron = root.join("shell/node_modules/.bin/electron");
        let worker = root.join("shell/worker.js");
        if direct_electron.exists() && worker.exists() {
            return Some((direct_electron, worker));
        }
        if fallback_electron.exists() && worker.exists() {
            return Some((fallback_electron, worker));
        }
    }
    None
}

fn bind_unix_socket(path: &PathBuf) -> Result<UnixListener> {
    if path.exists() {
        let _ = std::fs::remove_file(path);
    }
    let listener = UnixListener::bind(path)?;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    Ok(listener)
}

#[tokio::main]
async fn main() -> Result<()> {
    let spawn_worker = std::env::args().any(|a| a == "--spawn-worker")
        || std::env::var("AMFL_SPAWN_WORKER").ok().as_deref() == Some("1");

    let rdir = runtime_dir();
    std::fs::create_dir_all(&rdir)?;
    let _ = std::fs::set_permissions(&rdir, std::fs::Permissions::from_mode(0o700));

    let worker_sock = worker_socket_path();
    let daemon_sock = daemon_socket_path();

    let worker_listener = bind_unix_socket(&worker_sock)?;
    let daemon_listener = bind_unix_socket(&daemon_sock)?;

    let state = DaemonState::new();

    // Register the SINGLE authoritative MPRIS2 service on session D-Bus
    if let Ok(builder) = ConnectionBuilder::session() {
        if let Ok(builder) = builder.name("org.mpris.MediaPlayer2.apple_music_linux") {
            if let Ok(builder) = builder.serve_at(
                "/org/mpris/MediaPlayer2",
                MediaPlayer2 {
                    state: state.clone(),
                },
            ) {
                if let Ok(builder) = builder.serve_at(
                    "/org/mpris/MediaPlayer2",
                    MediaPlayer2Player {
                        state: state.clone(),
                    },
                ) {
                    if let Ok(builder) = builder.serve_at(
                        "/org/mpris/MediaPlayer2",
                        AppleMusicDaemonDbus {
                            state: state.clone(),
                        },
                    ) {
                        if let Ok(conn) = builder.build().await {
                            *state.dbus_conn.lock().await = Some(conn);
                        }
                    }
                }
            }
        }
    }

    // Worker socket accept loop
    let w_state = state.clone();
    tokio::spawn(async move {
        loop {
            match worker_listener.accept().await {
                Ok((stream, _)) => {
                    tokio::spawn(handle_worker_stream(stream, w_state.clone()));
                }
                Err(_) => tokio::time::sleep(std::time::Duration::from_millis(200)).await,
            }
        }
    });

    // Client socket accept loop
    let c_state = state.clone();
    tokio::spawn(async move {
        loop {
            match daemon_listener.accept().await {
                Ok((stream, _)) => {
                    tokio::spawn(handle_client_stream(stream, c_state.clone()));
                }
                Err(_) => tokio::time::sleep(std::time::Duration::from_millis(200)).await,
            }
        }
    });

    // Optionally spawn the headless CastLabs Electron Widevine worker
    let mut worker_child = if spawn_worker {
        if let Some((electron_bin, worker_js)) = find_worker_paths() {
            let mut cmd = tokio::process::Command::new(&electron_bin);
            cmd.arg(&worker_js)
                .env("AMFL_WORKER_SOCK", &worker_sock)
                .kill_on_drop(true);
            cmd.spawn().ok()
        } else {
            eprintln!("[apple-music-daemon] Could not locate shell/worker.js to spawn.");
            None
        }
    } else {
        None
    };

    eprintln!(
        "[apple-music-daemon] Ready.\n  worker.sock: {}\n  daemon.sock: {}\n  MPRIS2:      org.mpris.MediaPlayer2.apple_music_linux",
        worker_sock.display(),
        daemon_sock.display()
    );

    tokio::signal::ctrl_c().await?;

    state.notify_worker("worker.shutdown", json!({})).await;
    if let Some(ref mut child) = worker_child {
        let _ = child.kill().await;
    }
    let _ = std::fs::remove_file(&worker_sock);
    let _ = std::fs::remove_file(&daemon_sock);
    Ok(())
}
