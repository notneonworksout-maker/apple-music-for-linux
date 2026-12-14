use anyhow::Result;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ThemeKind {
    LiquidGlass,
    TrueOled,
    FrostedLight,
    VisionSpatial,
    WarmVinyl,
}

impl Default for ThemeKind {
    fn default() -> Self {
        Self::LiquidGlass
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThemePalette {
    pub name: String,
    pub subtitle: String,
    pub kind: ThemeKind,
    pub is_light: bool,
    pub corner_radius: u8,
    pub text: String,
    pub subtext: String,
    pub main: String,
    pub sidebar: String,
    pub player: String,
    pub card: String,
    pub accent: String,
    pub button_active: String,
    pub selected_row: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FontPreset {
    pub id: String,
    pub name: String,
    pub css: String,
}

pub fn builtin_fonts() -> Vec<FontPreset> {
    vec![
        FontPreset {
            id: "apple-ui".into(),
            name: "SF / System UI".into(),
            css: "-apple-system, BlinkMacSystemFont, 'SF Pro Display', 'Cantarell', system-ui, sans-serif".into(),
        },
        FontPreset {
            id: "inter".into(),
            name: "Inter Clean".into(),
            css: "'Inter', 'Noto Sans', system-ui, sans-serif".into(),
        },
        FontPreset {
            id: "editorial".into(),
            name: "Editorial Serif".into(),
            css: "'New York', 'Georgia', 'Liberation Serif', serif".into(),
        },
        FontPreset {
            id: "geometric".into(),
            name: "Geometric Sans".into(),
            css: "'Plus Jakarta Sans', 'Outfit', 'DejaVu Sans', sans-serif".into(),
        },
        FontPreset {
            id: "mono".into(),
            name: "JetBrains Mono".into(),
            css: "'JetBrains Mono', 'Fira Code', 'DejaVu Sans Mono', monospace".into(),
        },
    ]
}

fn sanitize_font(css: &str) -> String {
    let cleaned: String = css
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | ',' | '-' | '\'' | '"' | '_'))
        .collect();
    if cleaned.trim().is_empty() {
        "-apple-system, BlinkMacSystemFont, system-ui, sans-serif".into()
    } else {
        cleaned
    }
}

impl ThemePalette {
    /// 1. iOS 26 Liquid Glass — Flagship translucent glass with living album-art glow
    pub fn liquid_glass() -> Self {
        Self {
            name: "Liquid Glass".into(),
            subtitle: "iOS 26 frosted glass, specular rims & ambient album glow".into(),
            kind: ThemeKind::LiquidGlass,
            is_light: false,
            corner_radius: 16,
            text: "#ffffff".into(),
            subtext: "#c7c7cc".into(),
            main: "#121216".into(),
            sidebar: "#17171d".into(),
            player: "#1c1c24".into(),
            card: "#24242e".into(),
            accent: "#fa233b".into(),
            button_active: "#ff4f64".into(),
            selected_row: "#30303c".into(),
        }
    }

    /// 2. True OLED Midnight — Pitch-black #000000 canvas for OLED contrast
    pub fn true_oled() -> Self {
        Self {
            name: "True OLED".into(),
            subtitle: "Pure #000000 pitch-black OLED canvas with crisp hairline rims".into(),
            kind: ThemeKind::TrueOled,
            is_light: false,
            corner_radius: 14,
            text: "#ffffff".into(),
            subtext: "#98989f".into(),
            main: "#000000".into(),
            sidebar: "#050507".into(),
            player: "#08080a".into(),
            card: "#111114".into(),
            accent: "#fa233b".into(),
            button_active: "#ff455b".into(),
            selected_row: "#1c1c20".into(),
        }
    }

    /// 3. macOS Frosted Light — Crisp pearl-white Apple Music light theme
    pub fn frosted_light() -> Self {
        Self {
            name: "Frosted Light".into(),
            subtitle: "Bright macOS pearl glass, airy contrast & crimson accents".into(),
            kind: ThemeKind::FrostedLight,
            is_light: true,
            corner_radius: 14,
            text: "#1d1d1f".into(),
            subtext: "#6e6e73".into(),
            main: "#f5f5f7".into(),
            sidebar: "#ececef".into(),
            player: "#ffffff".into(),
            card: "#ffffff".into(),
            accent: "#fa233b".into(),
            button_active: "#d60017".into(),
            selected_row: "#e2e2e7".into(),
        }
    }

