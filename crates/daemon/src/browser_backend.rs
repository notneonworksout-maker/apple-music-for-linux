//! No developer-account backend: explicitly selected browser media controls.
//! Apple Music streams only in the provider's official browser page. This
//! adapter uses standard MPRIS, never private browser data or service APIs.
use am_core::ipc::LiveTrackState;
use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use zbus::{Connection, Proxy, fdo::{DBusProxy, PropertiesProxy},
    names::{BusName, InterfaceName}, zvariant::{OwnedValue, OwnedObjectPath}};

const PREFIX: &str = "org.mpris.MediaPlayer2.";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
const PATH: &str = "/org/mpris/MediaPlayer2";
const OWN_NAME: &str = "org.mpris.MediaPlayer2.apple_music_linux";

fn browser_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix(PREFIX) else { return false };
    let first = rest.split('.').next().unwrap_or("").to_ascii_lowercase();
    name != OWN_NAME && matches!(first.as_str(), "firefox" | "chromium" | "chrome" |
        "google-chrome" | "brave" | "zen" | "vivaldi" | "microsoft-edge" |
        "librewolf" | "waterfox" | "floorp" | "firefox-esr")
}

/// No names from arbitrary players and no media metadata until the user chooses one.
pub(crate) async fn list_browsers() -> Result<Vec<String>> {
    let conn = Connection::session().await?;
    let dbus = DBusProxy::new(&conn).await?;
    let mut names = dbus.list_names().await?.into_iter()
        .map(|n| n.to_string()).filter(|n| browser_name(n)).collect::<Vec<_>>();
    names.sort();
    Ok(names)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SourceEvidence {
    ApplePage,
    BrowserSelectionOnly,
    OtherPage,
}

fn source_evidence(url: &str) -> SourceEvidence {
    if url.is_empty() { return SourceEvidence::BrowserSelectionOnly; }
    match reqwest::Url::parse(url) {
        Ok(parsed) if parsed.scheme() == "https" && parsed.username().is_empty() &&
            parsed.password().is_none() && parsed.port().is_none() &&
            parsed.host_str().map(|h| h.eq_ignore_ascii_case("music.apple.com")).unwrap_or(false)
            => SourceEvidence::ApplePage,
        _ => SourceEvidence::OtherPage,
    }
}

/// Standard MPRIS-provided artwork, never browser cache reads or catalog calls.
/// Apple documents resolved image/thumb URLs on its mzstatic delivery domain.
/// Do not display a URL from an unverified media page or forward credentials,
/// private signed query strings, file/data URIs, or non-image endpoints.
fn allowed_artwork(url:&str,evidence:SourceEvidence)->String{
    if evidence!=SourceEvidence::ApplePage || url.len()>2048{return String::new();}
    let Ok(parsed)=reqwest::Url::parse(url) else{return String::new()};
    let Some(host)=parsed.host_str() else{return String::new()};
    let path=parsed.path().to_ascii_lowercase();
    if parsed.scheme()!="https" || !parsed.username().is_empty() || parsed.password().is_some() ||
        parsed.port().is_some() || parsed.query().is_some() || parsed.fragment().is_some() ||
        !(host=="mzstatic.com" || host.ends_with(".mzstatic.com")) ||
        !path.starts_with("/image/thumb/") ||
        ![".jpg",".jpeg",".png",".webp"].iter().any(|suffix|path.ends_with(suffix)){
        return String::new();
    }
    parsed.to_string()
}

#[derive(Debug, Default)]
struct ControlCapabilities {
    control: bool,
    play: bool,
    pause: bool,
    next: bool,
    previous: bool,
    seek: bool,
    volume: bool,
}
#[derive(Debug)]
enum Action {
    Method(&'static str),
    Volume(f64),
    Position(OwnedObjectPath, i64),
}

fn plan_action(method: &str, params: &Value, flags: &ControlCapabilities,
               track_id: Option<&OwnedObjectPath>, duration: f64, playing: bool,
               evidence: SourceEvidence) -> Result<Action> {
    if evidence == SourceEvidence::OtherPage {
        bail!("Selected browser reports a non-Apple-Music media URL; choose the Apple Music player");
    }
    if !flags.control { bail!("Selected browser player does not allow media controls"); }
    let action = match method {
        "playback.play" if flags.play => Action::Method("Play"),
        "playback.pause" if flags.pause => Action::Method("Pause"),
        "playback.toggle" if (playing && flags.pause) || (!playing && flags.play) => Action::Method("PlayPause"),
        "playback.stop" => Action::Method("Stop"),
        "playback.next" if flags.next => Action::Method("Next"),
        "playback.previous" if flags.previous => Action::Method("Previous"),
        "playback.set_volume" if flags.volume => {
            let v = params.get("volume").and_then(Value::as_f64)
                .filter(|v| v.is_finite() && (0.0..=1.0).contains(v))
                .ok_or_else(|| anyhow!("Volume must be between 0 and 1"))?;
            Action::Volume(v)
        }
        "playback.seek" if flags.seek => {
            let id = track_id.ok_or_else(|| anyhow!("No seekable track is reported"))?;
            if let Some(expected)=params.get("expected_track_id").and_then(Value::as_str){
                if id.as_str()!=expected{bail!("Media track changed; refresh and retry seek explicitly");}
            }
            let pos = params.get("position_secs").and_then(Value::as_f64)
                .filter(|v| v.is_finite() && *v >= 0.0 && duration > 0.0 && *v <= duration)
                .ok_or_else(|| anyhow!("Position outside reported track duration"))?;
            if pos > i64::MAX as f64 / 1_000_000.0 {
                bail!("Seek position too large");
            }
            Action::Position(id.clone(), (pos * 1_000_000.0).round() as i64)
        }
        _ => bail!("Command unsupported by the selected official-browser media player"),
    };
    Ok(action)
}

#[derive(Debug)]
pub(crate) struct BrowserOwnerLost(pub String);
impl std::fmt::Display for BrowserOwnerLost {
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{f.write_str(&self.0)}
}
impl std::error::Error for BrowserOwnerLost {}

pub(crate) type BrowserFuture<'a> = Pin<Box<dyn Future<Output=Result<Value>> + Send + 'a>>;
pub(crate) trait BrowserControl: Send + Sync {
    fn status(&self) -> BrowserFuture<'_>;
    fn command<'a>(&'a self, method: &'a str, params: Value) -> BrowserFuture<'a>;
}

pub(crate) struct BrowserPlayer {
    conn: Connection,
    name: String,
    owner: String,
}

impl BrowserPlayer {
    pub(crate) fn validate_selection(name: &str, confirmed: bool) -> Result<()> {
        if !confirmed { bail!("Explicitly confirm the chosen browser is playing Apple Music"); }
        if !browser_name(name) { bail!("Choose an exact browser MPRIS name from browser.list"); }
        Ok(())
    }

    pub(crate) async fn select(name: &str, confirmed: bool) -> Result<Self> {
        Self::validate_selection(name,confirmed)?;
        let conn = Connection::session().await?;
        Self::select_on_connection(conn,name).await
    }

    async fn select_on_connection(conn: Connection, name: &str) -> Result<Self> {
        let dbus = DBusProxy::new(&conn).await?;
        let owner = dbus.get_name_owner(BusName::try_from(name)?).await?.to_string();
        let this = Self { conn, name: name.to_string(), owner };
        // Verify the selected service speaks the expected MPRIS interface.
        let (_, _, _, _, evidence) = this.snapshot().await?;
        if evidence == SourceEvidence::OtherPage {
            bail!("Selected player reports a different media page");
        }
        Ok(this)
    }

    async fn validate_owner(&self) -> Result<()> {
        let dbus = DBusProxy::new(&self.conn).await?;
        let owner=match dbus.get_name_owner(BusName::try_from(self.name.as_str())?).await {
            Ok(owner)=>owner,
            Err(zbus::fdo::Error::NameHasNoOwner(_)|zbus::fdo::Error::ServiceUnknown(_)|zbus::fdo::Error::Disconnected(_))=>
                return Err(BrowserOwnerLost("Browser media session disappeared; select it again".into()).into()),
            Err(e)=>return Err(e.into()),
        };
        if owner.as_str() != self.owner {
            return Err(BrowserOwnerLost("Browser media session changed; select it again".into()).into());
        }
        Ok(())
    }

    async fn snapshot(&self) -> Result<(LiveTrackState, ControlCapabilities, Option<OwnedObjectPath>, f64, SourceEvidence)> {
        // Read and send to the unique owner, not a potentially recycled name.
        self.validate_owner().await?;
        Self::read_snapshot(&self.conn, &self.owner).await
    }

    // Actual adapter path, split from bus ownership validation so it can also
    // be wire-tested over an isolated D-Bus peer with no desktop media service.
    async fn read_snapshot(conn: &Connection, destination: &str) -> Result<(LiveTrackState, ControlCapabilities, Option<OwnedObjectPath>, f64, SourceEvidence)> {
        let props = PropertiesProxy::builder(conn).destination(destination)?
            .path(PATH)?.build().await?.get_all(InterfaceName::try_from(PLAYER)?).await?;
        let text = |key: &str| props.get(key).and_then(|v| <&str>::try_from(v).ok()).unwrap_or("").to_string();
        let flag = |key: &str| props.get(key).and_then(|v| bool::try_from(v).ok()).unwrap_or(false);
        let metadata: HashMap<String, OwnedValue> = match props.get("Metadata").cloned() {
            Some(v) => HashMap::try_from(v).map_err(|_| anyhow!("Invalid browser media metadata"))?,
            None => HashMap::new(),
        };
        let field = |key: &str| metadata.get(key).and_then(|v| <&str>::try_from(v).ok())
            .unwrap_or("").chars().take(4096).collect::<String>();
        let id = metadata.get("mpris:trackid").cloned().and_then(|v| OwnedObjectPath::try_from(v).ok())
            .filter(|v| v.as_str() != "/org/mpris/MediaPlayer2/TrackList/NoTrack");
        let length = metadata.get("mpris:length").and_then(|v| i64::try_from(v).ok()).unwrap_or(0).max(0) as f64 / 1_000_000.0;
        let position = props.get("Position").and_then(|v| i64::try_from(v).ok()).unwrap_or(0).max(0) as f64 / 1_000_000.0;
        let reported_volume=props.get("Volume").and_then(|v|f64::try_from(v).ok()).filter(|v|v.is_finite()&&*v>=0.0);
        let volume=reported_volume.unwrap_or(1.0);
        let artists = metadata.get("xesam:artist").cloned().and_then(|v| Vec::<String>::try_from(v).ok()).unwrap_or_default();
        let evidence = match metadata.get("xesam:url") {
            Some(value) => source_evidence(<&str>::try_from(value).map_err(|_| anyhow!("Invalid browser media URL"))?),
            None => SourceEvidence::BrowserSelectionOnly,
        };
        let playback_status = text("PlaybackStatus");
        if !matches!(playback_status.as_str(), "Playing"|"Paused"|"Stopped") {
            bail!("Invalid or missing browser playback status");
        }
        let track = LiveTrackState {
            id: id.as_ref().map(|v| v.to_string()).unwrap_or_default(),
            title: field("xesam:title"),
            artist: artists.join(", ").chars().take(4096).collect(),
            album: field("xesam:album"),
            artwork_url: allowed_artwork(&field("mpris:artUrl"),evidence), // reference only; no fetch
            duration_secs: length,
            position_secs: position,
            status: playback_status,
            volume, shuffle: flag("Shuffle"), repeat: match text("LoopStatus").as_str() {
                "Track" => "one", "Playlist" => "all", _ => "none"
            }.into(), bitrate: 0,
        };
        let flags = ControlCapabilities {
            control: flag("CanControl"), play: flag("CanPlay"), pause: flag("CanPause"),
            next: flag("CanGoNext"), previous: flag("CanGoPrevious"), seek: flag("CanSeek") && id.is_some() && length > 0.0,
            volume: reported_volume.is_some()
        };
        Ok((track, flags, id, length, evidence))
    }

    pub(crate) async fn status(&self) -> Result<Value> {
        let (track, flags, _, _, evidence) = self.snapshot().await?;
        self.validate_owner().await?;
        let dbus = DBusProxy::new(&self.conn).await?;
        let owner_pid = dbus.get_connection_unix_process_id(BusName::try_from(self.owner.as_str())?).await.ok();
        Ok(json!({"backend":"official_browser", "selected":self.name,
            "browser_owner_pid":owner_pid,
            "source_confirmed":evidence==SourceEvidence::ApplePage,
            "source_other":evidence==SourceEvidence::OtherPage,
            "can_control":flags.control && evidence!=SourceEvidence::OtherPage,
            "capabilities":{"play":flags.control && !matches!(evidence,SourceEvidence::OtherPage) && flags.play,
                "pause":flags.control && !matches!(evidence,SourceEvidence::OtherPage) && flags.pause,
                "next":flags.control && !matches!(evidence,SourceEvidence::OtherPage) && flags.next,
                "previous":flags.control && !matches!(evidence,SourceEvidence::OtherPage) && flags.previous,
                "seek":flags.control && !matches!(evidence,SourceEvidence::OtherPage) && flags.seek,
                "volume":flags.control && evidence!=SourceEvidence::OtherPage && flags.volume,
                "stop":flags.control && evidence!=SourceEvidence::OtherPage,
                "toggle":flags.control && evidence!=SourceEvidence::OtherPage &&
                    if track.status=="Playing" {flags.pause}else{flags.play}},
            "track":if evidence==SourceEvidence::OtherPage { Value::Null } else { json!(track) },
            "authorization":"browser_managed"}))
    }

    pub(crate) async fn command(&self, method: &str, params: Value) -> Result<Value> {
        let (track, flags, id, duration, evidence) = self.snapshot().await?;
        let command = plan_action(method, &params, &flags, id.as_ref(), duration,
                                  track.status == "Playing", evidence)?;
        self.validate_owner().await?;
        Self::execute_action(&self.conn, &self.owner, command).await?;
        Ok(json!({"ok":true,"backend":"official_browser","source_confirmed":evidence==SourceEvidence::ApplePage}))
    }

    async fn execute_action(conn: &Connection, destination: &str, command: Action) -> Result<()> {
        let proxy = Proxy::new(conn, destination, PATH, PLAYER).await?;
        match command {
            Action::Method(name) => { let _: () = proxy.call(name, &()).await?; }
            Action::Volume(value) => proxy.set_property("Volume", value).await?,
            Action::Position(id, micros) => { let _: () = proxy.call("SetPosition", &(id, micros)).await?; }
        }
        Ok(())
    }
}

impl BrowserControl for BrowserPlayer {
    fn status(&self) -> BrowserFuture<'_> {
        Box::pin(BrowserPlayer::status(self))
    }
    fn command<'a>(&'a self, method: &'a str, params: Value) -> BrowserFuture<'a> {
        Box::pin(BrowserPlayer::command(self, method, params))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_exact_browser_names_are_candidates() {
        assert!(browser_name("org.mpris.MediaPlayer2.firefox.instance123"));
        assert!(browser_name("org.mpris.MediaPlayer2.chromium.instance42"));
        assert!(!browser_name(OWN_NAME));
        assert!(!browser_name("org.mpris.MediaPlayer2.spotify"));
        assert!(!browser_name("org.mpris.MediaPlayer2.fakefirefox"));
    }
    #[test]
    fn origin_evidence_is_exact_and_a_user_selection_is_not_a_verified_source() {
        assert_eq!(source_evidence("https://music.apple.com/in/browse"), SourceEvidence::ApplePage);
        assert_eq!(source_evidence(""), SourceEvidence::BrowserSelectionOnly);
        assert_eq!(source_evidence("https://music.apple.com.evil.example"), SourceEvidence::OtherPage);
        assert_eq!(source_evidence("file:///tmp/a"), SourceEvidence::OtherPage);
    }
    #[test]
    fn artwork_reference_uses_only_confirmed_apple_https_image_without_secrets() {
        let safe="https://is1-ssl.mzstatic.com/image/thumb/fixture/400x400bb.jpg";
        assert_eq!(allowed_artwork(safe,SourceEvidence::ApplePage),safe);
        assert!(allowed_artwork(safe,SourceEvidence::BrowserSelectionOnly).is_empty());
        for url in [
            "file:///home/user/secret.jpg","data:image/jpeg;base64,abc",
            "http://is1-ssl.mzstatic.com/image/thumb/fixture/cover.jpg",
            "https://mzstatic.com.example.invalid/image/thumb/fixture/cover.jpg",
            "https://is1-ssl.mzstatic.com/image/thumb/fixture/cover.jpg?private=abc",
            "https://user:pass@is1-ssl.mzstatic.com/image/thumb/fixture/cover.jpg",
            "https://is1-ssl.mzstatic.com:444/image/thumb/fixture/cover.jpg",
            "https://is1-ssl.mzstatic.com/other/track.mp3",
        ] {assert!(allowed_artwork(url,SourceEvidence::ApplePage).is_empty(),"{url}");}
    }
    #[test]
    fn capability_checked_actions_are_standard_mpris_only() {
        let flags = ControlCapabilities { control:true, play:true, pause:true, next:true, previous:false, seek:true, volume:true };
        assert!(matches!(plan_action("playback.play",&json!({}),&flags,None,60.0,false,SourceEvidence::ApplePage).unwrap(),Action::Method("Play")));
        assert!(plan_action("playback.previous",&json!({}),&flags,None,60.0,false,SourceEvidence::ApplePage).is_err());
        assert!(plan_action("api.library",&json!({}),&flags,None,60.0,false,SourceEvidence::ApplePage).is_err());
        assert!(plan_action("playback.play",&json!({}),&flags,None,60.0,false,SourceEvidence::OtherPage).is_err());
        assert!(matches!(plan_action("playback.set_volume",&json!({"volume":0.5}),&flags,None,60.0,false,SourceEvidence::BrowserSelectionOnly).unwrap(),Action::Volume(v) if v==0.5));
        assert!(plan_action("playback.set_volume",&json!({"volume":2}),&flags,None,60.0,false,SourceEvidence::BrowserSelectionOnly).is_err());
        let id=OwnedObjectPath::try_from("/org/mpris/MediaPlayer2/track/1").unwrap();
        assert!(matches!(plan_action("playback.seek",&json!({"position_secs":3}),&flags,Some(&id),60.0,true,SourceEvidence::ApplePage).unwrap(),Action::Position(_,3_000_000)));
        assert!(plan_action("playback.seek",&json!({"position_secs":61}),&flags,Some(&id),60.0,true,SourceEvidence::ApplePage).is_err());
        assert!(plan_action("playback.seek",&json!({"position_secs":3,"expected_track_id":"/stale"}),&flags,Some(&id),60.0,true,SourceEvidence::ApplePage).is_err());
        assert!(matches!(plan_action("playback.seek",&json!({"position_secs":3,"expected_track_id":id.as_str()}),&flags,Some(&id),60.0,true,SourceEvidence::ApplePage).unwrap(),Action::Position(_,3_000_000)));
    }
}

#[cfg(test)]
mod wire_tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use zbus::{dbus_interface, ConnectionBuilder, Guid, zvariant::{ObjectPath, Value as ZValue}};
    use tokio::net::UnixStream;

    #[derive(Clone)]
    struct Fixture {
        source: Arc<Mutex<String>>,
        track_id: Arc<Mutex<String>>,
        commands: Arc<Mutex<Vec<String>>>,
        volume: Arc<Mutex<f64>>,
    }

    #[dbus_interface(name = "org.mpris.MediaPlayer2.Player")]
    impl Fixture {
        fn play(&self) { self.commands.lock().unwrap().push("Play".into()); }
        fn pause(&self) { self.commands.lock().unwrap().push("Pause".into()); }
        fn next(&self) { self.commands.lock().unwrap().push("Next".into()); }
        fn set_position(&self, id: ObjectPath<'_>, position: i64) {
            self.commands.lock().unwrap().push(format!("{id}:{position}"));
        }
        #[dbus_interface(property)]
        fn playback_status(&self) -> String { "Paused".into() }
        #[dbus_interface(property)]
        fn can_control(&self) -> bool { true }
        #[dbus_interface(property)]
        fn can_play(&self) -> bool { true }
        #[dbus_interface(property)]
        fn can_pause(&self) -> bool { true }
        #[dbus_interface(property)]
        fn can_go_next(&self) -> bool { true }
        #[dbus_interface(property)]
        fn can_go_previous(&self) -> bool { false }
        #[dbus_interface(property)]
        fn can_seek(&self) -> bool { true }
        #[dbus_interface(property)]
        fn volume(&self) -> f64 { *self.volume.lock().unwrap() }
        #[dbus_interface(property)]
        fn set_volume(&mut self, value: f64) { *self.volume.lock().unwrap()=value; }
        #[dbus_interface(property)]
        fn position(&self) -> i64 { 2_500_000 }
        #[dbus_interface(property)]
        fn metadata(&self) -> HashMap<String, ZValue<'static>> {
            let path = ObjectPath::try_from(self.track_id.lock().unwrap().clone()).unwrap();
            HashMap::from([
                ("mpris:trackid".into(), ZValue::from(path)),
                ("mpris:length".into(), ZValue::from(60_000_000i64)),
                ("xesam:title".into(), ZValue::from("Fixture Track")),
                ("xesam:artist".into(), ZValue::from(vec!["Fixture Artist","Second Artist"])),
                ("xesam:album".into(), ZValue::from("Fixture Album")),
                ("mpris:artUrl".into(), ZValue::from("https://is1-ssl.mzstatic.com/image/thumb/fixture/400x400bb.jpg")),
                ("xesam:url".into(), ZValue::from(self.source.lock().unwrap().clone())),
            ])
        }
    }

    #[derive(Clone)]
    struct FixtureBus {
        owner: Arc<Mutex<String>>,
    }
    #[dbus_interface(name = "org.freedesktop.DBus")]
    impl FixtureBus {
        fn get_name_owner(&self,_name:&str)->zbus::fdo::Result<String> {
            let owner=self.owner.lock().unwrap().clone();
            if owner.is_empty(){Err(zbus::fdo::Error::NameHasNoOwner("Fixture owner unavailable".into()))}
            else {Ok(owner)}
        }
        #[dbus_interface(name = "GetConnectionUnixProcessID")]
        fn get_connection_unix_process_id(&self, _name: &str) -> u32 { 42 }
    }

    #[tokio::test]
    async fn actual_mpris_properties_and_actions_over_isolated_dbus_peer() {
        let f=Fixture{
            source:Arc::new(Mutex::new("https://music.apple.com/in/album/fixture".into())),
            track_id:Arc::new(Mutex::new("/org/mpris/MediaPlayer2/track/1".into())),
            commands:Arc::new(Mutex::new(Vec::new())),
            volume:Arc::new(Mutex::new(0.7)),
        };
        let (server_socket, client_socket)=UnixStream::pair().unwrap();
        let guid=Guid::generate();
        let bus=FixtureBus{owner:Arc::new(Mutex::new(":1.42".into()))};
        let server=ConnectionBuilder::unix_stream(server_socket).server(&guid).p2p()
            .serve_at(PATH,f.clone()).unwrap()
            .serve_at("/org/freedesktop/DBus",bus.clone()).unwrap().build();
        let client=ConnectionBuilder::unix_stream(client_socket).p2p().build();
        let (server,client)=tokio::time::timeout(std::time::Duration::from_secs(5),
            async {tokio::try_join!(server,client)}).await.unwrap().unwrap();
        let dest="org.mpris.MediaPlayer2.firefox.fixture";
        let (track,flags,id,len,evidence)=BrowserPlayer::read_snapshot(&client,dest).await.unwrap();
        assert_eq!(track.title,"Fixture Track");
        assert_eq!(track.artist,"Fixture Artist, Second Artist");
        assert_eq!(track.album,"Fixture Album");
        assert_eq!(track.artwork_url,"https://is1-ssl.mzstatic.com/image/thumb/fixture/400x400bb.jpg");
        assert_eq!(track.position_secs,2.5);
        assert_eq!(len,60.0);
        assert_eq!(evidence,SourceEvidence::ApplePage);
        assert!(flags.play && flags.pause && flags.next && flags.seek && !flags.previous);
        for (method,params) in [
            ("playback.play",json!({})),
            ("playback.pause",json!({})),
            ("playback.next",json!({})),
            ("playback.seek",json!({"position_secs":12.5})),
            ("playback.set_volume",json!({"volume":0.25})),
        ] {
            let action=plan_action(method,&params,&flags,id.as_ref(),len,false,evidence).unwrap();
            BrowserPlayer::execute_action(&client,dest,action).await.unwrap();
        }
        assert_eq!(*f.commands.lock().unwrap(),vec!["Play","Pause","Next","/org/mpris/MediaPlayer2/track/1:12500000"]);
        assert_eq!(*f.volume.lock().unwrap(),0.25);
        *f.source.lock().unwrap()="https://example.invalid/fixture".into();
        let (_,flags,id,len,evidence)=BrowserPlayer::read_snapshot(&client,dest).await.unwrap();
        assert_eq!(evidence,SourceEvidence::OtherPage);
        assert!(plan_action("playback.play",&json!({}),&flags,id.as_ref(),len,false,evidence).is_err());
        *f.source.lock().unwrap()="".into();
        *f.track_id.lock().unwrap()="/org/mpris/MediaPlayer2/TrackList/NoTrack".into();
        let (_,flags,id,len,evidence)=BrowserPlayer::read_snapshot(&client,dest).await.unwrap();
        assert_eq!(evidence,SourceEvidence::BrowserSelectionOnly);
        assert!(!flags.seek && id.is_none());
        assert!(plan_action("playback.seek",&json!({"position_secs":1}),&flags,id.as_ref(),len,false,evidence).is_err());
        *f.source.lock().unwrap()="https://music.apple.com/in/album/fixture".into();
        *f.track_id.lock().unwrap()="/org/mpris/MediaPlayer2/track/1".into();
        let player=BrowserPlayer::select_on_connection(client.clone(),dest).await.unwrap();
        let status=player.status().await.unwrap();
        assert_eq!(status["browser_owner_pid"],42);
        assert_eq!(status["source_confirmed"],true);
        assert_eq!(status["track"]["title"],"Fixture Track");
        player.command("playback.play",json!({})).await.unwrap();
        let before=f.commands.lock().unwrap().len();
        *f.source.lock().unwrap()="https://example.invalid/not-apple".into();
        let status=player.status().await.unwrap();
        assert_eq!(status["source_other"],true);
        assert_eq!(status["track"],Value::Null);
        assert!(player.command("playback.play",json!({})).await.is_err());
        *f.source.lock().unwrap()="https://music.apple.com/in/album/fixture".into();
        *bus.owner.lock().unwrap()=":1.43".into();
        let error=player.status().await.unwrap_err();
        assert!(error.to_string().contains("changed") && error.is::<BrowserOwnerLost>());
        assert!(player.command("playback.play",json!({})).await.unwrap_err().is::<BrowserOwnerLost>());
        *bus.owner.lock().unwrap()=String::new();
        assert!(player.status().await.unwrap_err().is::<BrowserOwnerLost>());
        assert_eq!(f.commands.lock().unwrap().len(),before);
        drop(server);
    }
}
