# Changelog

## Unreleased — reliability recovery (December 30, 2026)

### Isolated Lumen v4 GTK integration
- Native Cairo CD deck, metallic controls, artwork archive, mixtapes, signal panel, local profile and official Apple Music sign-in launch.
- Explicit media-session confirmation, capability-gated transport, bounded RPC worker and separate fictional visual reference.
- Close-before-swap jewel case motion, reduced/economy motion modes and bounded local preference reads with atomic writes.
- Cache one static deck surface and redraw only the moving case; measured 48 paired offscreen frames, median 50.38 → 18.28 ms, p95 66.85 → 29.39 ms (cloud debug renderer, not hardware FPS).
- Single latest-job image-only artwork loader for confirmed Apple page: HTTPS approved image path, no redirects, bounded 2 MiB transfer and 2048px dimensions, 384px thumbnail, discards stale results; no real service image fetched during tests.
- Browser choice is bound to its exact observed name rather than a reused row index; unverified source explicitly labeled.
- Guarded Lumen controls and disconnect carry an opaque per-selection ID checked under the daemon selection lock; same-name replacement cannot accept an old UI command. Seeking also checks the observed track ID. The frontend expires undelivered commands after 750ms instead of replaying queued clicks, and limits the pending queue to one.
- Compiled native renderer and inspected 1440×900 offscreen deck/profile PNGs; no actual live GTK/playback or total PSS qualification yet.

### Native preview preparation
- Three archive views (Wave/Shelf/Terminal) and reference-only text search; editable local cassette label and side, actual local listening diary with no fake plays.
- Keyboard focus navigation, guarded keyboard/rotary volume and seek, configurable 30/60/120 animation targets and reduced motion; economy first-run default and no frame-clock work while minimized.
- Local SQLite history accepts only qualifying observed progress from confirmed Apple-page sessions, with separate tables from legacy history; no remote submission.
- Original Lumen SVG icon; versioned, checksum-verifying user-local preview package and GNOME launcher, previous version retained and no app launch during install.

### Default no-developer backend
- Rust daemon and minimal native GTK controller operate on an explicit, pinned browser MPRIS selection; no default Electron child or duplicate MPRIS service.
- Exact source and capability checks for play, pause, next, previous, seek and volume; stale D-Bus owner, other-page source, missing track and malformed metadata fail closed.
- Explicit confirmation for browser selection; no native catalog/queue claims where the provider does not support them.
- The launcher waits for RPC readiness instead of process-name guessing and never kills a different daemon mode.

### Reliability and resource management
- Bounded IPC request/response sizes, correlation, pending commands, optional worker queue and concurrent accepted clients; latest-snapshot coalescing.
- Selection-generation guards, worker retirement, orderly child shutdown and single-instance socket ownership.
- Complete identified browser subtree PSS measurement, reused/missing PID rejection, sustained 200 MB decimal gate.
- Offline native daemon diagnostic, separate from actual browser/GTK/playback measurements.

### Validation
- 82 controlled checks passed: 14 Node, 17 Python, 35 daemon Rust, 5 core Rust and 11 native UI Rust. A separate 48-pair render timing check was run explicitly.
- One Node named Unix-listener integration test explicitly skipped in the restricted cloud; anonymous peer/socketpair tests passed instead.
- Actual MPRIS wire decoder/dispatcher and owner-replacement exercised with an isolated synthetic D-Bus peer, not a live browser.
- Native GTK, Rust daemon and CLI debug binaries compiled and linked using the isolated GTK development sysroot; static dependency check resolved all libraries.
- Live Apple Music login/streaming, real browser media-session compatibility, GTK runtime, sustained total PSS and hardware qualification remain outstanding.