    /// 4. visionOS Spatial — Smoked spatial glass with luminous indigo-cyan rims
    pub fn vision_spatial() -> Self {
        Self {
            name: "visionOS Spatial".into(),
            subtitle: "Smoked obsidian glass, luminous top rims & spatial 3D elevation".into(),
            kind: ThemeKind::VisionSpatial,
            is_light: false,
            corner_radius: 20,
            text: "#f5f7ff".into(),
            subtext: "#a5aec9".into(),
            main: "#141622".into(),
            sidebar: "#191c2b".into(),
            player: "#1e2235".into(),
            card: "#252a40".into(),
            accent: "#5ac8fa".into(),
            button_active: "#8be0ff".into(),
            selected_row: "#313854".into(),
        }
    }

    /// 5. Studio Warm Vinyl — Espresso-charcoal & champagne gold for late-night listening
    pub fn warm_vinyl() -> Self {
        Self {
            name: "Warm Vinyl".into(),
            subtitle: "Rich espresso-charcoal & champagne gold studio warmth".into(),
            kind: ThemeKind::WarmVinyl,
            is_light: false,
            corner_radius: 14,
            text: "#f5efe6".into(),
            subtext: "#b5a898".into(),
            main: "#171412".into(),
            sidebar: "#1e1916".into(),
            player: "#231d19".into(),
            card: "#2c241f".into(),
            accent: "#e5b869".into(),
            button_active: "#f4cf88".into(),
            selected_row: "#3a3029".into(),
        }
    }

