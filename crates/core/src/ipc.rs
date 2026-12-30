use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;
use std::os::unix::fs::MetadataExt;

/// Returns the per-user runtime directory for Unix sockets. The fallback
/// also includes a user ID, so different Linux sessions cannot collide.
pub fn runtime_dir() -> PathBuf {
    let xdg = std::env::var("XDG_RUNTIME_DIR").ok();
    if let Some(ref value) = xdg {
        if !value.trim().is_empty() {
            return PathBuf::from(value).join("apple-music-for-linux");
        }
    }
    let uid = std::fs::metadata("/proc/self")
        .expect("Linux process identity unavailable")
        .uid();
    PathBuf::from(format!("/tmp/apple-music-for-linux-{uid}"))
}

/// Unix socket used by `apple-music-daemon` <-> headless Widevine `shell/worker.js`.
pub fn worker_socket_path() -> PathBuf {
    runtime_dir().join("worker.sock")
}

/// Unix socket used by clients (GTK4 UI, `amctl`, `am-tui`) <-> `apple-music-daemon`.
pub fn daemon_socket_path() -> PathBuf {
    runtime_dir().join("daemon.sock")
}

/// Live track state streamed from MusicKit JS v3 inside `shell/worker.js`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LiveTrackState {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub album: String,
    #[serde(default)]
    pub artwork_url: String,
    #[serde(default)]
    pub duration_secs: f64,
    #[serde(default)]
    pub position_secs: f64,
    #[serde(default)]
    pub status: String, // "Playing" | "Paused" | "Stopped"
    #[serde(default = "default_volume")]
    pub volume: f64,
    #[serde(default)]
    pub shuffle: bool,
    #[serde(default)]
    pub repeat: String, // "none" | "one" | "all"
    #[serde(default)]
    pub bitrate: u32, // 256 for HIGH AAC
}

fn default_volume() -> f64 {
    1.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RpcRequest {
    pub jsonrpc: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<Value>,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

impl RpcRequest {
    pub fn request(id: u64, method: impl Into<String>, params: Value) -> Self {
        Self {
            jsonrpc: "2.0".into(),
            id: Some(Value::from(id)),
            method: method.into(),
            params,
        }
    }

    pub fn notification(method: impl Into<String>, params: Value) -> Self {
        Self {
            jsonrpc: "2.0".into(),
            id: None,
            method: method.into(),
            params,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RpcError {
    pub code: i32,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RpcResponse {
    pub jsonrpc: String,
    pub id: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<RpcError>,
}

impl RpcResponse {
    pub fn ok(id: Value, result: Value) -> Self {
        Self {
            jsonrpc: "2.0".into(),
            id,
            result: Some(result),
            error: None,
        }
    }

    pub fn err(id: Value, code: i32, message: impl Into<String>) -> Self {
        Self {
            jsonrpc: "2.0".into(),
            id,
            result: None,
            error: Some(RpcError {
                code,
                message: message.into(),
            }),
        }
    }
}
