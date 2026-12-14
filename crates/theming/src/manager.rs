use crate::spicetify::{builtin_fonts, FontPreset, ThemePalette};

pub struct ThemeManager {
    pub themes: Vec<ThemePalette>,
    pub fonts: Vec<FontPreset>,
    pub active_index: usize,
    pub active_font_id: String,
}

impl Default for ThemeManager {
    fn default() -> Self {
        Self {
            themes: vec![
                ThemePalette::liquid_glass(),
                ThemePalette::true_oled(),
                ThemePalette::frosted_light(),
                ThemePalette::vision_spatial(),
                ThemePalette::warm_vinyl(),
            ],
            fonts: builtin_fonts(),
            active_index: 0,
            active_font_id: "apple-ui".into(),
        }
    }
}

impl ThemeManager {
    pub fn load_spicetify_dir(&mut self, dir: &std::path::Path) {
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) == Some("ini") {
                    if let Ok(raw) = std::fs::read_to_string(&path) {
                        let label = path
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or("color.ini");
                        if let Ok(parsed) = ThemePalette::parse_spicetify_ini(&raw, label) {
                            for p in parsed {
                                if !self.themes.iter().any(|t| t.name == p.name) {
                                    self.themes.push(p);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    pub fn active(&self) -> &ThemePalette {
        &self.themes[self.active_index.min(self.themes.len().saturating_sub(1))]
    }

    pub fn active_font(&self) -> &FontPreset {
        self.fonts
            .iter()
            .find(|f| f.id == self.active_font_id)
            .unwrap_or(&self.fonts[0])
    }

    pub fn select_by_name(&mut self, name: &str) -> bool {
        if let Some(pos) = self.themes.iter().position(|t| t.name == name) {
            self.active_index = pos;
            true
        } else {
            false
        }
    }

    pub fn select_font(&mut self, id: &str) -> bool {
        if self.fonts.iter().any(|f| f.id == id) {
            self.active_font_id = id.to_string();
            true
        } else {
            false
        }
    }
}
