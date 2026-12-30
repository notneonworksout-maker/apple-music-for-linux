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
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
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

/// The daemon caps provider input at 4 MiB; leave a small envelope allowance
/// for re-encoded RPC results while bounding client-side allocations.
pub const MAX_RPC_REPLY_BYTES: usize = 4 * 1024 * 1024 + 4096;

/// Read one complete newline-framed message without unbounded growth.
pub fn read_bounded_line<R: std::io::BufRead>(
    reader: &mut R,
    limit: usize,
) -> anyhow::Result<Option<String>> {
    use std::io::{BufRead, Read};
    let mut bytes = Vec::new();
    reader.take(limit.saturating_add(1) as u64).read_until(b'\n', &mut bytes)?;
    if bytes.is_empty() { return Ok(None); }
    if bytes.last() != Some(&b'\n') || bytes.len() > limit.saturating_add(1) {
        anyhow::bail!("Incomplete or oversized RPC frame");
    }
    bytes.pop();
    Ok(Some(String::from_utf8(bytes)?))
}

pub fn read_rpc_response<R: std::io::BufRead>(
    reader: &mut R,
    expected_id: u64,
) -> anyhow::Result<RpcResponse> {
    let line = read_bounded_line(reader, MAX_RPC_REPLY_BYTES)?
        .ok_or_else(|| anyhow::anyhow!("RPC connection closed without response"))?;
    let response: RpcResponse = serde_json::from_str(&line)?;
    if response.jsonrpc != "2.0" || response.id.as_u64() != Some(expected_id) {
        anyhow::bail!("RPC reply ID or protocol version mismatch");
    }
    Ok(response)
}

#[cfg(test)]
mod framing_tests {
    use super::*;
    #[test]
    fn bounded_sync_reader_preserves_next_frame_and_rejects_bad_data() {
        let mut reader=std::io::BufReader::with_capacity(2,&b"abcd\nnext\n"[..]);
        assert_eq!(read_bounded_line(&mut reader,4).unwrap().as_deref(),Some("abcd"));
        assert_eq!(read_bounded_line(&mut reader,4).unwrap().as_deref(),Some("next"));
        assert!(read_bounded_line(&mut reader,4).unwrap().is_none());
        for data in [&b"12345\n"[..],&b"abc"[..],&b"\xff\n"[..]] {
            assert!(read_bounded_line(&mut std::io::BufReader::new(data),4).is_err());
        }
    }
    #[test]
    fn rpc_replies_require_matching_id_and_protocol() {
        for (data,accepted) in [
            (&b"{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":true}\n"[..],true),
            (&b"{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":true}\n"[..],false),
            (&b"{\"jsonrpc\":\"1.0\",\"id\":1,\"result\":true}\n"[..],false),
        ]{
            assert_eq!(read_rpc_response(&mut std::io::BufReader::new(data),1).is_ok(),accepted);
        }
    }
}
