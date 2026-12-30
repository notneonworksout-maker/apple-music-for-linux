//! Versioned Lumen frontend contract. Independent of the visual renderer and
//! of any music provider's private APIs.
use crate::ipc::{LiveTrackState, MAX_RPC_REPLY_BYTES};
use serde::{Deserialize,Serialize};
use serde_json::{json,Value};

pub const FRONTEND_CONTRACT_VERSION:u32=1;
pub const APPLE_MUSIC_WEB_URL:&str="https://music.apple.com/";
pub const FRONTEND_POLL_INTERVAL_MS:u32=2000;

#[derive(Debug,Clone,Copy,PartialEq,Eq,Serialize,Deserialize)]
#[serde(rename_all="snake_case")]
pub enum SessionPhase { Unselected, Selecting, Busy, Stale, Ready, Unavailable }

#[derive(Debug,Clone,Copy,PartialEq,Eq,Serialize,Deserialize)]
#[serde(rename_all="snake_case")]
pub enum SourceConfidence { Unknown, BrowserSelectedUnverified, ApplePageReported, OtherPage }

#[derive(Debug,Clone,Default,PartialEq,Eq,Serialize,Deserialize)]
#[serde(default)]
pub struct FrontendCapabilities {
    pub play:bool, pub pause:bool, pub toggle:bool, pub stop:bool,
    pub next:bool, pub previous:bool, pub seek:bool, pub volume:bool,
}

#[derive(Debug,Clone,PartialEq,Serialize,Deserialize)]
pub struct FrontendSnapshot {
    pub version:u32,
    pub backend_mode:String,
    pub phase:SessionPhase,
    pub selected_player:Option<String>,
    #[serde(default)]
    pub selection_id:Option<String>,
    pub browser_owner_pid:Option<u32>,
    pub source:SourceConfidence,
    pub authorization:String,
    pub can_control:bool,
    pub capabilities:FrontendCapabilities,
    pub track:Option<LiveTrackState>,
    pub error:Option<String>,
}
impl FrontendSnapshot {
    /// Conversion from the daemon's browser status. Fail closed: an incomplete
    /// response cannot create a synthetic track or enable a transport control.
    pub fn from_browser_status(v:&Value)->Self {
        let yes=|key:&str|v.get(key).and_then(Value::as_bool)==Some(true);
        let selected=v.get("selected").and_then(Value::as_str).filter(|s|!s.is_empty()).map(str::to_owned);
        let track=v.get("track").cloned().and_then(|v|serde_json::from_value::<LiveTrackState>(v).ok())
            .filter(|t|matches!(t.status.as_str(),"Playing"|"Paused"|"Stopped")&&t.position_secs.is_finite()&&t.duration_secs.is_finite()&&t.volume.is_finite());
        let mut error=v.get("error").and_then(Value::as_str).map(str::to_owned);
        let source=if yes("source_other"){SourceConfidence::OtherPage}else if yes("source_confirmed"){SourceConfidence::ApplePageReported}
            else if selected.is_some(){SourceConfidence::BrowserSelectedUnverified}else{SourceConfidence::Unknown};
        let phase=if yes("selecting"){SessionPhase::Selecting}
            else if yes("busy"){SessionPhase::Busy}
            else if yes("stale"){SessionPhase::Stale}
            else if error.is_some() || source==SourceConfidence::OtherPage {SessionPhase::Unavailable}
            else if selected.is_none(){SessionPhase::Unselected}
            else if yes("can_control")&&track.is_some(){SessionPhase::Ready}
            else {error.get_or_insert("Selected session does not report valid media controls".into());SessionPhase::Unavailable};
        let ready=phase==SessionPhase::Ready;
        let caps=if ready {v.get("capabilities").cloned().and_then(|v|serde_json::from_value(v).ok()).unwrap_or_default()}else{FrontendCapabilities::default()};
        Self{version:FRONTEND_CONTRACT_VERSION,backend_mode:"official_browser".into(),phase,selected_player:selected,
            browser_owner_pid:if ready{v.get("browser_owner_pid").and_then(Value::as_u64).and_then(|p|u32::try_from(p).ok())}else{None},
            selection_id:if ready{v.get("selection_id").and_then(Value::as_str).filter(|s|s.len()==32&&s.bytes().all(|c|c.is_ascii_hexdigit())).map(str::to_owned)}else{None},
            source, authorization:"browser_managed".into(), can_control:ready, capabilities:caps,
            track:if ready{track}else{None},error}
    }
}

