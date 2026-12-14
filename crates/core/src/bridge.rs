use serde::{Deserialize, Serialize};

/// Protocol messages exchanged over local stdio/Unix socket between the Rust core
/// and the optional headless Widevine/MusicKit audio worker.
/// Keeping DRM audio isolated in a stripped worker lets the native Rust UI + widgets
/// stay under ~60 MB while enforcing a strict memory cap on the audio engine.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum BridgeRequest {
    Authenticate,
    PlayTrack { apple_music_id: String },
    Pause,
    Resume,
    Seek { position_secs: f64 },
    SetVolume { volume: f32 },
    HealthCheck,
    Shutdown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum BridgeEvent {
    Ready { widevine_version: String },
    AuthRequired { login_url: String },
    Authenticated { storefront: String },
    PlaybackProgress { position_secs: f64, duration_secs: f64 },
    MemoryReport { rss_mb: u32 },
    Error { message: String },
}

pub struct WidevineBridgeConfig {
    pub max_rss_mb: u32,
    pub idle_recycle_secs: u64,
}

impl Default for WidevineBridgeConfig {
    fn default() -> Self {
        Self {
            max_rss_mb: 180,
            idle_recycle_secs: 900,
        }
    }
}
