use am_core::ipc::LiveTrackState;
use serde_json::json;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const DISCORD_APP_ID: &str = "1194213170252103680";

/// Native Discord / Vesktop Rich Presence client over local Unix IPC (`/run/user/1000/discord-ipc-0`).
pub struct DiscordRpc {
    stream: Option<UnixStream>,
    last_track_key: String,
}

impl DiscordRpc {
    pub fn new() -> Self {
        Self {
            stream: None,
            last_track_key: String::new(),
        }
    }

    fn candidate_sockets() -> Vec<PathBuf> {
        let mut bases = Vec::new();
        if let Ok(xdg) = std::env::var("XDG_RUNTIME_DIR") {
            let p = PathBuf::from(&xdg);
            bases.push(p.clone());
            bases.push(p.join("app/com.discordapp.Discord"));
            bases.push(p.join("app/dev.vencord.Vesktop"));
            bases.push(p.join("snap.discord"));
        }
        bases.push(PathBuf::from("/tmp"));

        let mut paths = Vec::new();
        for base in bases {
            for i in 0..4 {
                paths.push(base.join(format!("discord-ipc-{i}")));
            }
        }
        paths
    }

    fn write_frame(stream: &mut UnixStream, opcode: u32, payload: &serde_json::Value) -> bool {
        let Ok(bytes) = serde_json::to_vec(payload) else {
            return false;
        };
        let mut header = [0u8; 8];
        header[0..4].copy_from_slice(&opcode.to_le_bytes());
        header[4..8].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
        if stream.write_all(&header).is_err() || stream.write_all(&bytes).is_err() {
            return false;
        }
        let _ = stream.flush();
        // Drain response frame best-effort
        let mut hdr = [0u8; 8];
        if stream.read_exact(&mut hdr).is_ok() {
            let len = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]) as usize;
            if len > 0 && len < 65_536 {
                let mut sink = vec![0u8; len];
                let _ = stream.read_exact(&mut sink);
            }
        }
        true
    }

    fn ensure_connected(&mut self) -> bool {
        if self.stream.is_some() {
            return true;
        }
        for path in Self::candidate_sockets() {
            if let Ok(mut s) = UnixStream::connect(&path) {
                let _ = s.set_read_timeout(Some(Duration::from_millis(250)));
                let _ = s.set_write_timeout(Some(Duration::from_millis(250)));
                let handshake = json!({ "v": 1, "client_id": DISCORD_APP_ID });
                if Self::write_frame(&mut s, 0, &handshake) {
                    self.stream = Some(s);
                    return true;
                }
            }
        }
        false
    }

    pub fn is_connected(&self) -> bool {
        self.stream.is_some()
    }

    pub fn update(&mut self, track: &LiveTrackState) {
        let key = format!("{}::{}::{}", track.id, track.title, track.status);
        if key == self.last_track_key {
            return;
        }
        self.last_track_key = key;

        if !self.ensure_connected() {
            return;
        }

        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);

        let activity = if track.status == "Playing" && !track.title.is_empty() {
            let start = now.saturating_sub(track.position_secs as u64);
            let end = start + (track.duration_secs.max(1.0) as u64);
            let mut assets = json!({
                "large_text": if track.album.is_empty() { "Apple Music" } else { &track.album },
            });
            if !track.artwork_url.is_empty() {
                assets["large_image"] = json!(track.artwork_url);
            }
            json!({
                "type": 2,
                "details": track.title,
                "state": format!("by {}", track.artist),
                "timestamps": { "start": start, "end": end },
                "assets": assets,
            })
        } else {
            serde_json::Value::Null
        };

        let payload = json!({
            "cmd": "SET_ACTIVITY",
            "args": {
                "pid": std::process::id(),
                "activity": activity,
            },
            "nonce": format!("amfl-{now}"),
        });

        let ok = self
            .stream
            .as_mut()
            .map(|s| Self::write_frame(s, 1, &payload))
            .unwrap_or(false);
        if !ok {
            self.stream = None;
        }
    }
}