    /// Generates 240Hz-optimized, playlist-safe Apple Music CSS for this theme + chosen font.
    pub fn to_apple_music_css(&self, font_css: &str) -> String {
        let font = sanitize_font(font_css);
        let r = self.corner_radius;
        let rim = if self.is_light {
            "rgba(0, 0, 0, 0.08)"
        } else {
            "rgba(255, 255, 255, 0.14)"
        };
        let top_highlight = if self.is_light {
            "rgba(255, 255, 255, 0.9)"
        } else {
            "rgba(255, 255, 255, 0.2)"
        };

        let kind_css = match self.kind {
            ThemeKind::LiquidGlass => format!(
                r#"
#scrollable-page, .web-chrome, .page-container, .application-wrapper {{
  background: rgba(18, 18, 24, 0.64) !important;
}}
.navigation, .web-navigation, [data-testid="navigation"] {{
  background: linear-gradient(180deg, rgba(24,24,32,0.88) 0%, rgba(16,16,22,0.92) 100%) !important;
  border-right: 1px solid {rim} !important;
}}
.chrome-player, amp-chrome-player {{
  background: rgba(26, 26, 36, 0.86) !important;
  border-bottom: 1px solid rgba(255,255,255,0.18) !important;
  box-shadow: inset 0 1px 0 {top_highlight}, 0 8px 24px rgba(0,0,0,0.32) !important;
}}
"#
            ),
            ThemeKind::TrueOled => format!(
                r#"
html, body, #scrollable-page, .web-chrome, .page-container, .application-wrapper {{
  background: #000000 !important;
}}
.navigation, .web-navigation, [data-testid="navigation"] {{
  background: #050507 !important;
  border-right: 1px solid rgba(255,255,255,0.09) !important;
}}
.chrome-player, amp-chrome-player {{
  background: #08080a !important;
  border-bottom: 1px solid rgba(255,255,255,0.1) !important;
}}
"#
            ),
            ThemeKind::FrostedLight => format!(
                r#"
html, body, #scrollable-page, .web-chrome, .page-container, .application-wrapper {{
  background: rgba(245, 245, 247, 0.94) !important;
  color: #1d1d1f !important;
}}
.navigation, .web-navigation, [data-testid="navigation"] {{
  background: #ececef !important;
  border-right: 1px solid rgba(0,0,0,0.08) !important;
}}
.chrome-player, amp-chrome-player {{
  background: rgba(255, 255, 255, 0.94) !important;
  border-bottom: 1px solid rgba(0,0,0,0.08) !important;
  box-shadow: 0 4px 16px rgba(0,0,0,0.06) !important;
}}
"#
            ),
            ThemeKind::VisionSpatial => format!(
                r#"
#scrollable-page, .web-chrome, .page-container, .application-wrapper {{
  background: linear-gradient(150deg, rgba(20,22,34,0.78) 0%, rgba(14,16,26,0.86) 100%) !important;
}}
.navigation, .web-navigation, [data-testid="navigation"] {{
  background: rgba(25, 28, 43, 0.9) !important;
  border-right: 1px solid rgba(90, 200, 250, 0.22) !important;
}}
.chrome-player, amp-chrome-player {{
  background: rgba(30, 34, 53, 0.88) !important;
  border-bottom: 1px solid rgba(90, 200, 250, 0.26) !important;
  box-shadow: inset 0 1px 0 rgba(255,255,255,0.24), 0 10px 28px rgba(0,0,0,0.38) !important;
}}
"#
            ),
            ThemeKind::WarmVinyl => format!(
                r#"
#scrollable-page, .web-chrome, .page-container, .application-wrapper {{
  background: linear-gradient(160deg, rgba(23,20,18,0.88) 0%, rgba(16,13,11,0.94) 100%) !important;
}}
.navigation, .web-navigation, [data-testid="navigation"] {{
  background: #1e1916 !important;
  border-right: 1px solid rgba(229, 184, 105, 0.16) !important;
}}
.chrome-player, amp-chrome-player {{
  background: #231d19 !important;
  border-bottom: 1px solid rgba(229, 184, 105, 0.2) !important;
}}
"#
            ),
        };

        format!(
            r#"/* Apple Music for Linux — {name} */
:root, body, amp-chrome-player, .application-wrapper {{
  --amfl-text: {text};
  --amfl-subtext: {subtext};
  --amfl-main: {main};
  --amfl-sidebar: {sidebar};
  --amfl-player: {player};
  --amfl-card: {card};
  --amfl-accent: {accent};
  --amfl-button-active: {button_active};
  --amfl-selected-row: {selected_row};
  --amfl-radius: {r}px;

  --pageBG: transparent !important;
  --systemPrimary: {text} !important;
  --systemSecondary: {subtext} !important;
  --systemTertiary: {subtext} !important;
  --keyColor: {accent} !important;
  --keyColor-rollover: {button_active} !important;
  --keyColor-pressed: {button_active} !important;
  --playerBackground: {player} !important;
  --playerLCDBGFill: {card} !important;
  --sidebar: {sidebar} !important;
  --sidebarSelectedState: {selected_row} !important;
  --genericJoeColor: {card} !important;
  --shelfBackdrop: transparent !important;
  --footerBg: transparent !important;
  --modalBGColor: {card} !important;
}}

html, body, button, select, h1, h2, h3, h4, p, span, a {{
  font-family: {font} !important;
  -webkit-font-smoothing: antialiased !important;
  text-rendering: optimizeLegibility !important;
}}

button, a, .navigation-item, .songs-list-row, .product-lockup {{
  user-select: none !important;
  -webkit-user-select: none !important;
}}

*:focus:not(:focus-visible) {{
  outline: none !important;
  box-shadow: none !important;
}}

/* Hide all web-player & "Open in Apple Music" upsells */
.web-navigation__native-upsell,
[data-testid="native-upsell"],
[data-testid*="native-cta"],
[data-testid*="open-in-music"],
.native-upsell,
.native-cta,
.upsell-banner,
.open-in-music-button,
a[href^="music://"],
a[href^="itmss://"] {{
  display: none !important;
}}

/* 240Hz GPU-isolated sidebar scrolling */
.navigation, .web-navigation, [data-testid="navigation"] {{
  contain: layout style paint !important;
  transform: translate3d(0, 0, 0) !important;
  will-change: scroll-position !important;
}}

.navigation-item,
.navigation-items__list-item,
[data-testid="navigation-item"] {{
  border-radius: 10px !important;
  transition: background-color 0.14s ease !important;
}}

.navigation-item:hover,
.navigation-item.active,
.songs-list-row:hover {{
  background-color: {selected_row}cc !important;
}}

.navigation-item.active,
.navigation-item.active svg {{
  color: {accent} !important;
}}

/* Dynamic spring physics on interactive icons & album covers */
.navigation-item svg, .web-navigation svg {{
  transition: transform 0.18s cubic-bezier(0.22, 1, 0.36, 1) !important;
}}
.navigation-item:hover svg {{
  transform: scale(1.12) !important;
}}

.product-lockup__artwork,
.artwork-component,
.album-header-metadata__artwork {{
  border-radius: {r}px !important;
  will-change: transform !important;
  transition: transform 0.2s cubic-bezier(0.22, 1, 0.36, 1), box-shadow 0.2s ease !important;
  box-shadow: 0 10px 24px rgba(0, 0, 0, 0.32), inset 0 1px 0 {top_highlight} !important;
}}

.amfl-3d-active {{
  box-shadow: 0 22px 44px rgba(0, 0, 0, 0.5), 0 0 22px {accent}44, inset 0 1px 0 {top_highlight} !important;
}}

::-webkit-scrollbar {{
  width: 6px;
  height: 6px;
}}
::-webkit-scrollbar-track {{
  background: transparent;
}}
::-webkit-scrollbar-thumb {{
  background: {rim};
  border-radius: 999px;
}}
::-webkit-scrollbar-thumb:hover {{
  background: {accent};
}}

{kind_css}
"#,
            name = self.name,
            text = self.text,
            subtext = self.subtext,
            main = self.main,
            sidebar = self.sidebar,
            player = self.player,
            card = self.card,
            accent = self.accent,
            button_active = self.button_active,
            selected_row = self.selected_row,
        )
    }

    /// Generates native GTK4 + libadwaita CSS piped directly into `gtk4::CssProvider`,
    /// supporting Chameleon Mode accent overrides and Hyprland compositor transparency.
    pub fn to_gtk4_css(
        &self,
        font_css: &str,
        chameleon_accent: Option<&str>,
        window_opacity: f64,
    ) -> String {
        let font = sanitize_font(font_css);
        let accent = chameleon_accent.unwrap_or(&self.accent);
        let alpha = window_opacity.clamp(0.15, 1.0);
        let (mr, mg, mb) = parse_hex_tuple(&self.main).unwrap_or((18, 18, 22));
        let (sr, sg, sb) = parse_hex_tuple(&self.sidebar).unwrap_or((23, 23, 29));
        let (pr, pg, pb) = parse_hex_tuple(&self.player).unwrap_or((28, 28, 36));
        let (cr, cg, cb) = parse_hex_tuple(&self.card).unwrap_or((36, 36, 46));
        let r = self.corner_radius;

        format!(
            r#"
@define-color accent_color {accent};
@define-color accent_bg_color {accent};
@define-color accent_fg_color #ffffff;
@define-color window_bg_color rgba({mr}, {mg}, {mb}, {alpha:.2});
@define-color window_fg_color {text};
@define-color view_bg_color rgba({mr}, {mg}, {mb}, {alpha:.2});
@define-color view_fg_color {text};
@define-color headerbar_bg_color rgba({pr}, {pg}, {pb}, {alpha:.2});
@define-color card_bg_color rgba({cr}, {cg}, {cb}, 0.82);

window, .amfl-window {{
    background-color: rgba({mr}, {mg}, {mb}, {alpha:.2});
    color: {text};
    font-family: {font};
    transition: background-color 420ms ease, color 300ms ease;
}}

window.amfl-transparent {{
    background-color: rgba({mr}, {mg}, {mb}, {alpha:.2});
}}

.amfl-sidebar {{
    background-color: rgba({sr}, {sg}, {sb}, {alpha:.2});
    border-right: 1px solid alpha({text}, 0.10);
    padding: 8px;
}}

.amfl-player-bar {{
    background-color: rgba({pr}, {pg}, {pb}, 0.90);
    border-top: 1px solid alpha({text}, 0.14);
    padding: 10px 16px;
    transition: background-color 420ms ease;
}}

.amfl-card {{
    background-color: rgba({cr}, {cg}, {cb}, 0.78);
    border-radius: {r}px;
    border: 1px solid alpha({text}, 0.12);
    padding: 12px;
}}

.amfl-accent-btn {{
    background-color: {accent};
    color: #ffffff;
    border-radius: 999px;
    font-weight: 700;
    transition: background-color 350ms ease;
}}

.amfl-dim {{
    color: {subtext};
}}

.amfl-lyric-line {{
    font-size: 20px;
    font-weight: 600;
    color: alpha({text}, 0.38);
    padding: 6px 12px;
    transition: color 220ms ease, font-size 220ms ease;
}}

.amfl-lyric-active {{
    font-size: 26px;
    font-weight: 800;
    color: {accent};
}}

.amfl-island {{
    background-color: rgba({pr}, {pg}, {pb}, 0.92);
    border-radius: 999px;
    border: 1px solid alpha({accent}, 0.55);
    padding: 6px 14px;
    box-shadow: 0 10px 28px rgba(0, 0, 0, 0.50);
}}

.amfl-dense row {{
    padding-top: 2px;
    padding-bottom: 2px;
}}

.amfl-palette {{
    background-color: rgba({cr}, {cg}, {cb}, 0.96);
    border-radius: 16px;
    border: 1px solid alpha({accent}, 0.45);
    padding: 14px;
}}
"#,
            text = self.text,
            subtext = self.subtext,
        )
    }

    /// Parses a Spicetify `color.ini` file into one or more `ThemePalette` schemes.
    pub fn parse_spicetify_ini(content: &str, source_label: &str) -> Result<Vec<Self>> {
        if content.len() > 65_536 {
            anyhow::bail!("Spicetify color.ini exceeds 64 KB safety limit");
        }
        let mut sections: Vec<(String, std::collections::HashMap<String, String>)> = Vec::new();
        let mut cur_name: Option<String> = None;
        let mut cur_map = std::collections::HashMap::new();

        for raw in content.lines() {
            let line = raw.split(';').next().unwrap_or("").trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') {
                if let Some(n) = cur_name.take() {
                    sections.push((n, std::mem::take(&mut cur_map)));
                }
                cur_name = Some(line[1..line.len() - 1].trim().to_string());
                continue;
            }
            if let Some((k, v)) = line.split_once('=') {
                let key = k.trim().to_lowercase();
                let clean: String = v
                    .trim()
                    .trim_start_matches('#')
                    .chars()
                    .take_while(|c| c.is_ascii_hexdigit())
                    .collect();
                if clean.len() == 6 {
                    cur_map.insert(key, format!("#{clean}"));
                }
            }
        }
        if let Some(n) = cur_name {
            sections.push((n, cur_map));
        }

        let base = Self::liquid_glass();
        let mut out = Vec::new();
        for (name, map) in sections {
            out.push(Self {
                name,
                subtitle: format!("Spicetify ({source_label})"),
                kind: ThemeKind::LiquidGlass,
                is_light: false,
                corner_radius: 14,
                text: map.get("text").cloned().unwrap_or_else(|| base.text.clone()),
                subtext: map
                    .get("subtext")
                    .cloned()
                    .unwrap_or_else(|| base.subtext.clone()),
                main: map.get("main").cloned().unwrap_or_else(|| base.main.clone()),
                sidebar: map
                    .get("sidebar")
                    .cloned()
                    .unwrap_or_else(|| base.sidebar.clone()),
                player: map
                    .get("player")
                    .or_else(|| map.get("sidebar"))
                    .cloned()
                    .unwrap_or_else(|| base.player.clone()),
                card: map.get("card").cloned().unwrap_or_else(|| base.card.clone()),
                accent: map
                    .get("button")
                    .or_else(|| map.get("accent"))
                    .cloned()
                    .unwrap_or_else(|| base.accent.clone()),
                button_active: map
                    .get("button-active")
                    .or_else(|| map.get("button"))
                    .cloned()
                    .unwrap_or_else(|| base.button_active.clone()),
                selected_row: map
                    .get("selected-row")
                    .or_else(|| map.get("card"))
                    .cloned()
                    .unwrap_or_else(|| base.selected_row.clone()),
            });
        }
        Ok(out)
    }
}

