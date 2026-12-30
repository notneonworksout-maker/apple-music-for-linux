# Apple Music for Linux

A native **Rust + GTK4 / libadwaita** Apple Music desktop client and terminal suite for Linux under reliability recovery.

**Current goal:** reliable legitimate provider-managed playback and controls first; 120–200 MB total steady-state PSS (daemon, GTK, playback engine and children), with a 200 MB budget, then UI polish. Not a verified release or measured memory claim. We are evaluating WebKitGTK as an Electron alternative; official service/decoder compatibility and actual total PSS must pass before selection.

The default no-developer-account backend controls the official Apple Music web player using standard MPRIS and never starts Electron. See [browser mode and limitations](docs/BROWSER-MODE.md). The optional experimental MusicKit worker requires a developer token provisioned by the app owner through [Apple MusicKit](https://developer.apple.com/musickit/), stored locally in config.toml, and normal user authorization. Do not put tokens or private keys into this repository. There is no token scraping, cookie extraction, origin rewriting or CDM verification bypass in the recovery worker; provider-managed audio is not intercepted for DSP. **Actual Apple Music playback remains unqualified.** See [recovery evidence](docs/RECOVERY-BASELINE.md) and [backend rework](docs/PLAYBACK-BACKEND-REWORK.md).

## Existing architecture (features under qualification)
- **`crates/core` (`am-core`):** Shared Unix socket JSON-RPC 2.0 protocol (`worker.sock`, `daemon.sock`), persistent TOML config, 10-band EQ + AutoEQ profiles, `layout.toml` engine, keybind & scrobbler configs.
- **`crates/theming` (`am-theming`):** 5 built-in themes (*Liquid Glass*, *True OLED*, *Frosted Light*, *visionOS Spatial*, *Warm Vinyl*), Spicetify `color.ini` loader, pure-Rust **Chameleon Mode** album-art color extraction, and live GTK4 CSS generation.
- **`crates/daemon` (`apple-music-daemon`):** Rust backend owning the single authoritative **MPRIS2** service (`org.mpris.MediaPlayer2.apple_music_linux`), `org.applemusic.Linux.Daemon` D-Bus interface, Discord/Vesktop Unix IPC Rich Presence, bundled SQLite play history (`history.db`), and Last.fm / ListenBrainz scrobbling.
- **`shell/` (`worker.js` + `worker.html`):** Experimental provider-managed MusicKit JS worker. Requests HIGH quality; actual stream bitrate unknown. Standard user authorization popup, no audio interception. Custom DSP/FFT disabled for provider-managed audio pending a supported capability.
- **`crates/ui` (`apple-music-ui`):** Native Rust GTK4 + libadwaita UI featuring a strict 84px 3-column `CenterBox` player bar, `160×160` artwork card grids with hover play overlays, `Ctrl+K` Command Palette, Apple TTML + LRCLIB synced lyrics, live FFT visualizer, 4 switchable layouts (`apple-clean`, `spotify-dense`, `focus-lyrics`, `minimal-tiling`), and Hyprland `--mode=island` (`gtk4-layer-shell`).
- **`crates/cli` (`amctl`) & `crates/tui` (`am-tui`):** Scriptable CLI (`status --json`, `waybar`, `search --play`, `eq`, `theme`, `stats`, `export --format json|m3u|csv`) and `ratatui` keyboard-driven TUI with Vim keybindings and live FFT visualizer.
- **`gnome-extension/`:** Expressive GNOME Shell top-bar pill (mini album-art thumbnail, animated equalizer bars, scrolling marquee) with a native iOS-style Now Playing popover over D-Bus.

## Build & Install (Fedora / Linux)

### 1. System Dependencies (Fedora)
```bash
sudo dnf install -y gtk4-devel libadwaita-devel gtk4-layer-shell-devel
```

### 2. Build Rust Workspace & Headless Widevine Worker
```bash
cargo build --release
cd shell && npm install && cd ..
./scripts/install-local.sh
```

### 3. Usage
```bash
apple-music-daemon --backend=browser      # Recovery backend, no Electron
amctl browser open                       # Open Apple's official web player
amctl browser list                       # List exact browser media sessions
# Explicitly select a listed browser with amctl browser select NAME --confirm
apple-music-ui --mode=island --edge=top   # Hyprland Dynamic Island pill
am-tui                                    # Vim-keybound terminal client
amctl status --json                       # Scriptable CLI / Waybar JSON (`amctl waybar`)
./scripts/check-ram.sh --interval 1       # Full process-tree PSS/RSS and CPU sample
```
