mod discord_rpc;
mod history;
mod scrobbler;
mod worker_connection;
mod instance;
mod backend;
mod shutdown;
mod browser_backend;
mod diagnostic;
mod framing;

use am_core::config::AppConfig;
use am_core::dsp::{builtin_dsp_presets, DspConfig, EQ_FREQUENCIES};
use am_core::ipc::{
    daemon_socket_path, runtime_dir, worker_socket_path, LiveTrackState, RpcRequest, RpcResponse,
};
use am_theming::ThemeManager;
use anyhow::{anyhow, Result};
use std::collections::HashMap;
use discord_rpc::DiscordRpc;
use history::{PlayHistoryDb,BrowserListening};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use tokio::io::{AsyncWriteExt, BufReader};
#[cfg(test)]
use tokio::io::AsyncBufReadExt;
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{broadcast, mpsc, watch, Mutex, Semaphore};
use backend::BackendStatus;
use browser_backend::{BrowserControl, BrowserPlayer, BrowserOwnerLost};
use instance::{InstanceLock, SocketLease};
use worker_connection::WorkerConnection;
use zbus::{dbus_interface, zvariant::Value as ZValue, ConnectionBuilder, SignalContext};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BackendMode { Browser, Provider }
impl BackendMode {
    fn label(self) -> &'static str {
        match self { Self::Browser => "official_browser", Self::Provider => "musickit" }
    }
}

struct BrowserSelection {
    generation: u64,
    // Opaque incarnation, not a credential; guards UI commands across daemon restarts.
    selection_id: Option<String>,
    listening:BrowserListening,
    player: Option<Arc<dyn BrowserControl>>,
    selecting: bool,
    // Each generation has its own RAII I/O permit. A superseded read
    // cannot block the new session, and cancellation releases the permit.
    io: Arc<Semaphore>,
}
impl Default for BrowserSelection {
    fn default() -> Self {
        Self { generation: 0, selection_id: None, listening:BrowserListening::default(), player: None, selecting: false, io: Arc::new(Semaphore::new(1)) }
    }
}
impl BrowserSelection {
    fn next_generation(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.selection_id = new_selection_id();
        self.listening.reset();
        self.io = Arc::new(Semaphore::new(1));
    }
}

fn new_selection_id()->Option<String>{
    use std::io::Read;
    let mut random=[0u8;16];
    std::fs::File::open("/dev/urandom").ok()?.read_exact(&mut random).ok()?;
    Some(random.iter().map(|b|format!("{b:02x}")).collect())
}

struct DaemonState {
    mode: BackendMode,
    browser: Mutex<BrowserSelection>,
    track: RwLock<LiveTrackState>,
    authorized: RwLock<bool>,
    storefront: RwLock<String>,
    widevine_version: RwLock<String>,
    config: RwLock<AppConfig>,
    themes: RwLock<ThemeManager>,
    worker: Mutex<Option<Arc<WorkerConnection>>>,
    backend: RwLock<BackendStatus>,
    shutdown: watch::Sender<bool>,
    events_tx: broadcast::Sender<String>,
    track_events: watch::Sender<Option<String>>,
    fft_events: watch::Sender<Option<String>>,
    dbus_conn: Mutex<Option<zbus::Connection>>,
    discord: Mutex<DiscordRpc>,
    history: Arc<Mutex<Option<PlayHistoryDb>>>,
    history_writes: Arc<Semaphore>,
    last_recorded_track: RwLock<String>,
}

impl DaemonState {
    fn new(mode: BackendMode) -> Arc<Self> {
        let config = AppConfig::load();
        let mut themes = ThemeManager::default();
        themes.load_spicetify_dir(&AppConfig::themes_dir());
        themes.select_by_name(&config.active_theme);
        themes.select_font(&config.active_font);
        let history_db = PlayHistoryDb::open().ok();
        Self::from_parts(config, themes, history_db, mode)
    }

    fn from_parts(config: AppConfig, themes: ThemeManager, history_db: Option<PlayHistoryDb>, mode: BackendMode) -> Arc<Self> {
        let (events_tx, _) = broadcast::channel(128);
        Arc::new(Self {
            mode,
            browser: Mutex::new(BrowserSelection::default()),
            track: RwLock::new(LiveTrackState::default()),
            authorized: RwLock::new(false),
            storefront: RwLock::new(String::new()),
            widevine_version: RwLock::new(String::new()),
            config: RwLock::new(config),
            themes: RwLock::new(themes),
            worker: Mutex::new(None),
            backend: RwLock::new(BackendStatus::Disconnected),
            shutdown: watch::channel(false).0,
            events_tx,
            track_events: watch::channel(None).0,
            fft_events: watch::channel(None).0,
            dbus_conn: Mutex::new(None),
            discord: Mutex::new(DiscordRpc::new()),
            history: Arc::new(Mutex::new(history_db)),
            history_writes:Arc::new(Semaphore::new(1)),
            last_recorded_track: RwLock::new(String::new()),
        })
    }

    async fn call_worker(&self, method: &str, params: Value) -> Result<Value> {
        self.call_worker_for_selection(method,params,None).await
    }

    async fn call_worker_for_selection(&self, method: &str, params: Value, expected:Option<&str>) -> Result<Value> {
        if self.mode == BackendMode::Browser {
            if method == "auth.status" {
                return Ok(json!({"authorized":null,"status":"browser_managed"}));
            }
            if !method.starts_with("playback.") {
                return Err(anyhow!("This feature requires an authorized MusicKit developer integration. Use the official web player for login, catalog and library."));
            }
            // Never queue controls behind a slow media session: a client
            // can time out or close while waiting, then execute a stale
            // command when the old lock is finally released.
            let mut browser = self.browser.try_lock()
                .map_err(|_| anyhow!("Browser session busy; retry the control explicitly"))?;
            if browser.selecting { return Err(anyhow!("Browser selection in progress")); }
            if let Some(expected)=expected {
                if browser.selection_id.as_deref()!=Some(expected){
                    return Err(anyhow!("Browser selection changed; refresh and retry explicitly"));
                }
            }
            let selected = browser.player.as_ref().ok_or_else(|| anyhow!("Open the official web player, then explicitly select its browser media session"))?;
            let _permit = browser.io.clone().try_acquire_owned()
                .map_err(|_| anyhow!("Browser session busy; retry the control explicitly"))?;
            // Hold the selection guard while dispatching a side-effecting
            // command. A completed clear may never precede an old command.
            let result=tokio::time::timeout(std::time::Duration::from_secs(4),
                selected.command(method,params)).await.map_err(|_|anyhow!("Browser media control timed out")).and_then(|v|v);
            if let Err(error)=&result {
                if error.is::<BrowserOwnerLost>(){self.retire_browser(&mut browser,error.to_string());}
            }
            return result;
        }
        if method.starts_with("playback.") || method.starts_with("api.") || method.starts_with("auth.") {
            let backend = self.backend.read().map(|b| b.clone()).unwrap_or_default();
            if let Some(reason) = backend.unavailable_reason() {
                return Err(anyhow!("{reason}"));
            }
        }
        let worker = self.worker.lock().await.clone();
        match worker {
            Some(w) => w.call(method, params).await,
            None => Err(anyhow!("Headless Widevine audio worker is not connected")),
        }
    }

    fn busy_browser_status() -> Value {
        json!({"backend":"official_browser","busy":true,
            "error":"Browser session busy; retry status","authorization":"browser_managed"})
    }