pub fn describe_browser(request_frame_limit:usize)->Value{
    json!({
        "contract":"lumen.frontend","version":FRONTEND_CONTRACT_VERSION,
        "backend_mode":"official_browser","available":true,
        "transport":{"jsonrpc":"2.0","framing":"newline_delimited_utf8","request_max_bytes":request_frame_limit,"reply_max_bytes":MAX_RPC_REPLY_BYTES},
        "methods":{"describe":"lumen.describe","status":"lumen.status","discover":"browser.list","select":"browser.select",
            "clear":"browser.clear","guarded_clear":"lumen.clear","guarded_control":"lumen.control","local_history":"lumen.history","subscribe":"events.subscribe","play":"playback.play","pause":"playback.pause","toggle":"playback.toggle",
            "stop":"playback.stop","next":"playback.next","previous":"playback.previous","seek":"playback.seek","volume":"playback.set_volume"},
        "authentication":{"mode":"browser_managed","login_url":APPLE_MUSIC_WEB_URL,"account_details_available":false,"native_sign_out":false},
        "features":{"current_track_metadata":true,"local_observed_history":true,"approved_artwork_reference":true,"native_streaming":false,
            "native_catalog":false,"native_library":false,"native_queue":false,"native_playlist_editing":false,
            "native_lyrics":false,"actual_signal_meter":false,"native_audio_dsp":false},
        "events":["event.track_state"],"recommended_status_interval_ms":FRONTEND_POLL_INTERVAL_MS,
        "memory_budget_bytes":200_000_000,
        "note":"The browser owns sign-in, account details, library, queue and audio; capabilities are session-specific and real playback is not yet hardware-qualified."
    })
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn readiness_and_provenance_are_independent_of_connection() {
        let ready=FrontendSnapshot::from_browser_status(&json!({"selected":"org.mpris.MediaPlayer2.firefox.fixture",
            "source_confirmed":false,"source_other":false,"can_control":true,"capabilities":{"play":true},
            "track":{"title":"Fixture","status":"Paused"}}));
        assert_eq!(ready.phase,SessionPhase::Ready);
        assert_eq!(ready.source,SourceConfidence::BrowserSelectedUnverified);
        assert!(ready.can_control&&ready.capabilities.play&&!ready.capabilities.seek);
        assert_eq!(ready.track.unwrap().title,"Fixture");
    }
    #[test]
    fn busy_stale_other_page_and_malformed_status_never_enable_controls_or_track(){
        for (state,expected) in [
            (json!({"busy":true}),SessionPhase::Busy),
            (json!({"stale":true}),SessionPhase::Stale),
            (json!({"selecting":true}),SessionPhase::Selecting),
            (json!({"source_other":true}),SessionPhase::Unavailable),
            (json!({"error":"disconnected"}),SessionPhase::Unavailable),
            (json!({"selected":"fixture","can_control":true,"track":{"status":"invalid"}}),SessionPhase::Unavailable),
            (json!({}),SessionPhase::Unselected),
        ] {
            let parsed=FrontendSnapshot::from_browser_status(&state);
            assert_eq!(parsed.phase,expected);
            assert!(!parsed.can_control&&!parsed.capabilities.play&&parsed.track.is_none());
        }
    }
    #[test]
    fn descriptor_does_not_advertise_unqualified_provider_features(){
        let d=describe_browser(262144);
        assert_eq!(d["version"],1);
        assert_eq!(d["authentication"]["account_details_available"],false);
        assert_eq!(d["features"]["native_catalog"],false);
        assert_eq!(d["features"]["actual_signal_meter"],false);
        assert_eq!(d["memory_budget_bytes"],200000000);
    }
}
