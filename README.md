# Lumen Music for Linux

Native Rust + GTK4 / libadwaita desktop client under reliability recovery.

**Current candidate:** an independent, no-developer-account controller for Apple's official web player. Apple Music sign-in, catalog, queue and actual streaming remain in the supported browser. The default backend does not start Electron or a duplicate media session. It is **not yet a full native streaming replacement**, and live service compatibility is not qualified.

The resource target is 120–200 MB total measured steady-state PSS, including daemon, GTK, browser/playback engine and all identified children. The target has not been met or measured end-to-end yet. An offline diagnostic of the Rust daemon alone is approximately 6 MiB PSS; this excludes GTK, browser and playback.

The Lumen integration candidate implements the owner’s v4 tactile instrument design in native GTK/Cairo. The compiled native renderer provides the optical deck, reference collection, archive, mixtapes, signal screen and local profile/connection settings. It shares the backend’s typed status and capability contract. The fictional cover/track collection is explicitly a visual demonstration, not Apple Music library data. The stock GTK controller is retained as an alternate mode. Browser-managed sign-in, account management and real playback are unchanged; the app never asks for Apple credentials. Native catalog/queue, lyrics and signal meters are not provided by this backend.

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
apple-music-ui --mode=lumen # use --mode=browser for the stock controller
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

## Lumen snapshot and runtime qualification

```sh
apple-music-ui --snapshot-lumen=deck.png --snapshot-fixture
apple-music-ui --snapshot-lumen=profile.png --snapshot-profile
```

These snapshots use the same Cairo renderer as the GTK drawing widget, without opening a display or connecting to Apple. They prove the compiled layout renders, not authenticated playback, live GTK interaction or the 200 MB total PSS target. The account panel only stores a local nickname and motion preference; actual Apple account management opens the official website. No paid Apple developer account is required.

## Precompiled GNOME preview

The preview package includes three release binaries, an original Lumen icon and
a checksummed installer. It installs only under the user's data directory,
keeps previous releases and desktop entries for rollback, and neither starts
the app nor changes settings, history, packages or GNOME extensions. The app
menu entry is **Lumen Music**. After opening the candidate, use Apple Sign In,
authenticate only in the official web browser, select active media session in
the Lumen profile, and confirm it. Live service compatibility remains to be
validated; if an incompatible old daemon is running, close it normally first.

The archive has Wave, Shelf and Terminal views and reference-only search.
The cassette workshop saves local labels independent of Apple playlists.
Listening history displays locally observed, verified browser progress,
not fabricated play counts or scrobbled activity. See
[product architecture and limitations](docs/PRODUCT-ARCHITECTURE.md).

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
