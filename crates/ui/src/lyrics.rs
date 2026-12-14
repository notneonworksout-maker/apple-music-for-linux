use crate::rpc_client::rpc_call;
use serde_json::{json, Value};

#[derive(Debug, Clone)]
pub struct LyricWord {
    pub start_secs: f64,
    pub end_secs: f64,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct LyricLine {
    pub start_secs: f64,
    pub text: String,
    pub words: Vec<LyricWord>,
}

/// Fetches word-by-word Apple TTML lyrics via MusicKit API, with automatic LRCLIB fallback.
pub fn fetch_synced_lyrics(track_id: &str, title: &str, artist: &str, album: &str) -> Vec<LyricLine> {
    if !track_id.is_empty() {
        if let Ok(val) = rpc_call("api.lyrics", json!({ "id": track_id })) {
            if let Some(ttml) = extract_ttml_from_response(&val) {
                let parsed = parse_ttml(&ttml);
                if !parsed.is_empty() {
                    return parsed;
                }
            }
        }
    }

    // Automatic LRCLIB fallback
    if !title.is_empty() && !artist.is_empty() {
        if let Some(lrc_lines) = fetch_lrclib(title, artist, album) {
            if !lrc_lines.is_empty() {
                return lrc_lines;
            }
        }
    }

    vec![]
}

fn extract_ttml_from_response(val: &Value) -> Option<String> {
    val.get("data")?
        .as_array()?
        .first()?
        .get("attributes")?
        .get("ttml")?
        .as_str()
        .map(|s| s.to_string())
}

fn parse_timestamp(ts: &str) -> f64 {
    let clean = ts.trim().trim_end_matches('s');
    let parts: Vec<&str> = clean.split(':').collect();
    match parts.len() {
        1 => parts[0].parse::<f64>().unwrap_or(0.0),
        2 => {
            let m = parts[0].parse::<f64>().unwrap_or(0.0);
            let s = parts[1].parse::<f64>().unwrap_or(0.0);
            m * 60.0 + s
        }
        3 => {
            let h = parts[0].parse::<f64>().unwrap_or(0.0);
            let m = parts[1].parse::<f64>().unwrap_or(0.0);
            let s = parts[2].parse::<f64>().unwrap_or(0.0);
            h * 3600.0 + m * 60.0 + s
        }
        _ => 0.0,
    }
}

fn extract_attr(tag: &str, attr: &str) -> Option<String> {
    let needle = format!("{attr}=\"");
    let start = tag.find(&needle)? + needle.len();
    let end = tag[start..].find('"')? + start;
    Some(tag[start..end].to_string())
}

fn strip_xml_tags(s: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&amp;", "&")
        .replace("&apos;", "'")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
}

/// Lightweight parser for Apple Music TTML (`<p begin="...">` + syllable `<span begin="..." end="...">`).
pub fn parse_ttml(ttml: &str) -> Vec<LyricLine> {
    let mut lines = Vec::new();
    let mut rest = ttml;

    while let Some(p_start) = rest.find("<p ") {
        rest = &rest[p_start..];
        let Some(tag_end) = rest.find('>') else { break };
        let open_tag = &rest[..tag_end];
        let Some(p_close) = rest.find("</p>") else { break };
        let inner = &rest[tag_end + 1..p_close];
        rest = &rest[p_close + 4..];

        let line_start = extract_attr(open_tag, "begin")
            .map(|b| parse_timestamp(&b))
            .unwrap_or(0.0);

        let mut words = Vec::new();
        let mut s_rest = inner;
        while let Some(sp_start) = s_rest.find("<span ") {
            s_rest = &s_rest[sp_start..];
            let Some(st_end) = s_rest.find('>') else { break };
            let sp_tag = &s_rest[..st_end];
            let Some(sp_close) = s_rest.find("</span>") else { break };
            let sp_text = strip_xml_tags(&s_rest[st_end + 1..sp_close]);
            s_rest = &s_rest[sp_close + 7..];

            if let Some(b) = extract_attr(sp_tag, "begin") {
                let start = parse_timestamp(&b);
                let end = extract_attr(sp_tag, "end")
                    .map(|e| parse_timestamp(&e))
                    .unwrap_or(start + 0.35);
                if !sp_text.trim().is_empty() {
                    words.push(LyricWord {
                        start_secs: start,
                        end_secs: end,
                        text: sp_text,
                    });
                }
            }
        }

        let full_text = strip_xml_tags(inner).trim().to_string();
        if !full_text.is_empty() {
            lines.push(LyricLine {
                start_secs: line_start,
                text: full_text,
                words,
            });
        }
    }
    lines
}

fn fetch_lrclib(title: &str, artist: &str, album: &str) -> Option<Vec<LyricLine>> {
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(5))
        .user_agent("AppleMusicForLinux/0.4.0")
        .build()
        .ok()?;
    let resp: Value = client
        .get("https://lrclib.net/api/get")
        .query(&[
            ("track_name", title),
            ("artist_name", artist),
            ("album_name", album),
        ])
        .send()
        .ok()?
        .json()
        .ok()?;

    if let Some(synced) = resp.get("syncedLyrics").and_then(|v| v.as_str()) {
        return Some(parse_lrc(synced));
    }
    if let Some(plain) = resp.get("plainLyrics").and_then(|v| v.as_str()) {
        return Some(
            plain
                .lines()
                .filter(|l| !l.trim().is_empty())
                .map(|l| LyricLine {
                    start_secs: 0.0,
                    text: l.trim().to_string(),
                    words: vec![],
                })
                .collect(),
        );
    }
    None
}

pub fn parse_lrc(lrc: &str) -> Vec<LyricLine> {
    let mut out = Vec::new();
    for line in lrc.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('[') {
            continue;
        }
        let Some(end_bracket) = trimmed.find(']') else {
            continue;
        };
        let ts_str = &trimmed[1..end_bracket];
        if !ts_str.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(false) {
            continue;
        }
        let text = trimmed[end_bracket + 1..].trim().to_string();
        if !text.is_empty() {
            out.push(LyricLine {
                start_secs: parse_timestamp(ts_str),
                text,
                words: vec![],
            });
        }
    }
    out
}
