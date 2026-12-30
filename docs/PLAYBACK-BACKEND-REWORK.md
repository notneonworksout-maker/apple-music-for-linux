# Playback backend rework: 120–200 MB total PSS
2026-12-30 — owner requirement, 200 MB maximum during normal steady-state use.

## Decision
Keep Rust and GTK4 for the desktop shell and a lean Rust daemon. Decouple
playback behind the existing JSON-RPC transport and a small capability/status
contract, so the UI does not care which legitimate playback engine supplies it.
Do not assume that replacing Electron alone saves enough: the web engine,
licensed decoder, audio service, network child, JS and artwork still have
real memory costs. Keep main untouched until a candidate meets the gates.

## Candidates in order
1. **Direct WebKitGTK web view** (not an extra Tauri frontend): the natural
   GTK/Linux candidate, shares platform libraries. WebKitGTK exposes EME only
   when compiled with encrypted media support; that does not establish an
   authorized compatible CDM or Apple Music support. Test standard capabilities
   on the actual distro, then use only documented Apple authorization and
   sanctioned playback. Reject if that fails.
   [WebKitGTK EME settings](https://webkitgtk.org/reference/webkit2gtk/stable/property.Settings.enable-encrypted-media.html).
2. **Supported system browser + MusicKit on the Web** as reference and possible
   backend: use our own valid developer token and user-authorized standard
   MusicKit JS web app or Apple's official web player as appropriate. Don't
   scrape, intercept credentials or private pages, or rewrite origins. A
   preexisting browser can reduce marginal cost, but full attributable cost
   must be reported; it cannot hide a memory-budget violation.
   [Apple MusicKit](https://developer.apple.com/musickit/),
   [user authorization](https://developer.apple.com/documentation/applemusicapi/user-authentication-for-musickit).
3. **Qt WebEngine or CEF**: possible licensed Chromium embedding instead of
   Electron; Qt documents DRM support when a supported CDM and codec build
   are available. Still Chromium multi-process, may not meet the goal; no
   claim of support or lower PSS until measured.
   [Qt WebEngine features](https://doc.qt.io/qt-6.10/qtwebengine-features.html).
4. **Tauri**: does not solve the streaming engine problem. On Linux Tauri
   embeds WebKitGTK. Since the user already has a native GTK UI, a whole Tauri
   rewrite is not the first choice.
   [Tauri process model](https://v2.tauri.app/concept/process-model/).
5. **Pure native Rust API client** for catalog/library/control where supported.
   Apple's developer APIs support metadata and authenticated service actions,
   not an arbitrary native Linux protected audio decoder. Do not invent
   unsupported playback, circumvent the service or extract protected media.

## Memory acceptance and usability
Proposed engineering allocations, NOT measured: daemon 10 MB; GTK shell 45 MB;
artwork/UI cache 15 MB; playback engine/children 110 MB; 20 MB headroom.
Target 120–180 MB and hard budget 200 MB total steady-state PSS (using the
user's requested MB interpreted as decimal, raw KiB reported for clarity).
Measure total process tree on real Linux; for external shared browser both
incremental and full attributed cost. Report p50/p95/max over 15-minute
authorized playback, cold startup, paused, background window closed, and
long scrolling. Missing PSS is unknown, never substituted by RSS.
Measure peak separately, reduce transient spikes. Test reliable login/play/
pause/seek/queue, transition across tracks, library and search, suspend/
resume and failed network, no stale requests/duplicate timers/worker
orphans. Keep controls responsive; no visual downgrades to audio quality,
no fabricated codec or RAM numbers. Audio-free synthetic tests first;
actual service validation only with user-authorized access.

## Capability probe
`tests/backend-capabilities.html` performs local standard browser feature
checks: secure context, AAC type support, MSE and standard EME capability
query. It downloads no music, creates no MediaKeys/session/license request,
does not sign in, and uses no external network. A positive EME query is only
a platform capability; it never proves Apple Music authorization or playback.
The probe can run in an authorized browser or candidate embedded view. The
full backend gate is still official service compatibility plus measured
total PSS. No cloud WebKitGTK runtime is presently installed.

## Implementation order
- Establish bounded command/response ownership and deterministic shutdown.
- Add backend capability reporting and separate service-independent tests;
  open no playback engine unnecessarily while browsing.
- Keep native GTK and bounded artwork thumbnails/cache, only active
  visualizer, one authoritative MPRIS actor, and lazy optional features.
- Compare candidates using the same local probe and full-tree resource
  accounting. Choose a backend only if it is supported and passes the budget.
- If no authorized engine passes 200 MB, report actual measurements and
  options honestly; do not claim a magic native player or hide usage.
