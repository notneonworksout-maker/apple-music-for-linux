use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use crate::config::AppConfig;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum LayoutPreset {
    AppleClean,
    SpotifyDense,
    FocusLyrics,
    MinimalTiling,
}

impl Default for LayoutPreset {
    fn default() -> Self {
        Self::AppleClean
    }
}

impl LayoutPreset {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::AppleClean => "apple-clean",
            Self::SpotifyDense => "spotify-dense",
            Self::FocusLyrics => "focus-lyrics",
            Self::MinimalTiling => "minimal-tiling",
        }
    }

    pub fn from_name(s: &str) -> Option<Self> {
        match s.trim().to_lowercase().as_str() {
            "apple-clean" | "apple" => Some(Self::AppleClean),
            "spotify-dense" | "spotify" => Some(Self::SpotifyDense),
            "focus-lyrics" | "lyrics" => Some(Self::FocusLyrics),
            "minimal-tiling" | "tiling" | "minimal" => Some(Self::MinimalTiling),
            _ => None,
        }
    }

    pub fn all() -> &'static [Self] {
        &[
            Self::AppleClean,
            Self::SpotifyDense,
            Self::FocusLyrics,
            Self::MinimalTiling,
        ]
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LayoutConfig {
    #[serde(default)]
    pub active: LayoutPreset,
    #[serde(default = "default_true")]
    pub show_sidebar: bool,
    #[serde(default = "default_true")]
    pub show_visualizer: bool,
    #[serde(default = "default_true")]
    pub idle_visualizer_mode: bool,
    #[serde(default = "default_idle_secs")]
    pub idle_timeout_secs: u64,
    #[serde(default = "default_true")]
    pub chameleon_mode: bool,
    #[serde(default = "default_opacity")]
    pub window_opacity: f64,
    #[serde(default = "default_island_edge")]
    pub island_edge: String, // "top" | "bottom" | "left" | "right"
}

fn default_true() -> bool {
    true
}

fn default_idle_secs() -> u64 {
    5
}

fn default_opacity() -> f64 {
    0.94
}

fn default_island_edge() -> String {
    "top".into()
}

impl Default for LayoutConfig {
    fn default() -> Self {
        Self {
            active: LayoutPreset::AppleClean,
            show_sidebar: true,
            show_visualizer: true,
            idle_visualizer_mode: true,
            idle_timeout_secs: 5,
            chameleon_mode: true,
            window_opacity: 0.94,
            island_edge: "top".into(),
        }
    }
}

impl LayoutConfig {
    pub fn path() -> PathBuf {
        AppConfig::config_dir().join("layout.toml")
    }

    pub fn load() -> Self {
        let p = Self::path();
        if let Ok(raw) = std::fs::read_to_string(&p) {
            if let Ok(cfg) = toml::from_str(&raw) {
                return cfg;
            }
        }
        Self::default()
    }

    pub fn save(&self) -> Result<()> {
        let dir = AppConfig::config_dir();
        std::fs::create_dir_all(&dir)?;
        std::fs::write(Self::path(), toml::to_string_pretty(self)?)?;
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeybindProfile {
    pub name: String,
    pub command_palette: String,
    pub play_pause: String,
    pub next_track: String,
    pub prev_track: String,
    pub toggle_lyrics: String,
    pub toggle_sidebar: String,
    pub volume_up: String,
    pub volume_down: String,
}

impl Default for KeybindProfile {
    fn default() -> Self {
        Self {
            name: "default".into(),
            command_palette: "<Ctrl>k".into(),
            play_pause: "space".into(),
            next_track: "<Ctrl>Right".into(),
            prev_track: "<Ctrl>Left".into(),
            toggle_lyrics: "<Ctrl>l".into(),
            toggle_sidebar: "<Ctrl>b".into(),
            volume_up: "<Ctrl>Up".into(),
            volume_down: "<Ctrl>Down".into(),
        }
    }
}
