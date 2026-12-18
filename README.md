# Apple Music for Linux

A lightweight, native **Rust + GTK4 / libadwaita** Apple Music desktop client and terminal suite for Linux, powered by a stripped headless **CastLabs Electron (`+wvcus`) Widevine** audio-only worker.

## Architecture
- **`crates/core` (`am-core`):** Shared Unix socket JSON-RPC 2.0 protocol (`worker.sock`, `daemon.sock`), persistent TOML config, 10-band EQ + AutoEQ profiles, `layout.toml` engine, keybind & scrobbler configs.
- **`crates/theming` (`am-theming`):** 5 built-in themes (*Liquid Glass*, *True OLED*, *Frosted Light*, *visionOS Spatial*, *Warm Vinyl*), Spicetify `color.ini` loader, pure-Rust **Chameleon Mode** album-art color extraction, and live GTK4 CSS generation.
- **`crates/daemon` (`apple-music-daemon`):** Ultra-lightweight Rust backend (~6 MB PSS) owning the single authoritative **MPRIS2** service (`org.mpris.MediaPlayer2.apple_music_linux`), `org.applemusic.Linux.Daemon` D-Bus interface, Discord/Vesktop Unix IPC Rich Presence, bundled SQLite play history (`history.db`), and Last.fm / ListenBrainz scrobbling.
- **`shell/` (`worker.js` + `worker.html`):** Headless audio-only CastLabs Electron worker running `MusicKit JS v3` locked to HIGH (256 kbps AAC) with a 48 kHz Web Audio API DSP chain (`Preamp -> 10-band EQ -> Sound Check compressor -> HRTF binaural spatializer -> Smart Crossfade -> AnalyserNode FFT`). Opens a temporary Apple ID sign-in window only during `auth.login`, then destroys it immediately.
- **`crates/ui` (`apple-music-ui`):** Native Rust GTK4 + libadwaita UI (~125 MB total PSS with daemon) featuring a strict 84px 3-column `CenterBox` player bar, `160×160` artwork card grids with hover play overlays, `Ctrl+K` Command Palette, Apple TTML + LRCLIB synced lyrics, live FFT visualizer, 4 switchable layouts (`apple-clean`, `spotify-dense`, `focus-lyrics`, `minimal-tiling`), and Hyprland `--mode=island` (`gtk4-layer-shell`).
- **`crates/cli` (`amctl`) & `crates/tui` (`am-tui`):** Scriptable CLI (`status --json`, `waybar`, `search --play`, `eq`, `theme`, `stats`, `export --format json|m3u|csv`) and `ratatui` keyboard-driven TUI with Vim keybindings and live FFT visualizer.
- **`gnome-extension/`:** Expressive GNOME Shell top-bar pill (mini album-art thumbnail, animated equalizer bars, scrolling marquee) with a native iOS-style Now Playing popover over D-Bus.

## Build & Install (Fedora / Linux)

### 1. System Dependencies (Fedora)
```bash
sudo dnf install -y python3 gtk4-devel libadwaita-devel gtk4-layer-shell-devel
```

### 2. Build Rust Workspace & Headless Widevine Worker
```bash
cargo build --release
cd shell && npm install && cd ..
./scripts/install-local.sh
```

### 3. Usage
```bash
apple-music-linux                         # Launch daemon + native GTK4 UI
apple-music-ui --mode=island --edge=top   # Hyprland Dynamic Island pill
am-tui                                    # Vim-keybound terminal client
amctl status --json                       # Scriptable CLI / Waybar JSON (`amctl waybar`)
./scripts/check-ram.sh                    # Live PSS / RSS memory breakdown
```
