pub mod bridge;
pub mod config;
pub mod dsp;
pub mod frontend;
pub mod ipc;
pub mod layout;
pub mod plugins;
pub mod state;

pub use config::AppConfig;
pub use dsp::{builtin_dsp_presets, DspConfig, DspPreset, EQ_FREQUENCIES};
pub use ipc::{LiveTrackState, RpcError, RpcRequest, RpcResponse};
pub use layout::{KeybindProfile, LayoutConfig, LayoutPreset};
pub use state::{PlaybackCommand, PlaybackState, PlaybackStatus, RepeatMode, Track};
