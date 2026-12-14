use serde::{Deserialize, Serialize};

pub const EQ_FREQUENCIES: [u32; 10] = [32, 64, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DspPreset {
    pub name: String,
    pub category: String, // "Built-in" | "AutoEQ"
    pub preamp_db: f32,
    pub bands_db: [f32; 10],
    pub soundcheck: bool,
    pub spatializer: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DspConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_preset_name")]
    pub active_preset: String,
    #[serde(default)]
    pub preamp_db: f32,
    #[serde(default)]
    pub bands_db: [f32; 10],
    #[serde(default)]
    pub soundcheck: bool,
    #[serde(default)]
    pub spatializer: bool,
    #[serde(default = "default_spatial_mix")]
    pub spatializer_mix: f32,
    #[serde(default)]
    pub crossfade_secs: f32,
    #[serde(default = "default_true")]
    pub fft_enabled: bool,
}

fn default_true() -> bool {
    true
}

fn default_preset_name() -> String {
    "Flat".into()
}

fn default_spatial_mix() -> f32 {
    0.35
}

impl Default for DspConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            active_preset: "Flat".into(),
            preamp_db: 0.0,
            bands_db: [0.0; 10],
            soundcheck: false,
            spatializer: false,
            spatializer_mix: 0.35,
            crossfade_secs: 0.0,
            fft_enabled: true,
        }
    }
}

impl DspConfig {
    pub fn apply_preset(&mut self, name: &str) -> Option<DspPreset> {
        let preset = builtin_dsp_presets()
            .into_iter()
            .find(|p| p.name.eq_ignore_ascii_case(name))?;
        self.active_preset = preset.name.clone();
        self.preamp_db = preset.preamp_db;
        self.bands_db = preset.bands_db;
        self.soundcheck = preset.soundcheck;
        self.spatializer = preset.spatializer;
        Some(preset)
    }

    pub fn clamp_all(&mut self) {
        self.preamp_db = self.preamp_db.clamp(-12.0, 12.0);
        for b in &mut self.bands_db {
            *b = b.clamp(-12.0, 12.0);
        }
        self.spatializer_mix = self.spatializer_mix.clamp(0.0, 1.0);
        self.crossfade_secs = self.crossfade_secs.clamp(0.0, 12.0);
    }
}

pub fn builtin_dsp_presets() -> Vec<DspPreset> {
    vec![
        DspPreset {
            name: "Flat".into(),
            category: "Built-in".into(),
            preamp_db: 0.0,
            bands_db: [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            soundcheck: false,
            spatializer: false,
        },
        DspPreset {
            name: "Bass Boost".into(),
            category: "Built-in".into(),
            preamp_db: -3.5,
            bands_db: [5.5, 4.5, 3.0, 1.0, 0.0, 0.0, 0.5, 1.0, 1.5, 1.0],
            soundcheck: false,
            spatializer: false,
        },
        DspPreset {
            name: "Vocal".into(),
            category: "Built-in".into(),
            preamp_db: -2.5,
            bands_db: [-2.0, -1.5, -0.5, 1.0, 3.0, 4.0, 3.5, 2.0, 0.5, -1.0],
            soundcheck: false,
            spatializer: false,
        },
        DspPreset {
            name: "Late Night".into(),
            category: "Built-in".into(),
            preamp_db: -2.0,
            bands_db: [3.0, 2.0, 1.0, 0.0, -1.0, -1.0, 0.0, 1.0, 2.0, 2.5],
            soundcheck: true,
            spatializer: false,
        },
        DspPreset {
            name: "AutoEQ: AirPods Pro 2".into(),
            category: "AutoEQ".into(),
            preamp_db: -2.0,
            bands_db: [1.2, 0.5, -1.4, -1.8, 0.4, 1.6, -1.2, 1.8, 0.9, -1.5],
            soundcheck: false,
            spatializer: true,
        },
        DspPreset {
            name: "AutoEQ: AirPods Max".into(),
            category: "AutoEQ".into(),
            preamp_db: -2.6,
            bands_db: [2.0, 1.2, -0.8, -1.2, 0.6, 1.8, 2.4, 1.5, -0.8, 1.0],
            soundcheck: false,
            spatializer: true,
        },
        DspPreset {
            name: "AutoEQ: Sony WH-1000XM5".into(),
            category: "AutoEQ".into(),
            preamp_db: -3.2,
            bands_db: [-3.8, -4.5, -3.2, -1.2, 1.4, 2.2, 3.1, 2.4, 1.2, 0.8],
            soundcheck: false,
            spatializer: false,
        },
        DspPreset {
            name: "AutoEQ: HyperX Cloud II".into(),
            category: "AutoEQ".into(),
            preamp_db: -3.0,
            bands_db: [2.4, 1.5, -1.8, -2.0, 1.2, 0.8, 2.8, -2.5, 1.6, -1.2],
            soundcheck: false,
            spatializer: false,
        },
        DspPreset {
            name: "AutoEQ: SteelSeries Arctis Nova Pro".into(),
            category: "AutoEQ".into(),
            preamp_db: -2.2,
            bands_db: [1.8, 0.8, -1.2, -1.5, 0.5, 1.4, 2.0, -1.8, 0.8, -0.6],
            soundcheck: false,
            spatializer: false,
        },
        DspPreset {
            name: "AutoEQ: Sennheiser HD 650".into(),
            category: "AutoEQ".into(),
            preamp_db: -4.6,
            bands_db: [4.5, 3.2, 1.0, -1.2, -0.6, 0.2, 0.8, 1.5, 1.2, 2.0],
            soundcheck: false,
            spatializer: true,
        },
    ]
}