    async fn browser_status(&self) -> Value {
        // Clone a pinned player and per-generation permit, then perform the
        // read outside the selection lock. Clear/reselect remain responsive.
        let (generation, player, _permit) = {
            let Ok(browser) = self.browser.try_lock() else { return Self::busy_browser_status() };
            if browser.selecting {
                return json!({"selected":null,"backend":"official_browser","selecting":true,
                    "can_control":false,"error":"Browser selection in progress","authorization":"browser_managed"});
            }
            let Some(player) = browser.player.clone() else {
                let reason = self.backend.read().ok().and_then(|b| b.error().map(str::to_owned));
                let mut status = json!({"selected":null,"backend":"official_browser",
                    "can_control":false,"authorization":"browser_managed"});
                if let Some(reason)=reason { status["error"]=json!(reason); }
                return status;
            };
            let Ok(permit) = browser.io.clone().try_acquire_owned() else { return Self::busy_browser_status() };
            (browser.generation,player,permit)
        };
        let result = tokio::time::timeout(std::time::Duration::from_secs(4), player.status()).await;
        let mut browser = self.browser.lock().await;
        if browser.generation != generation {
            return json!({"backend":"official_browser","stale":true,"can_control":false,
                "error":"Browser selection changed; refresh status","authorization":"browser_managed"});
        }
        match result {
            Ok(Ok(mut snapshot)) => {
                match Self::verified_browser_track(&snapshot) {
                    Ok(track) => {
                        let confirmed=snapshot.get("source_confirmed").and_then(Value::as_bool)==Some(true);
                        if let Some(seconds)=browser.listening.observe(&track,std::time::Instant::now(),confirmed){
                            // Do not wait on disk while holding media selection. At most one
                            // local receipt can be in flight; skip rather than stall playback.
                            if let Ok(permit)=self.history_writes.clone().try_acquire_owned(){
                                let history=self.history.clone();let receipt=track.clone();
                                tokio::task::spawn_blocking(move||{
                                    let _permit=permit;
                                    if let Some(db)=history.blocking_lock().as_ref(){let _=db.record_browser_observation(&receipt,seconds);}
                                });
                            }
                        }
                        self.publish_browser_track(track);
                    }
                    Err(e) => {
                        browser.listening.reset();
                        let reason=e.to_string();
                        if let Ok(mut backend)=self.backend.write(){*backend=BackendStatus::Failed(reason.clone());}
                        self.reset_browser_track();
                        if !snapshot.is_object(){snapshot=json!({"backend":"official_browser"});}
                        snapshot["track"]=Value::Null;
                        snapshot["can_control"]=json!(false);
                        snapshot["error"]=json!(reason);
                    }
                }
                if snapshot.get("can_control").and_then(Value::as_bool)==Some(true){
                    snapshot["selection_id"]=json!(browser.selection_id);
                }
                snapshot
            }
            result => {
                browser.listening.reset();
                let owner_lost=matches!(&result,Ok(Err(e)) if e.is::<BrowserOwnerLost>());
                let reason=match result { Ok(Err(e))=>e.to_string(), _=>"Browser status timed out".into() };
                if owner_lost {
                    self.retire_browser(&mut browser,reason.clone());
                } else {
                    if let Ok(mut backend)=self.backend.write(){*backend=BackendStatus::Failed(reason.clone());}
                    self.reset_browser_track();
                }
                json!({"backend":"official_browser","error":reason,"can_control":false,"authorization":"browser_managed"})
            }
        }
    }

    fn verified_browser_track(snapshot:&Value)->Result<LiveTrackState> {
        if let Some(error)=snapshot.get("error").and_then(Value::as_str){return Err(anyhow!("{error}"));}
        if snapshot.get("source_other").and_then(Value::as_bool) != Some(false){
            return Err(anyhow!("Selected browser reports another media page or invalid source status"));
        }
        if snapshot.get("can_control").and_then(Value::as_bool) != Some(true){
            return Err(anyhow!("Selected browser does not allow media control"));
        }
        let track=snapshot.get("track").cloned().and_then(|v|serde_json::from_value::<LiveTrackState>(v).ok())
            .ok_or_else(||anyhow!("Selected browser returned invalid track state"))?;
        if !matches!(track.status.as_str(),"Playing"|"Paused"|"Stopped"){
            return Err(anyhow!("Selected browser returned invalid playback status"));
        }
        Ok(track)
    }

    fn publish_browser_track(&self, track:LiveTrackState) {
        if let Ok(mut backend)=self.backend.write(){*backend=BackendStatus::Ready;}
        let changed=self.track.write().map(|mut old| {
            if *old==track {false} else {*old=track.clone();true}
        }).unwrap_or(false);
        if changed {self.broadcast_event("event.track_state",json!(track));}
    }

    fn reset_browser_track(&self) {
        let stopped=LiveTrackState{status:"Stopped".into(),..Default::default()};
        let changed=self.track.write().map(|mut track|{
            if *track==stopped{false}else{*track=stopped.clone();true}
        }).unwrap_or(false);
        self.fft_events.send_if_modified(|value|{
            if value.is_some(){*value=None;true}else{false}
        });
        if changed{self.broadcast_event("event.track_state",json!(stopped));}
    }

    fn retire_browser(&self,browser:&mut BrowserSelection,reason:String){
        browser.next_generation();
        browser.player=None;
        browser.selecting=false;
        if let Ok(mut backend)=self.backend.write(){*backend=BackendStatus::Failed(reason);}
        self.reset_browser_track();
    }

    async fn select_browser_with<F>(&self,future:F)->Result<Value>
    where F:std::future::Future<Output=Result<Arc<dyn BrowserControl>>> {
        let generation={
            let mut browser=self.browser.lock().await;
            browser.next_generation();
            // Explicit change of selection revokes the previous target.
            // No control can reach it while the new candidate is resolving.
            browser.player=None;
            browser.selecting=true;
            if let Ok(mut backend)=self.backend.write(){*backend=BackendStatus::Initializing;}
            self.reset_browser_track();
            browser.generation
        };
        // Include both discovery and readiness validation in one deadline.
        let result=tokio::time::timeout(std::time::Duration::from_secs(4),async {
            let player=future.await?;
            let snapshot=player.status().await?;
            let track=Self::verified_browser_track(&snapshot)?;
            Ok::<_,anyhow::Error>((player,snapshot,track))
        }).await.map_err(|_|anyhow!("Browser selection timed out")).and_then(|v|v);
        let mut browser=self.browser.lock().await;
        if browser.generation!=generation {
            return Err(anyhow!("Browser selection superseded by a newer request"));
        }
        browser.selecting=false;
        match result {
            Ok((player,mut snapshot,track))=>{
                snapshot["selection_id"]=json!(browser.selection_id);
                browser.player=Some(player);
                self.publish_browser_track(track);
                Ok(snapshot)
            }
            Err(error)=>{
                browser.player=None;
                if let Ok(mut backend)=self.backend.write(){*backend=BackendStatus::Failed(error.to_string());}
                Err(error)
            }
        }
    }

    async fn clear_browser_for_selection(&self,expected:&str)->Result<()>{
        let mut browser=self.browser.try_lock().map_err(|_|anyhow!("Browser session busy; retry explicitly"))?;
        if browser.selection_id.as_deref()!=Some(expected)||browser.player.is_none(){
            return Err(anyhow!("Browser selection changed; refresh and retry explicitly"));
        }
        browser.next_generation();browser.player=None;browser.selecting=false;
        if let Ok(mut backend)=self.backend.write(){*backend=BackendStatus::Disconnected;}
        self.reset_browser_track();Ok(())
    }

