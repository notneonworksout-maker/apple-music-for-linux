use am_core::ipc::{daemon_socket_path, RpcRequest, read_rpc_response};
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::io::{BufReader, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

fn rpc(method: &str, params: Value) -> Result<Value> {
    let sock = daemon_socket_path();
    let mut stream = UnixStream::connect(&sock)
        .map_err(|e| anyhow!("Cannot connect to apple-music-daemon at {}: {e}", sock.display()))?;
    stream.set_read_timeout(Some(Duration::from_secs(20)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;

    let req = RpcRequest::request(1, method, params);
    let mut line = serde_json::to_string(&req)?;
    line.push('\n');
    stream.write_all(line.as_bytes())?;
    stream.flush()?;

    let mut reader = BufReader::new(stream);
    let resp = read_rpc_response(&mut reader, 1)?;
    if let Some(err) = resp.error {
        return Err(anyhow!("RPC error ({}): {}", err.code, err.message));
    }
    Ok(resp.result.unwrap_or(Value::Null))
}

fn print_usage() {
    eprintln!(
        r#"amctl — Apple Music for Linux CLI

USAGE:
  amctl play | pause | toggle | stop | next | prev
  amctl vol <0..100 | +10 | -10>
  amctl browser open | list | status | clear
  amctl lumen check | status | history
  amctl browser select <exact-player-name> --confirm
  amctl login | logout  (optional authorized MusicKit mode only)
  amctl search "<query>" [--play]
  amctl eq list | eq preset "<name>" | eq set <band 0-9> <gain_db>
  amctl theme list | theme set "<name>"
  amctl status [--json]
  amctl waybar
  amctl history [--limit 20]
  amctl stats
  amctl export <playlist_id> --format json|m3u|csv [--library]"#
    );
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args[0] == "-h" || args[0] == "--help" {
        print_usage();
        return Ok(());
    }

    match args[0].as_str() {
        "lumen" => match args.get(1).map(String::as_str){
            Some("check")=>{
                let d=rpc("lumen.describe",json!({}))?;
                if d["contract"]!="lumen.frontend"||d["version"]!=1||d["methods"]["guarded_control"]!="lumen.control"||d["methods"]["guarded_clear"]!="lumen.clear"||d["methods"]["local_history"]!="lumen.history"{
                    return Err(anyhow!("Active daemon is not compatible with this Lumen preview"));
                }
                println!("Lumen backend ready");
            }
            Some("status")=>println!("{}",serde_json::to_string_pretty(&rpc("lumen.status",json!({}))?)?),
            Some("history")=>println!("{}",serde_json::to_string_pretty(&rpc("lumen.history",json!({"limit":20}))?)?),
            _=>return Err(anyhow!("Use lumen check, status or history")),
        },
        "browser" => {
            match args.get(1).map(String::as_str) {
                Some("open") => {
                    let status = std::process::Command::new("xdg-open")
                        .arg("https://music.apple.com/").status()?;
                    if !status.success() { return Err(anyhow!("Unable to open the official Apple Music site")); }
                    println!("Open or sign in to Apple Music in your browser, then run amctl browser list.");
                }
                Some("list") => println!("{}", serde_json::to_string_pretty(&rpc("browser.list",json!({}))?)?),
                Some("select") => {
                    let name = args.get(2).ok_or_else(|| anyhow!("Provide an exact browser name from amctl browser list"))?;
                    if !args.iter().any(|a| a == "--confirm") {
                        return Err(anyhow!("Confirm Apple Music is the browser's active media player, then use --confirm"));
                    }
                    println!("{}",serde_json::to_string_pretty(&rpc("browser.select",json!({"name":name,"confirmed":true}))?)?);
                }
                Some("status") => println!("{}",serde_json::to_string_pretty(&rpc("browser.status",json!({}))?)?),
                Some("clear") => println!("{}",serde_json::to_string_pretty(&rpc("browser.clear",json!({}))?)?),
                _ => return Err(anyhow!("Use browser open, list, select, status or clear")),
            }
        }
        "play" => {
            rpc("playback.play", json!({}))?;
            println!("Play requested");
        }
        "pause" => {
            rpc("playback.pause", json!({}))?;
            println!("Pause requested");
        }
        "toggle" => {
            let r = rpc("playback.toggle", json!({}))?;
            println!("{}", r.get("status").and_then(|v| v.as_str()).unwrap_or("Toggled"));
        }
        "stop" => {
            rpc("playback.stop", json!({}))?;
            println!("Stop requested");
        }
        "next" => {
            rpc("playback.next", json!({}))?;
            println!("Next track requested");
        }
        "prev" | "previous" => {
            rpc("playback.previous", json!({}))?;
            println!("Previous track requested");
        }
        "login" => {
            let r = rpc("auth.login", json!({}))?;
            println!("{}", serde_json::to_string_pretty(&r)?);
        }
        "logout" => {
            let r = rpc("auth.logout", json!({}))?;
            println!("{}", serde_json::to_string_pretty(&r)?);
        }
        "vol" | "volume" => {
            let raw = args.get(1).ok_or_else(|| anyhow!("Missing volume value (e.g. 75, +10, -10)"))?;
            let new_vol = if raw.starts_with('+') || raw.starts_with('-') {
                let delta = raw.parse::<f64>()? / 100.0;
                let st = rpc("daemon.status", json!({}))?;
                let cur = st.pointer("/track/volume").and_then(|v| v.as_f64()).unwrap_or(1.0);
                (cur + delta).clamp(0.0, 1.0)
            } else {
                let v = raw.parse::<f64>()?;
                if v > 1.0 { (v / 100.0).clamp(0.0, 1.0) } else { v.clamp(0.0, 1.0) }
            };
            rpc("playback.set_volume", json!({ "volume": new_vol }))?;
            println!("Volume: {}%", (new_vol * 100.0).round() as u32);
        }
        "search" => {
            let play_first = args.iter().any(|a| a == "--play");
            let query = args
                .iter()
                .skip(1)
                .filter(|a| *a != "--play")
                .cloned()
                .collect::<Vec<_>>()
                .join(" ");
            if query.is_empty() {
                return Err(anyhow!("Missing search query"));
            }
            let r = rpc("api.search", json!({ "query": query, "types": ["songs"], "limit": 10 }))?;
            let songs = r
                .pointer("/results/songs/data")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            if songs.is_empty() {
                println!("No tracks found for '{query}'.");
                return Ok(());
            }
            for (i, s) in songs.iter().enumerate() {
                let id = s.get("id").and_then(|v| v.as_str()).unwrap_or("");
                let name = s.pointer("/attributes/name").and_then(|v| v.as_str()).unwrap_or("");
                let artist = s.pointer("/attributes/artistName").and_then(|v| v.as_str()).unwrap_or("");
                let album = s.pointer("/attributes/albumName").and_then(|v| v.as_str()).unwrap_or("");
                println!("{:>2}. [{id}] {name} — {artist} ({album})", i + 1);
            }
            if play_first {
                if let Some(id) = songs[0].get("id").and_then(|v| v.as_str()) {
                    rpc("playback.play_id", json!({ "kind": "song", "id": id }))?;
                    println!("Playing top match ({id})");
                }
            }
        }
        "eq" => match args.get(1).map(|s| s.as_str()) {
            Some("list") => {
                let r = rpc("dsp.list_presets", json!({}))?;
                if let Some(arr) = r.get("presets").and_then(|v| v.as_array()) {
                    for p in arr {
                        let name = p.get("name").and_then(|v| v.as_str()).unwrap_or("");
                        let cat = p.get("category").and_then(|v| v.as_str()).unwrap_or("");
                        println!("  [{cat}] {name}");
                    }
                }
            }
            Some("preset") => {
                let name = args[2..].join(" ");
                let r = rpc("dsp.set_preset", json!({ "name": name }))?;
                println!("{}", serde_json::to_string_pretty(&r)?);
            }
            Some("set") => {
                let band: u64 = args.get(2).ok_or_else(|| anyhow!("Missing band 0..9"))?.parse()?;
                let gain: f64 = args.get(3).ok_or_else(|| anyhow!("Missing gain_db"))?.parse()?;
                let r = rpc("dsp.set_eq", json!({ "band": band, "gain_db": gain }))?;
                println!("{}", serde_json::to_string_pretty(&r)?);
            }
            _ => {
                let r = rpc("dsp.get_state", json!({}))?;
                println!("{}", serde_json::to_string_pretty(&r)?);
            }
        },
        "theme" => match args.get(1).map(|s| s.as_str()) {
            Some("list") => {
                let r = rpc("theme.list", json!({}))?;
                if let Some(arr) = r.get("themes").and_then(|v| v.as_array()) {
                    for t in arr {
                        let name = t.get("name").and_then(|v| v.as_str()).unwrap_or("");
                        let sub = t.get("subtitle").and_then(|v| v.as_str()).unwrap_or("");
                        println!("  • {name} — {sub}");
                    }
                }
            }
            Some("set") => {
                let name = args[2..].join(" ");
                let r = rpc("theme.select", json!({ "name": name }))?;
                println!("{}", serde_json::to_string_pretty(&r)?);
            }
            _ => print_usage(),
        },
        "status" => {
            let as_json = args.iter().any(|a| a == "--json");
            let r = rpc("daemon.status", json!({}))?;
            if as_json {
                println!("{}", serde_json::to_string_pretty(&r)?);
            } else {
                let title = r.pointer("/track/title").and_then(|v| v.as_str()).unwrap_or("Idle");
                let artist = r.pointer("/track/artist").and_then(|v| v.as_str()).unwrap_or("");
                let status = r.pointer("/track/status").and_then(|v| v.as_str()).unwrap_or("Stopped");
                let theme = r.pointer("/active_theme/name").and_then(|v| v.as_str()).unwrap_or("");
                let rss = r.get("daemon_rss_mb").and_then(|v| v.as_f64()).unwrap_or(0.0);
                let backend = r.get("backend_mode").and_then(Value::as_str).unwrap_or("unknown");
                let readiness = r.get("backend_status").and_then(Value::as_str).unwrap_or("unknown");
                println!("Backend: {backend} ({readiness})");
                if let Some(err) = r.get("backend_error").and_then(Value::as_str) { println!("Backend error: {err}"); }
                if let Some(browser) = r.pointer("/browser/selected").and_then(Value::as_str) {
                    println!("Browser: {browser}");
                    println!("Apple Music page verified: {}",r.pointer("/browser/source_confirmed").and_then(Value::as_bool).unwrap_or(false));
                }
                println!("Status:  {status}");
                println!("Track:   {title}{}", if artist.is_empty() { String::new() } else { format!(" — {artist}") });
                println!("Theme:   {theme}");
                println!("Daemon:  {rss:.1} MB RSS (not total application PSS)");
            }
        }
        "waybar" => {
            let r = rpc("daemon.status", json!({}))?;
            let title = r.pointer("/track/title").and_then(|v| v.as_str()).unwrap_or("");
            let artist = r.pointer("/track/artist").and_then(|v| v.as_str()).unwrap_or("");
            let album = r.pointer("/track/album").and_then(|v| v.as_str()).unwrap_or("");
            let status = r.pointer("/track/status").and_then(|v| v.as_str()).unwrap_or("Stopped");
            let pos = r.pointer("/track/position_secs").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let dur = r.pointer("/track/duration_secs").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let pct = if dur > 0.0 { ((pos / dur) * 100.0).round() as u32 } else { 0 };
            let icon = if status == "Playing" { "♫" } else { "⏸" };
            let text = if title.is_empty() {
                "♫ Apple Music".to_string()
            } else {
                format!("{icon} {title} — {artist}")
            };
            let wb = json!({
                "text": text,
                "tooltip": format!("{title}\n{artist}\n{album} ({status})"),
                "class": status.to_lowercase(),
                "percentage": pct,
            });
            println!("{}", serde_json::to_string(&wb)?);
        }
        "history" => {
            let mut limit = 20u64;
            if let Some(pos) = args.iter().position(|a| a == "--limit") {
                if let Some(val) = args.get(pos + 1) {
                    limit = val.parse().unwrap_or(20);
                }
            }
            let r = rpc("history.recent", json!({ "limit": limit }))?;
            println!("{}", serde_json::to_string_pretty(&r)?);
        }
        "stats" => {
            let r = rpc("history.stats", json!({}))?;
            println!("{}", serde_json::to_string_pretty(&r)?);
        }
        "export" => {
            let playlist_id = args.get(1).ok_or_else(|| anyhow!("Missing <playlist_id>"))?;
            let mut fmt = "json".to_string();
            let is_lib = args.iter().any(|a| a == "--library");
            if let Some(pos) = args.iter().position(|a| a == "--format") {
                if let Some(val) = args.get(pos + 1) {
                    fmt = val.to_lowercase();
                }
            }
            let data = rpc("api.playlist", json!({ "id": playlist_id, "library": is_lib }))?;
            let tracks = extract_playlist_tracks(&data);
            match fmt.as_str() {
                "json" => println!("{}", serde_json::to_string_pretty(&tracks)?),
                "m3u" => {
                    println!("#EXTM3U");
                    for t in &tracks {
                        println!("#EXTINF:{},{} - {}", t.2, t.1, t.0);
                        println!("https://music.apple.com/song/{}", t.3);
                    }
                }
                "csv" => {
                    println!("title,artist,duration_secs,id");
                    for t in &tracks {
                        let esc = |s: &str| format!("\"{}\"", s.replace('"', "\"\""));
                        println!("{},{},{},{}", esc(&t.0), esc(&t.1), t.2, esc(&t.3));
                    }
                }
                other => return Err(anyhow!("Unsupported export format '{other}' (use json|m3u|csv)")),
            }
        }
        other => return Err(anyhow!("Unknown command: {other}. Run `amctl --help`.")),
    }
    Ok(())
}

fn extract_playlist_tracks(val: &Value) -> Vec<(String, String, u64, String)> {
    let arr = val
        .pointer("/data/0/relationships/tracks/data")
        .or_else(|| val.get("data"))
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    arr.into_iter()
        .map(|it| {
            let id = it.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let title = it.pointer("/attributes/name").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let artist = it.pointer("/attributes/artistName").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let dur = it
                .pointer("/attributes/durationInMillis")
                .and_then(|v| v.as_u64())
                .map(|ms| ms / 1000)
                .unwrap_or(0);
            (title, artist, dur, id)
        })
        .collect()
}