pub fn parse_hex_tuple(hex: &str) -> Option<(u8, u8, u8)> {
    let clean = hex.trim().trim_start_matches('#');
    if clean.len() < 6 {
        return None;
    }
    let r = u8::from_str_radix(&clean[0..2], 16).ok()?;
    let g = u8::from_str_radix(&clean[2..4], 16).ok()?;
    let b = u8::from_str_radix(&clean[4..6], 16).ok()?;
    Some((r, g, b))
}

/// Extracts a vibrant dominant accent hex (`#rrggbb`) from raw RGB/RGBA image pixels for Chameleon Mode.
pub fn extract_chameleon_hex(pixels: &[u8], stride_channels: usize) -> Option<String> {
    if stride_channels < 3 || pixels.len() < stride_channels {
        return None;
    }
    let mut best_r: u64 = 0;
    let mut best_g: u64 = 0;
    let mut best_b: u64 = 0;
    let mut weight_sum: u64 = 0;

    let step = (pixels.len() / stride_channels / 1024).max(1) * stride_channels;
    let mut i = 0;
    while i + 2 < pixels.len() {
        let r = pixels[i];
        let g = pixels[i + 1];
        let b = pixels[i + 2];
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let sat = max.saturating_sub(min);
        // Prefer vibrant, readable accent colors (skip near-black and near-white)
        if max > 60 && min < 220 && sat > 28 {
            let w = (sat as u64) * (sat as u64);
            best_r += (r as u64) * w;
            best_g += (g as u64) * w;
            best_b += (b as u64) * w;
            weight_sum += w;
        }
        i += step;
    }

    if weight_sum == 0 {
        return None;
    }
    let r = (best_r / weight_sum).min(255) as u8;
    let g = (best_g / weight_sum).min(255) as u8;
    let b = (best_b / weight_sum).min(255) as u8;
    Some(format!("#{r:02x}{g:02x}{b:02x}"))
}

pub fn validate_theme_count(themes: &[ThemePalette]) -> Result<()> {
    if themes.len() != 5 {
        anyhow::bail!("Expected 5 flagship themes");
    }
    Ok(())
}