    async fn clear_browser(&self) {
        let mut browser=self.browser.lock().await;
        browser.next_generation();
        browser.player=None;
        browser.selecting=false;
        if let Ok(mut backend)=self.backend.write(){*backend=BackendStatus::Disconnected;}
        self.reset_browser_track();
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
            match method {
                "event.track_state" => { self.track_events.send_replace(Some(line)); }
                "event.fft" => { self.fft_events.send_replace(Some(line)); }
                _ => { let _ = self.events_tx.send(line); }
            }
        }
    }

    fn clear_live_snapshots(&self) {
        self.fft_events.send_replace(None);
        self.broadcast_event("event.track_state", json!(LiveTrackState {
            status: "Stopped".into(), ..Default::default()
        }));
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
        self.state.shutdown.send_replace(true);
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

    fn set_position(&self, _track_id: zbus::zvariant::ObjectPath<'_>, position_us: i64) {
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
                let safe_id: String = s
                    .id
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                let path_str = format!(
                    "/org/applemusic/track/{}",
                    if safe_id.is_empty() { "0" } else { &safe_id }
                );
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
        true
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
    if state.mode != BackendMode::Provider { return; }
    let (read_half, mut write_half) = stream.into_split();
    let (tx, mut rx) = mpsc::channel::<String>(worker_connection::MAX_OUTGOING);
    let worker_conn = Arc::new(WorkerConnection::new(tx));

    {
        let mut slot = state.worker.lock().await;
        // One authoritative worker. A reconnect racing an old socket EOF
        // retries instead of allowing two readers to mutate shared state.
        if slot.is_some() {
            return;
        }
        *slot = Some(worker_conn.clone());
        if let Ok(mut backend) = state.backend.write() { *backend = BackendStatus::Initializing; }
        if let Ok(mut authorized) = state.authorized.write() { *authorized = false; }
        if let Ok(mut storefront) = state.storefront.write() { storefront.clear(); }
        if let Ok(mut version) = state.widevine_version.write() { version.clear(); }
        state.broadcast_event("event.worker_status", json!({ "connected": true }));
    }

    let mut closed = worker_conn.subscribe_closed();
    let writer_conn = worker_conn.clone();
    let writer = tokio::spawn(async move {
        while let Some(mut line) = rx.recv().await {
            line.push('\n');
            let write = async {
                write_half.write_all(line.as_bytes()).await?;
                write_half.flush().await
            };
            if !matches!(tokio::time::timeout(std::time::Duration::from_secs(2),write).await,Ok(Ok(()))) {
                // A partially written frame cannot be retried safely.
                // Retire the stalled worker, fail all waiters, and let a
                // fresh connection re-establish backend readiness.
                writer_conn.close();
                break;
            }
        }
    });

    let mut lines = BufReader::new(read_half);
    loop {
        if *closed.borrow() {
            break;
        }
        let line = tokio::select! {
            biased;
            _ = closed.changed() => break,
            line = framing::read_frame(&mut lines, framing::WORKER_FRAME_LIMIT) => match line {
                Ok(Some(line)) => line,
                _ => break,
            }
        };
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
                    worker_conn.complete(id_num, resp);
                }
            }
            continue;
        }

        // Otherwise it's a Notification from the worker
        if let Some(method) = val.get("method").and_then(|m| m.as_str()) {
            let params = val.get("params").cloned().unwrap_or(Value::Null);
            match method {
                "event.backend_state" => {
                    let next = match params.get("state").and_then(|v| v.as_str()) {
                        Some("initializing") => Some(BackendStatus::Initializing),
                        Some("failed") => Some(BackendStatus::Failed(
                            params.get("reason").and_then(|v| v.as_str())
                                .unwrap_or("Playback backend failed").chars().take(300).collect()
                        )),
                        _ => None,
                    };
                    if let Some(next) = next {
                        if let Ok(mut backend) = state.backend.write() { *backend = next; }
                        if let Ok(mut authorized) = state.authorized.write() { *authorized = false; }
                        if let Ok(mut track) = state.track.write() {
                            *track = LiveTrackState { status: "Stopped".into(), ..Default::default() };
                        }
                        state.clear_live_snapshots();
                        emit_mpris_changes(&state).await;
                        state.broadcast_event("event.backend_state", params);
                    }
                }
                "event.ready" => {
                    if let Ok(mut backend) = state.backend.write() { *backend = BackendStatus::Ready; }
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

    worker_conn.close();
    writer.abort();
    {
        let mut slot = state.worker.lock().await;
        if slot.as_ref().map(|w| Arc::ptr_eq(w, &worker_conn)).unwrap_or(false) {
            *slot = None;
            if let Ok(mut backend) = state.backend.write() { *backend = BackendStatus::Disconnected; }
            if let Ok(mut authorized) = state.authorized.write() { *authorized = false; }
            if let Ok(mut storefront) = state.storefront.write() { storefront.clear(); }
            if let Ok(mut version) = state.widevine_version.write() { version.clear(); }
            if let Ok(mut track) = state.track.write() {
                *track = LiveTrackState { status: "Stopped".into(), ..Default::default() };
            }
            state.clear_live_snapshots();
            // Publish under the same slot lock so a newer connection's
            // "connected" signal cannot be preceded by a stale disconnect.
            state.broadcast_event("event.worker_status", json!({ "connected": false }));
        }
    }
}

async fn handle_client_stream(stream: UnixStream, state: Arc<DaemonState>) {
    let (read_half, mut write_half) = stream.into_split();
    const CLIENT_QUEUE: usize = 32;
    const WRITE_GRACE: std::time::Duration = std::time::Duration::from_secs(2);
    let (tx, mut rx) = mpsc::channel::<String>(CLIENT_QUEUE);
    let (track_tx, mut track_rx) = watch::channel::<Option<String>>(None);
    let (fft_tx, mut fft_rx) = watch::channel::<Option<String>>(None);
    let (client_closed, mut closed_rx) = watch::channel(false);
    let writer_closed = client_closed.clone();

    let mut writer = tokio::spawn(async move {
        loop {
            let item = tokio::select! {
                biased;
                control = rx.recv() => match control { Some(line) => Some(line), None => break },
                changed = track_rx.changed() => {
                    if changed.is_err() { break }
                    track_rx.borrow_and_update().clone()
                }
                changed = fft_rx.changed() => {
                    if changed.is_err() { break }
                    fft_rx.borrow_and_update().clone()
                }
            };
            let Some(mut line) = item else { continue };
            line.push('\n');
            let write = async {
                write_half.write_all(line.as_bytes()).await?;
                write_half.flush().await
            };
            if !matches!(tokio::time::timeout(WRITE_GRACE, write).await, Ok(Ok(()))) {
                break;
            }
        }
        writer_closed.send_replace(true);
    });

    let mut sub_task: Option<tokio::task::JoinHandle<()>> = None;
    let mut lines = BufReader::new(read_half);
    let mut clean_eof = false;

    loop {
        if *closed_rx.borrow() { break; }
        let line = tokio::select! {
            biased;
            _ = closed_rx.changed() => break,
            value = framing::read_frame(&mut lines, framing::CLIENT_FRAME_LIMIT) => match value {
                Ok(Some(line)) => line,
                Ok(None) => { clean_eof = true; break; }
                Err(_) => break,
            }
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let req: RpcRequest = match serde_json::from_str(trimmed) {
            Ok(r) => r,
            Err(e) => {
                let err = RpcResponse::err(Value::Null, -32700, format!("Parse error: {e}"));
                if let Ok(s) = serde_json::to_string(&err) {
                    if tx.send_timeout(s, WRITE_GRACE).await.is_err() { break; }
                }
                continue;
            }
        };

        let id = req.id.clone().unwrap_or(Value::Null);
        let response = match req.method.as_str() {
            "browser.list" if state.mode == BackendMode::Browser => {
                match tokio::time::timeout(std::time::Duration::from_secs(4), browser_backend::list_browsers()).await {
                    Ok(Ok(names)) => RpcResponse::ok(id, json!({"browsers":names})),
                    Ok(Err(e)) => RpcResponse::err(id,-32000,e.to_string()),
                    Err(_) => RpcResponse::err(id,-32000,"Browser discovery timed out"),
                }
            }
            "browser.select" if state.mode == BackendMode::Browser => {
                let name = req.params.get("name").and_then(Value::as_str).unwrap_or("");
                let confirmed = req.params.get("confirmed").and_then(Value::as_bool).unwrap_or(false);
                match BrowserPlayer::validate_selection(name,confirmed) {
                    Err(e)=>RpcResponse::err(id,-32602,e.to_string()),
                    Ok(())=>match state.select_browser_with(async {
                        let player=BrowserPlayer::select(name,confirmed).await?;
                        Ok(Arc::new(player) as Arc<dyn BrowserControl>)
                    }).await {
                        Ok(snapshot)=>RpcResponse::ok(id,snapshot),
                        Err(e)=>RpcResponse::err(id,-32000,e.to_string()),
                    }
                }
            }
            "lumen.describe" if state.mode==BackendMode::Browser=>{
                RpcResponse::ok(id,am_core::frontend::describe_browser(framing::CLIENT_FRAME_LIMIT))
            }
            "lumen.status" if state.mode==BackendMode::Browser=>{
                let browser=state.browser_status().await;
                RpcResponse::ok(id,json!(am_core::frontend::FrontendSnapshot::from_browser_status(&browser)))
            }
            "lumen.control" if state.mode==BackendMode::Browser=>{
                let selected=req.params.get("selection_id").and_then(Value::as_str).filter(|s|s.len()==32);
                let method=req.params.get("method").and_then(Value::as_str).filter(|m|matches!(*m,
                    "playback.play"|"playback.pause"|"playback.toggle"|"playback.stop"|"playback.next"|"playback.previous"|"playback.seek"|"playback.set_volume"));
                match (selected,method,req.params.get("params").filter(|v|v.is_object())){
                    (Some(selected),Some(method),Some(params))=>{
                        if method=="playback.seek"&&params.get("expected_track_id").and_then(Value::as_str).filter(|s|!s.is_empty()).is_none(){
                            RpcResponse::err(id,-32602,"Seek requires the observed track ID")
                        }else{
                            match state.call_worker_for_selection(method,params.clone(),Some(selected)).await{
                                Ok(result)=>RpcResponse::ok(id,result),Err(e)=>RpcResponse::err(id,-32000,e.to_string())
                            }
                        }
                    }
                    _=>RpcResponse::err(id,-32602,"Guarded control requires a selection ID, supported method and parameter object")
                }
            }
            "lumen.clear" if state.mode==BackendMode::Browser=>{
                match req.params.get("selection_id").and_then(Value::as_str).filter(|s|s.len()==32){
                    Some(selected)=>match state.clear_browser_for_selection(selected).await{
                        Ok(())=>RpcResponse::ok(id,json!({"selected":null})),Err(e)=>RpcResponse::err(id,-32000,e.to_string())
                    },
                    None=>RpcResponse::err(id,-32602,"Guarded clear requires a selection ID")
                }
            }
            "lumen.describe"|"lumen.status"|"lumen.control"|"lumen.clear"=>{
                RpcResponse::err(id,-32000,"Lumen frontend v1 requires the default official-browser backend")
            }
            "browser.status" if state.mode == BackendMode::Browser => {
                RpcResponse::ok(id,state.browser_status().await)
            }
            "browser.clear" if state.mode == BackendMode::Browser => {
                state.clear_browser().await;
                RpcResponse::ok(id,json!({"selected":null}))
            }
            "daemon.status" => {
                let browser = if state.mode == BackendMode::Browser { state.browser_status().await } else { Value::Null };
                let track = state.track.read().map(|t| t.clone()).unwrap_or_default();
                let authorized = state.authorized.read().map(|a| *a).unwrap_or(false);
                let storefront = state.storefront.read().map(|s| s.clone()).unwrap_or_default();
                let widevine = state.widevine_version.read().map(|w| w.clone()).unwrap_or_default();
                let worker_connected = state.is_worker_connected().await;
                let backend = state.backend.read().map(|b| b.clone()).unwrap_or_default();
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
                        "backend_mode": state.mode.label(),
                        "browser": browser,
                        "backend_status": backend.label(),
                        "backend_error": backend.error(),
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
                    let mut live_track = state.track_events.subscribe();
                    let mut live_fft = state.fft_events.subscribe();
                    let out_tx = tx.clone();
                    let out_track = track_tx.clone();
                    let out_fft = fft_tx.clone();
                    let sub_closed = client_closed.clone();
                    sub_task = Some(tokio::spawn(async move {
                        out_track.send_replace(live_track.borrow_and_update().clone());
                        out_fft.send_replace(live_fft.borrow_and_update().clone());
                        loop {
                            tokio::select! {
                                biased;
                                event = b_rx.recv() => {
                                    match event {
                                        Ok(line) => {
                                            if out_tx.send_timeout(line, WRITE_GRACE).await.is_err() { break; }
                                        }
                                        // Controls must never disappear silently. Close
                                        // the lagged stream so the client resubscribes.
                                        Err(_) => break,
                                    }
                                },
                                changed = live_track.changed() => {
                                    if changed.is_err() { break; }
                                    out_track.send_replace(live_track.borrow_and_update().clone());
                                },
                                changed = live_fft.changed() => {
                                    if changed.is_err() { break; }
                                    out_fft.send_replace(live_fft.borrow_and_update().clone());
                                },
                            }
                        }
                        sub_closed.send_replace(true);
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
            "lumen.history" if state.mode==BackendMode::Browser=>{
                let limit=req.params.get("limit").and_then(Value::as_u64).unwrap_or(10).min(100)as usize;
                let history=state.history.clone();
                let result=tokio::task::spawn_blocking(move||{
                    let guard=history.blocking_lock();guard.as_ref().ok_or_else(||anyhow!("Local SQLite history unavailable"))?.browser_recent(limit)
                }).await;
                match result{Ok(Ok(v))=>RpcResponse::ok(id,v),Ok(Err(e))=>RpcResponse::err(id,-32000,e.to_string()),Err(_)=>RpcResponse::err(id,-32000,"Local history read failed")}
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
                if tx.send_timeout(s, WRITE_GRACE).await.is_err() { break; }
            }
        }
    }

    if let Some(handle) = sub_task {
        handle.abort();
        let _ = handle.await;
    }
    // A peer may half-close its request stream but still expect replies.
    // Stop producers first, close the queues, and drain already accepted
    // control messages. Malformed input, failed writes and a stalled peer
    // still terminate promptly with an overall bounded drain time.
    drop(tx);
    drop(track_tx);
    drop(fft_tx);
    if clean_eof && !*closed_rx.borrow() {
        if tokio::time::timeout(WRITE_GRACE, &mut writer).await.is_err() {
            writer.abort();
            let _ = writer.await;
        }
    } else {
        writer.abort();
        let _ = writer.await;
    }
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

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--diagnostic-no-session") {
        let state = DaemonState::from_parts(AppConfig::default(), ThemeManager::default(), None, BackendMode::Browser);
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        println!("{}", serde_json::to_string_pretty(&diagnostic::report())?);
        drop(state);
        return Ok(());
    }
    let explicit = args.iter().find_map(|a| a.strip_prefix("--backend="));
    let legacy_worker = args.iter().any(|a| a == "--spawn-worker")
        || std::env::var("AMFL_SPAWN_WORKER").ok().as_deref() == Some("1");
    let mode = match explicit {
        Some("browser") => BackendMode::Browser,
        Some("musickit") => BackendMode::Provider,
        Some(_) => return Err(anyhow!("Use --backend=browser or --backend=musickit")),
        None if legacy_worker => BackendMode::Provider,
        None => BackendMode::Browser,
    };
    let spawn_worker = mode == BackendMode::Provider;

    let rdir = runtime_dir();
    let _instance = InstanceLock::acquire(&rdir)?;
    let worker_sock = worker_socket_path();
    let daemon_sock = daemon_socket_path();
    let (worker_listener, _worker_lease) = if mode == BackendMode::Provider {
        let (listener, lease) = SocketLease::bind(&worker_sock)?;
        (Some(UnixListener::from_std(listener)?), Some(lease))
    } else { (None,None) };
    let (daemon_listener, _daemon_lease) = SocketLease::bind(&daemon_sock)?;
    let daemon_listener = UnixListener::from_std(daemon_listener)?;

    let state = DaemonState::new(mode);
    let mut shutdown = state.shutdown.subscribe();
    let mut sigterm = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;

    // Browser mode already has a browser-owned MPRIS player. Do not
    // register a second media player with stale or duplicate controls.
    if mode == BackendMode::Provider {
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

    }
    // Worker socket accept loop (not allocated in official browser mode).
    let w_state = state.clone();
    let worker_accept = worker_listener.map(|worker_listener| tokio::spawn(async move {
        loop {
            match worker_listener.accept().await {
                Ok((stream, _)) => {
                    tokio::spawn(handle_worker_stream(stream, w_state.clone()));
                }
                Err(_) => tokio::time::sleep(std::time::Duration::from_millis(200)).await,
            }
        }
    }));

    // Client socket accept loop
    let c_state = state.clone();
    let client_slots = Arc::new(tokio::sync::Semaphore::new(16));
    let client_accept = tokio::spawn(async move {
        loop {
            match daemon_listener.accept().await {
                Ok((stream, _)) => {
                    if let Ok(permit) = client_slots.clone().try_acquire_owned() {
                        let state = c_state.clone();
                        tokio::spawn(async move {
                            let _permit = permit;
                            handle_client_stream(stream,state).await;
                        });
                    }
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

    eprintln!("[apple-music-daemon] RPC ready; backend={}.\n  daemon.sock: {}",
        mode.label(), daemon_sock.display());
    if mode == BackendMode::Browser {
        eprintln!("Open Apple Music in your browser and explicitly select its MPRIS player.");
    }

    tokio::select! {
        result = tokio::signal::ctrl_c() => result?,
        _ = sigterm.recv() => {},
        _ = shutdown.wait_for(|requested| *requested) => {},
    }

    if let Some(worker_accept) = worker_accept {
        worker_accept.abort();
        let _ = worker_accept.await;
    }
    client_accept.abort();
    let _ = client_accept.await;

    let worker = state.worker.lock().await.clone();
    if let Some(ref conn) = worker {
        conn.notify("worker.shutdown", json!({}));
    }
    if let Some(ref mut child) = worker_child {
        // Give an owned worker a bounded grace period, then terminate/reap.
        if let Err(e) = shutdown::reap_owned_child(child, std::time::Duration::from_secs(2)).await {
            eprintln!("[apple-music-daemon] Worker shutdown failed: {e}");
        }
    } else if let Some(ref conn) = worker {
        let mut closed = conn.subscribe_closed();
        let _ = tokio::time::timeout(std::time::Duration::from_secs(2), closed.wait_for(|value| *value)).await;
    }
    if let Some(conn) = worker { conn.close(); }
    // Owned socket leases clean up only matching inodes; the instance lock
    // remains held until both leases have been dropped.
    Ok(())
}


#[cfg(test)]
mod stream_tests {
    use super::*;
    use tokio::io::Lines;
    use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
    use std::time::Duration;

    fn state() -> Arc<DaemonState> {
        // Real stream handlers with no filesystem config, D-Bus, account,
        // playback, history database or network dependencies.
        DaemonState::from_parts(AppConfig::default(), ThemeManager::default(), None, BackendMode::Provider)
    }

    struct Peer {
        lines: Lines<BufReader<OwnedReadHalf>>,
        write: OwnedWriteHalf,
    }
    impl Peer {
        fn new(stream: UnixStream) -> Self {
            let (read, write) = stream.into_split();
            Self { lines: BufReader::new(read).lines(), write }
        }
        async fn send(&mut self, value: Value) {
            self.write.write_all(format!("{value}\n").as_bytes()).await.unwrap();
        }
        async fn next(&mut self) -> Value {
            let line = tokio::time::timeout(Duration::from_secs(2), self.lines.next_line())
                .await.expect("timely synthetic IPC").unwrap().expect("message");
            serde_json::from_str(&line).unwrap()
        }
        async fn response(&mut self, id: u64) -> Value {
            loop {
                let value = self.next().await;
                if value.get("id").and_then(Value::as_u64) == Some(id) && value.get("method").is_none() {
                    return value;
                }
            }
        }
        async fn method(&mut self, name: &str) -> Value {
            loop {
                let value = self.next().await;
                if value.get("method").and_then(Value::as_str) == Some(name) { return value; }
            }
        }
    }

    async fn wait_phase(state: &DaemonState, phase: &str) {
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if state.backend.read().unwrap().label() == phase { break; }
                tokio::task::yield_now().await;
            }
        }).await.expect("backend phase transition");
    }

    #[tokio::test]
    async fn real_anonymous_unix_streams_readiness_and_disconnect() {
        let state = state();
        let (daemon_worker, worker_peer) = UnixStream::pair().unwrap();
        let (daemon_client, client_peer) = UnixStream::pair().unwrap();
        let handler = tokio::spawn(handle_worker_stream(daemon_worker, state.clone()));
        let client_handler = tokio::spawn(handle_client_stream(daemon_client, state.clone()));
        let mut worker = Peer::new(worker_peer);
        let mut client = Peer::new(client_peer);
        wait_phase(&state, "initializing").await;
        client.send(json!({"jsonrpc":"2.0","id":1,"method":"daemon.status"})).await;
        let status = client.response(1).await;
        assert_eq!(status["result"]["worker_connected"], true);
        assert_eq!(status["result"]["backend_status"], "initializing");
        client.send(json!({"jsonrpc":"2.0","id":2,"method":"playback.toggle"})).await;
        assert!(client.response(2).await.get("error").is_some());
        worker.send(json!({"jsonrpc":"2.0","method":"event.ready","params":{"authorized":true,"storefront":"in"}})).await;
        wait_phase(&state, "ready").await;
        client.send(json!({"jsonrpc":"2.0","id":3,"method":"playback.toggle"})).await;
        let req = worker.method("playback.toggle").await;
        worker.send(json!({"jsonrpc":"2.0","id":req["id"],"result":{"status":"Playing"}})).await;
        assert_eq!(client.response(3).await["result"]["status"], "Playing");

        client.send(json!({"jsonrpc":"2.0","id":4,"method":"playback.toggle"})).await;
        let _ = worker.method("playback.toggle").await;
        drop(worker);
        tokio::time::timeout(Duration::from_secs(2), handler).await.unwrap().unwrap();
        assert!(client.response(4).await.get("error").is_some());
        client.send(json!({"jsonrpc":"2.0","id":5,"method":"daemon.status"})).await;
        let status = client.response(5).await;
        assert_eq!(status["result"]["worker_connected"], false);
        assert_eq!(status["result"]["backend_status"], "disconnected");
        assert_eq!(status["result"]["authorized"], false);
        drop(client);
        tokio::time::timeout(Duration::from_secs(2), client_handler).await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn second_worker_is_rejected_without_retiring_first() {
        let state = state();
        let (a, peer_a) = UnixStream::pair().unwrap();
        let first = tokio::spawn(handle_worker_stream(a, state.clone()));
        let mut peer_a = Peer::new(peer_a);
        wait_phase(&state, "initializing").await;
        let (b, peer_b) = UnixStream::pair().unwrap();
        let second = tokio::spawn(handle_worker_stream(b, state.clone()));
        tokio::time::timeout(Duration::from_secs(2), second).await.unwrap().unwrap();
        drop(peer_b);
        assert!(state.is_worker_connected().await);
        peer_a.send(json!({"jsonrpc":"2.0","method":"event.backend_state","params":{"state":"failed","reason":"missing token"}})).await;
        wait_phase(&state, "failed").await;
        assert!(state.call_worker("playback.toggle", json!({})).await.unwrap_err().to_string().contains("missing token"));
        drop(peer_a);
        tokio::time::timeout(Duration::from_secs(2), first).await.unwrap().unwrap();
        assert!(!state.is_worker_connected().await);
    }
    #[tokio::test]
    async fn subscriber_receives_latest_snapshots_after_large_flood_and_controls() {
        let state = state();
        // The latest snapshots occupy two slots, not 20,000 FIFO events.
        for i in 0..10000 {
            state.broadcast_event("event.track_state", json!({"position_secs":i}));
            state.broadcast_event("event.fft", json!({"bars":[i]}));
        }
        let (daemon, client) = UnixStream::pair().unwrap();
        let handler = tokio::spawn(handle_client_stream(daemon, state.clone()));
        let mut peer = Peer::new(client);
        peer.send(json!({"jsonrpc":"2.0","id":1,"method":"events.subscribe"})).await;
        let mut got_ack = false;
        let mut got_track = false;
        let mut got_fft = false;
        for _ in 0..3 {
            let msg = peer.next().await;
            match msg.get("method").and_then(Value::as_str) {
                Some("event.track_state") => {
                    assert_eq!(msg["params"]["position_secs"], 9999);
                    got_track = true;
                }
                Some("event.fft") => {
                    assert_eq!(msg["params"]["bars"][0], 9999);
                    got_fft = true;
                }
                _ => { assert_eq!(msg["result"]["subscribed"], true); got_ack = true; }
            }
        }
        assert!(got_ack && got_track && got_fft);
        state.broadcast_event("event.raise_ui", json!({}));
        assert_eq!(peer.method("event.raise_ui").await["method"], "event.raise_ui");
        drop(peer);
        tokio::time::timeout(Duration::from_secs(2), handler).await.unwrap().unwrap();
    }

    struct MockBrowser {
        actions: std::sync::Mutex<Vec<String>>,
    }
    impl BrowserControl for MockBrowser {
        fn status(&self) -> browser_backend::BrowserFuture<'_> {
            Box::pin(async {
                Ok(json!({"backend":"official_browser","selected":"org.mpris.MediaPlayer2.firefox.test",
                    "source_confirmed":true,"source_other":false,"can_control":true,"authorization":"browser_managed",
                    "capabilities":{"play":true,"pause":true,"toggle":true,"stop":true,"next":true,"previous":false,"seek":false,"volume":true},
                    "track":LiveTrackState { title:"Synthetic fixture".into(),status:"Paused".into(),..Default::default() }}))
            })
        }
        fn command<'a>(&'a self, method: &'a str, _params: Value) -> browser_backend::BrowserFuture<'a> {
            Box::pin(async move {
                self.actions.lock().unwrap().push(method.to_owned());
                Ok(json!({"ok":true,"backend":"official_browser","source_confirmed":true}))
            })
        }
    }

    #[tokio::test]
    async fn browser_mode_routes_only_supported_controls_and_never_admits_worker() {
        let state = DaemonState::from_parts(AppConfig::default(),ThemeManager::default(),None,BackendMode::Browser);
        let (daemon, client) = UnixStream::pair().unwrap();
        let client_handler = tokio::spawn(handle_client_stream(daemon,state.clone()));
        let mut client = Peer::new(client);
        client.send(json!({"jsonrpc":"2.0","id":1,"method":"daemon.status"})).await;
        let status=client.response(1).await;
        assert_eq!(status["result"]["backend_mode"],"official_browser");
        assert_eq!(status["result"]["worker_connected"],false);
        client.send(json!({"jsonrpc":"2.0","id":2,"method":"playback.play"})).await;
        assert!(client.response(2).await.get("error").is_some());
        let mock=Arc::new(MockBrowser{actions:std::sync::Mutex::new(Vec::new())});
        state.browser.lock().await.player = Some(mock.clone());
        client.send(json!({"jsonrpc":"2.0","id":3,"method":"daemon.status"})).await;
        let status=client.response(3).await;
        assert_eq!(status["result"]["backend_status"],"ready");
        assert_eq!(status["result"]["track"]["title"],"Synthetic fixture");
        client.send(json!({"jsonrpc":"2.0","id":4,"method":"playback.toggle"})).await;
        assert_eq!(client.response(4).await["result"]["backend"],"official_browser");
        client.send(json!({"jsonrpc":"2.0","id":5,"method":"api.library"})).await;
        assert!(client.response(5).await.get("error").is_some());
        assert_eq!(*mock.actions.lock().unwrap(),vec!["playback.toggle"]);
        let (rogue, peer) = UnixStream::pair().unwrap();
        handle_worker_stream(rogue,state.clone()).await;
        drop(peer);
        assert!(!state.is_worker_connected().await);
        client.send(json!({"jsonrpc":"2.0","id":6,"method":"browser.clear"})).await;
        assert_eq!(client.response(6).await["result"]["selected"],Value::Null);
        client.send(json!({"jsonrpc":"2.0","id":7,"method":"playback.play"})).await;
        assert!(client.response(7).await.get("error").is_some());
        assert_eq!(*mock.actions.lock().unwrap(),vec!["playback.toggle"]);
        drop(client);
        tokio::time::timeout(Duration::from_secs(2),client_handler).await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn delayed_selection_never_overwrites_clear_or_new_selection() {
        for replace in [false, true] {
            let state = DaemonState::from_parts(AppConfig::default(),ThemeManager::default(),None,BackendMode::Browser);
            let (begun, started) = tokio::sync::oneshot::channel::<()>();
            let (resume, wait) = tokio::sync::oneshot::channel::<()>();
            let slow = state.clone();
            let slow_player = Arc::new(MockBrowser{actions:std::sync::Mutex::new(Vec::new())});
            let old = slow_player.clone();
            let task = tokio::spawn(async move {
                slow.select_browser_with(async {
                    begun.send(()).unwrap();
                    wait.await.unwrap();
                    Ok(old as Arc<dyn BrowserControl>)
                }).await
            });
            started.await.unwrap();
            state.clear_browser().await;
            let fresh = Arc::new(MockBrowser{actions:std::sync::Mutex::new(Vec::new())});
            if replace {
                let new = fresh.clone();
                state.select_browser_with(async { Ok(new as Arc<dyn BrowserControl>) }).await.unwrap();
            }
            resume.send(()).unwrap();
            assert!(task.await.unwrap().unwrap_err().to_string().contains("superseded"));
            let result = state.call_worker("playback.toggle",json!({})).await;
            assert_eq!(result.is_ok(),replace);
            assert!(slow_player.actions.lock().unwrap().is_empty());
            assert_eq!(fresh.actions.lock().unwrap().len(),usize::from(replace));
        }
    }

    #[tokio::test]
    async fn oversized_client_frame_closes_only_its_connection() {
        let state = DaemonState::from_parts(AppConfig::default(),ThemeManager::default(),None,BackendMode::Browser);
        let (daemon, mut client) = UnixStream::pair().unwrap();
        let handler = tokio::spawn(handle_client_stream(daemon,state.clone()));
        let payload = vec![b'x'; framing::CLIENT_FRAME_LIMIT+1];
        let _ = client.write_all(&payload).await;
        tokio::time::timeout(Duration::from_secs(2),handler).await.unwrap().unwrap();
        let (daemon, client) = UnixStream::pair().unwrap();
        let handler = tokio::spawn(handle_client_stream(daemon,state));
        let mut fresh = Peer::new(client);
        fresh.send(json!({"jsonrpc":"2.0","id":1,"method":"daemon.status"})).await;
        assert_eq!(fresh.response(1).await["result"]["backend_mode"],"official_browser");
        drop(fresh);
        tokio::time::timeout(Duration::from_secs(2),handler).await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn busy_browser_rpc_does_not_enqueue_a_late_control_or_reset_status() {
        let state=DaemonState::from_parts(AppConfig::default(),ThemeManager::default(),None,BackendMode::Browser);
        let mock=Arc::new(MockBrowser{actions:std::sync::Mutex::new(Vec::new())});
        state.browser.lock().await.player=Some(mock.clone());
        assert_eq!(state.browser_status().await["track"]["title"],"Synthetic fixture");
        let busy_guard=state.browser.lock().await;
        let (daemon,peer)=UnixStream::pair().unwrap();
        let handler=tokio::spawn(handle_client_stream(daemon,state.clone()));
        let mut peer=Peer::new(peer);
        peer.send(json!({"jsonrpc":"2.0","id":1,"method":"playback.next"})).await;
        let result=tokio::time::timeout(Duration::from_millis(200),peer.response(1)).await
            .expect("A contended control must fail promptly instead of queueing behind browser I/O");
        assert!(result["error"]["message"].as_str().unwrap().contains("busy"));
        peer.send(json!({"jsonrpc":"2.0","id":2,"method":"browser.status"})).await;
        let status=tokio::time::timeout(Duration::from_millis(200),peer.response(2)).await
            .expect("A contended status must remain responsive");
        assert_eq!(status["result"]["busy"],true);
        assert_eq!(state.track.read().unwrap().title,"Synthetic fixture");
        assert_eq!(state.backend.read().unwrap().label(),"ready");
        drop(busy_guard);
        assert!(mock.actions.lock().unwrap().is_empty());
        peer.send(json!({"jsonrpc":"2.0","id":3,"method":"playback.next"})).await;
        assert_eq!(peer.response(3).await["result"]["ok"],true);
        assert_eq!(*mock.actions.lock().unwrap(),vec!["playback.next"]);
        drop(peer);
        tokio::time::timeout(Duration::from_secs(2),handler).await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn client_half_close_drains_all_queued_response_frames() {
        let state=DaemonState::from_parts(AppConfig::default(),ThemeManager::default(),None,BackendMode::Browser);
        for _ in 0..50 {
            let (daemon,client)=UnixStream::pair().unwrap();
            let handler=tokio::spawn(handle_client_stream(daemon,state.clone()));
            let mut peer=Peer::new(client);
            for id in 1..=3 {
                peer.send(json!({"jsonrpc":"2.0","id":id,"method":"browser.status"})).await;
            }
            peer.write.shutdown().await.unwrap();
            for id in 1..=3 {
                let result=peer.response(id).await;
                assert_eq!(result["result"]["backend"],"official_browser");
            }
            assert!(tokio::time::timeout(Duration::from_secs(2),peer.lines.next_line()).await.unwrap().unwrap().is_none());
            tokio::time::timeout(Duration::from_secs(2),handler).await.unwrap().unwrap();
        }
    }

    #[tokio::test]
    async fn stalled_optional_worker_write_retires_connection_and_fails_pending_rpc() {
        let state=state();
        let (daemon,peer)=UnixStream::pair().unwrap();
        let handler=tokio::spawn(handle_worker_stream(daemon,state.clone()));
        let mut peer=Peer::new(peer);
        wait_phase(&state,"initializing").await;
        peer.send(json!({"jsonrpc":"2.0","method":"event.ready","params":{"authorized":true,"storefront":"in"}})).await;
        wait_phase(&state,"ready").await;
        let conn=state.worker.lock().await.clone().unwrap();
        let mut closed=conn.subscribe_closed();
        // Peer remains connected but never reads the daemon's outgoing data.
        // This synthetic payload exceeds a Unix socket's ordinary send buffer.
        let pending=tokio::spawn(async move {conn.call("test.fixture",json!({"data":"x".repeat(1024*1024)})).await});
        tokio::time::timeout(Duration::from_secs(3),closed.wait_for(|v|*v)).await
            .expect("a stalled write must close its worker within the grace window").unwrap();
        assert!(pending.await.unwrap().is_err());
        wait_phase(&state,"disconnected").await;
        assert!(!state.is_worker_connected().await);
        drop(peer);
        tokio::time::timeout(Duration::from_secs(2),handler).await.unwrap().unwrap();
    }

    struct InvalidBrowser {
        mode: &'static str,
    }
    impl BrowserControl for InvalidBrowser {
        fn status(&self) -> browser_backend::BrowserFuture<'_> {
            Box::pin(async move {
                match self.mode {
                    "error" => Err(anyhow!("Synthetic status query failed")),
                    "other" => Ok(json!({"source_other":true,"can_control":false,"track":null})),
                    "uncontrollable" => Ok(json!({"source_other":false,"can_control":false,"track":LiveTrackState::default()})),
                    _ => Ok(json!({"source_other":false,"can_control":true,"track":"malformed"})),
                }
            })
        }
        fn command<'a>(&'a self,_:&'a str,_:Value)->browser_backend::BrowserFuture<'a>{
            Box::pin(async {panic!("invalid browser must never receive commands")})
        }
    }
    #[tokio::test]
    async fn browser_selection_rejects_failed_or_uncontrollable_initial_status() {
        for mode in ["error","other","uncontrollable","malformed"] {
            let state=DaemonState::from_parts(AppConfig::default(),ThemeManager::default(),None,BackendMode::Browser);
            let result=state.select_browser_with(async {Ok(Arc::new(InvalidBrowser{mode}) as Arc<dyn BrowserControl>)}).await;
            assert!(result.is_err(),"{mode} must not be reported as a successful selection");
            assert!(state.browser.lock().await.player.is_none());
            assert!(state.call_worker("playback.next",json!({})).await.is_err());
            assert_eq!(state.backend.read().unwrap().label(),"failed");
        }
    }
    #[tokio::test]
    async fn pending_browser_selection_blocks_controls_to_previous_owner() {
        let state=DaemonState::from_parts(AppConfig::default(),ThemeManager::default(),None,BackendMode::Browser);
        let old=Arc::new(MockBrowser{actions:std::sync::Mutex::new(Vec::new())});
        state.browser.lock().await.player=Some(old.clone());
        let fresh=Arc::new(MockBrowser{actions:std::sync::Mutex::new(Vec::new())});
        let new=fresh.clone();
        let (begun,started)=tokio::sync::oneshot::channel::<()>();
        let (resume,wait)=tokio::sync::oneshot::channel::<()>();
        let st=state.clone();
        let select=tokio::spawn(async move {
            st.select_browser_with(async {
                begun.send(()).unwrap(); wait.await.unwrap();
                Ok(new as Arc<dyn BrowserControl>)
            }).await
        });
        started.await.unwrap();
        assert!(state.call_worker("playback.next",json!({})).await.is_err());
        assert!(old.actions.lock().unwrap().is_empty());
        assert_eq!(state.browser_status().await["selecting"],true);
        resume.send(()).unwrap();
        select.await.unwrap().unwrap();
        state.call_worker("playback.next",json!({})).await.unwrap();
        assert_eq!(*fresh.actions.lock().unwrap(),vec!["playback.next"]);
    }

    struct DelayedStatusBrowser {
        started: Arc<tokio::sync::Notify>,
        resume: Arc<tokio::sync::Notify>,
    }
    impl BrowserControl for DelayedStatusBrowser {
        fn status(&self)->browser_backend::BrowserFuture<'_>{
            Box::pin(async {
                self.started.notify_one();
                self.resume.notified().await;
                Ok(json!({"source_confirmed":true,"source_other":false,"can_control":true,
                    "track":LiveTrackState{title:"Stale track".into(),status:"Playing".into(),..Default::default()}}))
            })
        }
        fn command<'a>(&'a self,_:&'a str,_:Value)->browser_backend::BrowserFuture<'a>{
            Box::pin(async {panic!("stale browser must not receive commands")})
        }
    }
    #[tokio::test]
    async fn browser_clear_does_not_wait_for_stalled_status_and_discards_old_snapshot() {
        let state=DaemonState::from_parts(AppConfig::default(),ThemeManager::default(),None,BackendMode::Browser);
        let started=Arc::new(tokio::sync::Notify::new());
        let resume=Arc::new(tokio::sync::Notify::new());
        state.browser.lock().await.player=Some(Arc::new(DelayedStatusBrowser{started:started.clone(),resume:resume.clone()}));
        let st=state.clone();
        let status=tokio::spawn(async move {st.browser_status().await});
        started.notified().await;
        tokio::time::timeout(Duration::from_millis(200),state.clear_browser()).await
            .expect("clear must not wait for a stalled status RPC");
        resume.notify_one();
        assert_ne!(status.await.unwrap()["track"]["title"],"Stale track");
        assert_eq!(state.backend.read().unwrap().label(),"disconnected");
        assert_eq!(state.track.read().unwrap().title,"");
    }

    struct OwnerLossBrowser {
        lost: std::sync::atomic::AtomicBool,
        statuses: std::sync::atomic::AtomicUsize,
        commands: std::sync::atomic::AtomicUsize,
    }
    impl BrowserControl for OwnerLossBrowser {
        fn status(&self)->browser_backend::BrowserFuture<'_>{
            Box::pin(async {
                use std::sync::atomic::Ordering;
                self.statuses.fetch_add(1,Ordering::SeqCst);
                if self.lost.load(Ordering::SeqCst){
                    return Err(browser_backend::BrowserOwnerLost("Fixture owner changed".into()).into());
                }
                Ok(json!({"source_confirmed":true,"source_other":false,"can_control":true,
                    "track":LiveTrackState{title:"Owner Fixture".into(),status:"Playing".into(),..Default::default()}}))
            })
        }
        fn command<'a>(&'a self,_:&'a str,_:Value)->browser_backend::BrowserFuture<'a>{
            Box::pin(async {
                use std::sync::atomic::Ordering;
                self.commands.fetch_add(1,Ordering::SeqCst);
                if self.lost.load(Ordering::SeqCst){
                    return Err(browser_backend::BrowserOwnerLost("Fixture owner changed".into()).into());
                }
                Ok(json!({"ok":true}))
            })
        }
    }
    #[tokio::test]
    async fn permanent_browser_owner_loss_retires_once_on_status_or_command() {
        use std::sync::atomic::{AtomicBool,AtomicUsize,Ordering};
        for via_command in [false,true]{
            let state=DaemonState::from_parts(AppConfig::default(),ThemeManager::default(),None,BackendMode::Browser);
            let browser=Arc::new(OwnerLossBrowser{lost:AtomicBool::new(false),statuses:AtomicUsize::new(0),commands:AtomicUsize::new(0)});
            let install=browser.clone();
            state.select_browser_with(async {Ok(install as Arc<dyn BrowserControl>)}).await.unwrap();
            let mut events=state.track_events.subscribe();
            events.borrow_and_update();
            browser.lost.store(true,Ordering::SeqCst);
            if via_command {
                assert!(state.call_worker("playback.next",json!({})).await.is_err());
            } else {
                assert!(state.browser_status().await["error"].is_string());
            }
            assert!(state.browser.lock().await.player.is_none());
            assert_eq!(state.backend.read().unwrap().label(),"failed");
            assert_eq!(state.track.read().unwrap().title,"");
            assert!(events.has_changed().unwrap());
            events.borrow_and_update();
            let status_calls=browser.statuses.load(Ordering::SeqCst);
            let command_calls=browser.commands.load(Ordering::SeqCst);
            assert_eq!(state.browser_status().await["selected"],Value::Null);
            assert!(state.call_worker("playback.next",json!({})).await.is_err());
            assert_eq!(browser.statuses.load(Ordering::SeqCst),status_calls);
            assert_eq!(browser.commands.load(Ordering::SeqCst),command_calls);
            assert!(!events.has_changed().unwrap());
        }
    }

    #[tokio::test]
    async fn identical_browser_snapshots_do_not_wake_event_subscribers() {
        let state=DaemonState::from_parts(AppConfig::default(),ThemeManager::default(),None,BackendMode::Browser);
        let player=Arc::new(MockBrowser{actions:std::sync::Mutex::new(Vec::new())});
        state.select_browser_with(async{Ok(player as Arc<dyn BrowserControl>)}).await.unwrap();
        let mut events=state.track_events.subscribe();
        events.borrow_and_update();
        for _ in 0..20{state.browser_status().await;}
        assert!(!events.has_changed().unwrap());
        state.clear_browser().await;
        assert!(events.has_changed().unwrap());
        events.borrow_and_update();
        state.clear_browser().await;
        assert!(!events.has_changed().unwrap());
    }

    #[tokio::test]
    async fn versioned_lumen_frontend_contract_through_real_rpc_stream() {
        let state=DaemonState::from_parts(AppConfig::default(),ThemeManager::default(),None,BackendMode::Browser);
        let (d,c)=UnixStream::pair().unwrap();
        let handler=tokio::spawn(handle_client_stream(d,state.clone()));
        let mut client=Peer::new(c);
        client.send(json!({"jsonrpc":"2.0","id":1,"method":"lumen.describe"})).await;
        let descriptor=client.response(1).await;
        assert_eq!(descriptor["result"]["version"],1);
        assert_eq!(descriptor["result"]["features"]["native_catalog"],false);
        client.send(json!({"jsonrpc":"2.0","id":2,"method":"lumen.status"})).await;
        assert_eq!(client.response(2).await["result"]["phase"],"unselected");
        let fixture=Arc::new(MockBrowser{actions:std::sync::Mutex::new(Vec::new())});
        let install=fixture.clone();
        state.select_browser_with(async{Ok(install as Arc<dyn BrowserControl>)}).await.unwrap();
        client.send(json!({"jsonrpc":"2.0","id":3,"method":"lumen.status"})).await;
        let ready=client.response(3).await;
        assert_eq!(ready["result"]["phase"],"ready");
        assert_eq!(ready["result"]["source"],"apple_page_reported");
        assert_eq!(ready["result"]["track"]["title"],"Synthetic fixture");
        assert_eq!(ready["result"]["capabilities"]["play"],true);
        assert_eq!(ready["result"]["capabilities"]["previous"],false);
        client.send(json!({"jsonrpc":"2.0","id":4,"method":"browser.clear"})).await;
        client.response(4).await;
        client.send(json!({"jsonrpc":"2.0","id":5,"method":"lumen.status"})).await;
        let cleared=client.response(5).await;
        assert_eq!(cleared["result"]["phase"],"unselected");
        assert_eq!(cleared["result"]["track"],Value::Null);
        assert_eq!(cleared["result"]["capabilities"]["play"],false);
        drop(client);
        tokio::time::timeout(Duration::from_secs(2),handler).await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn guarded_lumen_control_rejects_old_selection_even_same_browser_name(){
        let state=DaemonState::from_parts(AppConfig::default(),ThemeManager::default(),None,BackendMode::Browser);
        let (d,c)=UnixStream::pair().unwrap();let handler=tokio::spawn(handle_client_stream(d,state.clone()));
        let mut client=Peer::new(c);
        let first=Arc::new(MockBrowser{actions:std::sync::Mutex::new(Vec::new())});
        let install=first.clone();state.select_browser_with(async{Ok(install as Arc<dyn BrowserControl>)}).await.unwrap();
        client.send(json!({"jsonrpc":"2.0","id":1,"method":"lumen.status"})).await;
        let old=client.response(1).await["result"]["selection_id"].as_str().unwrap().to_owned();
        client.send(json!({"jsonrpc":"2.0","id":2,"method":"lumen.control","params":{"selection_id":old,"method":"playback.toggle","params":{}}})).await;
        assert_eq!(client.response(2).await["result"]["ok"],true);
        let replacement=Arc::new(MockBrowser{actions:std::sync::Mutex::new(Vec::new())});
        let install=replacement.clone();state.select_browser_with(async{Ok(install as Arc<dyn BrowserControl>)}).await.unwrap();
        client.send(json!({"jsonrpc":"2.0","id":3,"method":"lumen.status"})).await;
        let new=client.response(3).await["result"]["selection_id"].as_str().unwrap().to_owned();assert_ne!(old,new);
        client.send(json!({"jsonrpc":"2.0","id":4,"method":"lumen.control","params":{"selection_id":old,"method":"playback.toggle","params":{}}})).await;
        assert!(client.response(4).await.get("error").is_some());
        client.send(json!({"jsonrpc":"2.0","id":5,"method":"lumen.clear","params":{"selection_id":old}})).await;
        assert!(client.response(5).await.get("error").is_some());
        client.send(json!({"jsonrpc":"2.0","id":6,"method":"lumen.control","params":{"selection_id":new,"method":"playback.seek","params":{"position_secs":3}}})).await;
        assert!(client.response(6).await.get("error").is_some());
        assert!(replacement.actions.lock().unwrap().is_empty());
        client.send(json!({"jsonrpc":"2.0","id":7,"method":"lumen.control","params":{"selection_id":new,"method":"playback.toggle","params":{}}})).await;
        assert_eq!(client.response(7).await["result"]["ok"],true);
        assert_eq!(*first.actions.lock().unwrap(),vec!["playback.toggle"]);
        assert_eq!(*replacement.actions.lock().unwrap(),vec!["playback.toggle"]);
        client.send(json!({"jsonrpc":"2.0","id":8,"method":"lumen.clear","params":{"selection_id":new}})).await;
        assert_eq!(client.response(8).await["result"]["selected"],Value::Null);
        drop(client);tokio::time::timeout(Duration::from_secs(2),handler).await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn lumen_history_rpc_reads_only_local_observation_rows(){
        let db=PlayHistoryDb::from_connection(rusqlite::Connection::open_in_memory().unwrap()).unwrap();
        let actual=LiveTrackState{id:"/fixture/history".into(),title:"Observed fixture".into(),artist:"Synthetic artist".into(),..Default::default()};
        db.record_browser_observation(&actual,30.0).unwrap();
        let legacy=LiveTrackState{id:"legacy".into(),title:"Legacy fixture".into(),..Default::default()};
        db.record_play(&legacy).unwrap();
        let state=DaemonState::from_parts(AppConfig::default(),ThemeManager::default(),Some(db),BackendMode::Browser);
        let (d,c)=UnixStream::pair().unwrap();let handler=tokio::spawn(handle_client_stream(d,state));
        let mut client=Peer::new(c);
        client.send(json!({"jsonrpc":"2.0","id":1,"method":"lumen.history","params":{"limit":1000000}})).await;
        let reply=client.response(1).await;
        let rows=reply["result"]["observations"].as_array().unwrap();
        assert_eq!(rows.len(),1);assert_eq!(rows[0]["title"],"Observed fixture");assert_eq!(rows[0]["observed_secs"],30.0);
        drop(client);tokio::time::timeout(Duration::from_secs(2),handler).await.unwrap().unwrap();
    }

}
