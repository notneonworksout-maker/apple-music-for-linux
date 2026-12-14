pub mod manager;
pub mod spicetify;

pub use manager::ThemeManager;
pub use spicetify::{extract_chameleon_hex, parse_hex_tuple, FontPreset, ThemePalette};
