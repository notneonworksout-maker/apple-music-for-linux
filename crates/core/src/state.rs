use serde::{Deserialize, Serialize};
use std::sync::{Arc, RwLock};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum PlaybackStatus {
    Playing,
    Paused,
    Stopped,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum RepeatMode {
    Off,
    All,
    One,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Track {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_secs: u64,
    pub artwork_url: Option<String>,
    pub lyrics: Vec<String>,
    pub lossless: bool,
    pub dolby_atmos: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum PlaybackCommand {
    Play,
    Pause,
    TogglePlayPause,
    Next,
    Previous,
    Seek(u64),
    SetVolume(f32),
    PlayIndex(usize),
    ToggleShuffle,
    CycleRepeat,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaybackState {
    pub status: PlaybackStatus,
    pub current_index: usize,
    pub position_secs: f64,
    pub volume: f32,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub queue: Vec<Track>,
    pub bridge_connected: bool,
    pub bridge_ram_mb: u32,
}

impl Default for PlaybackState {
    fn default() -> Self {
        Self {
            status: PlaybackStatus::Paused,
            current_index: 0,
            position_secs: 42.0,
            volume: 0.85,
            shuffle: false,
            repeat: RepeatMode::Off,
            bridge_connected: false,
            bridge_ram_mb: 0,
            queue: demo_library(),
        }
    }
}

impl PlaybackState {
    pub fn current_track(&self) -> Option<&Track> {
        self.queue.get(self.current_index)
    }

    pub fn apply(&mut self, cmd: PlaybackCommand) {
        match cmd {
            PlaybackCommand::Play => self.status = PlaybackStatus::Playing,
            PlaybackCommand::Pause => self.status = PlaybackStatus::Paused,
            PlaybackCommand::TogglePlayPause => {
                self.status = match self.status {
                    PlaybackStatus::Playing => PlaybackStatus::Paused,
                    PlaybackStatus::Paused | PlaybackStatus::Stopped => PlaybackStatus::Playing,
                };
            }
            PlaybackCommand::Next => {
                if !self.queue.is_empty() {
                    self.current_index = (self.current_index + 1) % self.queue.len();
                    self.position_secs = 0.0;
                    self.status = PlaybackStatus::Playing;
                }
            }
            PlaybackCommand::Previous => {
                if !self.queue.is_empty() {
                    if self.position_secs > 3.0 {
                        self.position_secs = 0.0;
                    } else {
                        self.current_index = if self.current_index == 0 {
                            self.queue.len() - 1
                        } else {
                            self.current_index - 1
                        };
                        self.position_secs = 0.0;
                    }
                }
            }
            PlaybackCommand::Seek(secs) => {
                if let Some(track) = self.current_track() {
                    self.position_secs = (secs as f64).min(track.duration_secs as f64);
                }
            }
            PlaybackCommand::SetVolume(v) => {
                self.volume = v.clamp(0.0, 1.0);
            }
            PlaybackCommand::PlayIndex(idx) => {
                if idx < self.queue.len() {
                    self.current_index = idx;
                    self.position_secs = 0.0;
                    self.status = PlaybackStatus::Playing;
                }
            }
            PlaybackCommand::ToggleShuffle => self.shuffle = !self.shuffle,
            PlaybackCommand::CycleRepeat => {
                self.repeat = match self.repeat {
                    RepeatMode::Off => RepeatMode::All,
                    RepeatMode::All => RepeatMode::One,
                    RepeatMode::One => RepeatMode::Off,
                };
            }
        }
    }
}

pub type SharedState = Arc<RwLock<PlaybackState>>;

fn demo_library() -> Vec<Track> {
    vec![
        Track {
            id: "am-1".into(),
            title: "Midnight City".into(),
            artist: "M83".into(),
            album: "Hurry Up, We're Dreaming".into(),
            duration_secs: 243,
            artwork_url: None,
            lossless: true,
            dolby_atmos: true,
            lyrics: vec![
                "Waiting in a car".into(),
                "Waiting for a ride in the dark".into(),
                "The night city grows".into(),
                "Look and see her eyes, they glow".into(),
            ],
        },
        Track {
            id: "am-2".into(),
            title: "Instant Crush".into(),
            artist: "Daft Punk (feat. Julian Casablancas)".into(),
            album: "Random Access Memories".into(),
            duration_secs: 337,
            artwork_url: None,
            lossless: true,
            dolby_atmos: false,
            lyrics: vec![
                "I didn't want to be the one to forget".into(),
                "I thought of everything I'd never regret".into(),
                "A little time with you is all that I get".into(),
            ],
        },
        Track {
            id: "am-3".into(),
            title: "Starboy".into(),
            artist: "The Weeknd (feat. Daft Punk)".into(),
            album: "Starboy".into(),
            duration_secs: 230,
            artwork_url: None,
            lossless: true,
            dolby_atmos: true,
            lyrics: vec![
                "I'm tryna put you in the worst mood, ah".into(),
                "P1 cleaner than your church shoes, ah".into(),
            ],
        },
        Track {
            id: "am-4".into(),
            title: "Resonance".into(),
            artist: "HOME".into(),
            album: "Odyssey".into(),
            duration_secs: 212,
            artwork_url: None,
            lossless: true,
            dolby_atmos: false,
            lyrics: vec!["(Instrumental)".into()],
        },
    ]
}
