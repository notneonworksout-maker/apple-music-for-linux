use crate::state::Track;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginDescriptor {
    pub id: String,
    pub name: String,
    pub description: String,
    pub enabled: bool,
}

pub trait PluginHook: Send + Sync {
    fn descriptor(&self) -> PluginDescriptor;
    fn on_track_change(&self, _track: &Track) {}
    fn on_playback_toggle(&self, _playing: bool) {}
}

pub struct PluginRegistry {
    pub descriptors: Vec<PluginDescriptor>,
}

impl Default for PluginRegistry {
    fn default() -> Self {
        Self {
            descriptors: vec![
                PluginDescriptor {
                    id: "mpris2".into(),
                    name: "MPRIS2 Media Keys".into(),
                    description: "Bi-directional D-Bus media controls for GNOME & Wayland".into(),
                    enabled: true,
                },
                PluginDescriptor {
                    id: "gnome-tray".into(),
                    name: "GNOME Top-Bar Tray".into(),
                    description: "StatusNotifierItem icon in the GNOME top bar (AppIndicator)".into(),
                    enabled: true,
                },
                PluginDescriptor {
                    id: "discord-rpc".into(),
                    name: "Discord Rich Presence".into(),
                    description: "Broadcast current Apple Music track to Discord".into(),
                    enabled: false,
                },
                PluginDescriptor {
                    id: "lastfm".into(),
                    name: "Last.fm / ListenBrainz Scrobbler".into(),
                    description: "Scrobble played tracks automatically".into(),
                    enabled: false,
                },
            ],
        }
    }
}
