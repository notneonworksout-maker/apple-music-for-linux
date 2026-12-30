# Apple Music for Linux

Native Rust + GTK4 / libadwaita desktop client under reliability recovery.

**Current candidate:** an independent, no-developer-account controller for Apple's official web player. Apple Music sign-in, catalog, queue and actual streaming remain in the supported browser. The default backend does not start Electron or a duplicate media session. It is **not yet a full native streaming replacement**, and live service compatibility is not qualified.

The resource target is 120–200 MB total measured steady-state PSS, including daemon, GTK, browser/playback engine and all identified children. The target has not been met or measured end-to-end yet. An offline diagnostic of the Rust daemon alone is approximately 6 MiB PSS; this excludes GTK, browser and playback.

The independent Lumen native design is integrated separately on the feature/lumen-v4-native branch. This recovery branch retains the stock GTK controller to validate real operations, and exposes the versioned guarded Lumen RPC contract and local-only verified listening observations. The earlier UI and experimental authorized-provider integration are preserved, but their advanced features are not claimed in default browser mode.

## Build the browser-control candidate (Fedora / Linux)

```sh
sudo dnf install gtk4-devel libadwaita-devel gtk4-layer-shell-devel
cargo build --release --locked -p apple-music-daemon -p apple-music-ui -p amctl
./scripts/install-local.sh
```

No npm/Electron worker installation is required for this default mode. The local install script writes under the user's home and is not needed for cloud tests.

Launch `apple-music-linux` or run the daemon and controller manually:

```sh
apple-music-daemon --backend=browser
apple-music-ui --mode=browser
```

The functional GTK controller opens the official site on explicit request, discovers supported browser media sessions, requires the user to confirm the active session, and controls only supported standard MPRIS operations. If the browser does not report an Apple Music media URL, the UI marks the selection as unverified. If a different page is reported or the D-Bus owner changes, commands fail closed. The browser continues to own playback when the controller is cleared.

CLI equivalent:

```sh
amctl browser open
amctl browser list
# Replace NAME with the exact listed session and confirm it is Apple Music.
amctl browser select NAME --confirm
amctl browser status
amctl toggle
amctl browser clear
```

## Verify and measure

```sh
./scripts/verify-recovery.sh
apple-music-daemon --diagnostic-no-session
# On safe, repaired hardware after selecting the browser and starting authorized playback:
./scripts/check-ram.sh --browser-pid PID --interval 2 --qualify-samples 30 --json
```

See [browser mode and limitations](docs/BROWSER-MODE.md), [recovery baseline](docs/RECOVERY-BASELINE.md), [backend architecture](docs/PLAYBACK-BACKEND-REWORK.md) and [change log](CHANGELOG.md).

## Optional provider integration

The preserved experimental MusicKit worker requires an app-owned developer token provisioned through [Apple MusicKit](https://developer.apple.com/musickit/), normal user authorization, and a compatible supported media runtime. It is disabled by default. Never commit developer tokens, private keys or user credentials. Provider-dependent native catalog/library, DSP, FFT, lyrics, advanced layouts, integrations and queue features must be separately qualified rather than treated as functional in browser mode. The current cloud environment has no functioning graphical browser session; no live Apple Music stream has been tested.
