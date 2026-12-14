use crate::dsp::DspConfig;
use crate::layout::KeybindProfile;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScrobblerConfig {
    #[serde(default)]
    pub lastfm_api_key: String,
    #[serde(default)]
    pub lastfm_api_secret: String,
    #[serde(default)]
    pub lastfm_session_key: String,
    #[serde(default)]
    pub listenbrainz_token: String,
}

impl Default for ScrobblerConfig {
    fn default() -> Self {
        Self {
            lastfm_api_key: String::new(),
            lastfm_api_secret: String::new(),
            lastfm_session_key: String::new(),
            listenbrainz_token: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub active_theme: String,
    #[serde(default = "default_font_id")]
    pub active_font: String,
    #[serde(default)]
    pub developer_token: Option<String>,
    #[serde(default)]
    pub dsp: DspConfig,
    #[serde(default)]
    pub keybinds: KeybindProfile,
    #[serde(default)]
    pub scrobbler: ScrobblerConfig,
    pub ram_cap_mb: u32,
    pub enable_mpris: bool,
    pub enable_tray: bool,
    pub enable_discord_rpc: bool,
    pub enable_lastfm: bool,
    pub compact_mini_player_on_close: bool,
    pub corner_radius: f32,
    pub ui_scale: f32,
}

fn default_font_id() -> String {
    "apple-ui".into()
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            active_theme: "Liquid Glass".into(),
            active_font: "apple-ui".into(),
            developer_token: None,
            dsp: DspConfig::default(),
            keybinds: KeybindProfile::default(),
            scrobbler: ScrobblerConfig::default(),
            ram_cap_mb: 150,
            enable_mpris: true,
            enable_tray: true,
            enable_discord_rpc: false,
            enable_lastfm: false,
            compact_mini_player_on_close: false,
            corner_radius: 10.0,
            ui_scale: 1.0,
        }
    }
}

impl AppConfig {
    pub fn config_dir() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("apple-music-for-linux")
    }

    pub fn themes_dir() -> PathBuf {
        Self::config_dir().join("themes")
    }

    pub fn config_path() -> PathBuf {
        Self::config_dir().join("config.toml")
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(raw) = std::fs::read_to_string(&path) {
            if let Ok(cfg) = toml::from_str(&raw) {
                return cfg;
            }
        }
        Self::default()
    }

    pub fn save(&self) -> Result<()> {
        let dir = Self::config_dir();
        std::fs::create_dir_all(&dir)?;
        let content = toml::to_string_pretty(self)?;
        std::fs::write(Self::config_path(), content)?;
        Ok(())
    }
}
