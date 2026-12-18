use am_core::ipc::{daemon_socket_path, LiveTrackState, RpcRequest, RpcResponse};
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::sync::mpsc;
use std::time::Duration;

#[derive(Debug, Clone)]
pub enum DaemonEvent {
    TrackState(LiveTrackState),
    Fft(Vec<f32>),
    ThemeChanged(String),
    FontChanged(String),
    DspChanged(Value),
    AuthChanged { authorized: bool },
    RaiseUi,
    ToggleMini,
    OpenEq,
    WorkerStatus(bool),
}

pub fn rpc_call(method: &str, params: Value) -> Result<Value> {
    let sock = daemon_socket_path();
    let mut stream = UnixStream::connect(&sock)
        .map_err(|e| anyhow!("Cannot connect to apple-music-daemon ({}): {e}", sock.display()))?;
    stream.set_read_timeout(Some(Duration::from_secs(if method == "auth.login" { 310 } else { 25 })))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;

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

pub fn spawn_event_listener() -> mpsc::Receiver<DaemonEvent> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || loop {
        let sock = daemon_socket_path();
        if let Ok(mut stream) = UnixStream::connect(&sock) {
            let sub = RpcRequest::request(1, "events.subscribe", json!({}));
            if let Ok(mut line) = serde_json::to_string(&sub) {
                line.push('\n');
                let _ = stream.write_all(line.as_bytes());
                let _ = stream.flush();
            }

            let reader = BufReader::new(stream);
            for line_res in reader.lines() {
                let Ok(line) = line_res else { break };
                let Ok(val) = serde_json::from_str::<Value>(line.trim()) else {
                    continue;
                };
                let Some(method) = val.get("method").and_then(|m| m.as_str()) else {
                    continue;
                };
                let params = val.get("params").cloned().unwrap_or(Value::Null);
                let ev = match method {
                    "event.track_state" => serde_json::from_value::<LiveTrackState>(params)
                        .ok()
                        .map(DaemonEvent::TrackState),
                    "event.fft" => params.get("bars").and_then(|b| b.as_array()).map(|arr| {
                        let bars = arr
                            .iter()
                            .filter_map(|v| v.as_f64().map(|f| f as f32))
                            .collect();
                        DaemonEvent::Fft(bars)
                    }),
                    "event.theme_changed" => params
                        .get("name")
                        .and_then(|v| v.as_str())
                        .map(|s| DaemonEvent::ThemeChanged(s.to_string())),
                    "event.font_changed" => params
                        .get("id")
                        .and_then(|v| v.as_str())
                        .map(|s| DaemonEvent::FontChanged(s.to_string())),
                    "event.dsp_changed" => Some(DaemonEvent::DspChanged(params)),
                    "event.auth_changed" => Some(DaemonEvent::AuthChanged {
                        authorized: params
                            .get("authorized")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false),
                    }),
                    "event.raise_ui" => Some(DaemonEvent::RaiseUi),
                    "event.toggle_mini" => Some(DaemonEvent::ToggleMini),
                    "event.open_eq" => Some(DaemonEvent::OpenEq),
                    "event.worker_status" => Some(DaemonEvent::WorkerStatus(
                        params
                            .get("connected")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false),
                    )),
                    _ => None,
                };
                if let Some(e) = ev {
                    if tx.send(e).is_err() {
                        return;
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_millis(1200));
    });
    rx
}
