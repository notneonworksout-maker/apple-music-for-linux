use am_core::config::ScrobblerConfig;
use am_core::ipc::LiveTrackState;
use serde_json::json;
use std::time::{SystemTime, UNIX_EPOCH};

/// Submits scrobbles to ListenBrainz and/or Last.fm when configured in `config.toml`.
pub async fn submit_scrobble(cfg: ScrobblerConfig, track: LiveTrackState) {
    if track.title.trim().is_empty() || track.artist.trim().is_empty() {
        return;
    }

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let Ok(client) = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(6))
        .user_agent("AppleMusicForLinux/0.4.0")
        .build()
    else {
        return;
    };

    // 1. ListenBrainz scrobble
    if !cfg.listenbrainz_token.trim().is_empty() {
        let payload = json!({
            "listen_type": "single",
            "payload": [{
                "listened_at": now,
                "track_metadata": {
                    "artist_name": track.artist,
                    "track_name": track.title,
                    "release_name": track.album,
                }
            }]
        });
        let _ = client
            .post("https://api.listenbrainz.org/1/submit-listens")
            .header("Authorization", format!("Token {}", cfg.listenbrainz_token.trim()))
            .json(&payload)
            .send()
            .await;
    }

    // 2. Last.fm track.scrobble (MD5 api_sig)
    if !cfg.lastfm_api_key.trim().is_empty()
        && !cfg.lastfm_api_secret.trim().is_empty()
        && !cfg.lastfm_session_key.trim().is_empty()
    {
        let ts = now.to_string();
        let mut params: Vec<(&str, &str)> = vec![
            ("album", &track.album),
            ("api_key", cfg.lastfm_api_key.trim()),
            ("artist", &track.artist),
            ("method", "track.scrobble"),
            ("sk", cfg.lastfm_session_key.trim()),
            ("timestamp", &ts),
            ("track", &track.title),
        ];
        params.sort_by_key(|(k, _)| *k);

        let mut sig_raw = String::new();
        for (k, v) in &params {
            sig_raw.push_str(k);
            sig_raw.push_str(v);
        }
        sig_raw.push_str(cfg.lastfm_api_secret.trim());
        let api_sig = format!("{:x}", md5::compute(sig_raw.as_bytes()));

        let mut form = params
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect::<Vec<_>>();
        form.push(("api_sig".into(), api_sig));
        form.push(("format".into(), "json".into()));

        let _ = client
            .post("https://ws.audioscrobbler.com/2.0/")
            .form(&form)
            .send()
            .await;
    }
}
