# Lumen Music: independent local experience, modular service adapters

Lumen is the identity and user experience; Apple Music is the first service
provider. Rust/GTK remain native. The reference visual design is a design
study, not another embedded web runtime. No paid membership or commercial
dependencies are required for the default browser-control candidate.

## Boundaries
- Presentation: tactile optical deck, archive views, cassette labels, diary,
  local preferences, motion budget; never drives playback through animation.
- Application/controller: normalized versioned snapshot, capability and
  selection-incarnation checks, bounded request queue, explicit source state.
- Provider adapter: official browser + standard MPRIS is an intermediate
  provider. The optional supported developer-token route stays separate.
- Local storage: local SQLite browser observations, independent from legacy
  provider history; nickname, archive preference and tape labels remain local.
- Discovery, enrichment, provider catalog, artist credits and future local
  music sources belong behind separate interfaces rather than inside the UI.
  No scraping, credential extraction, DRM workarounds or fabricated catalog.

## Delivery phases
1. Qualify the browser-managed sign-in, supported real controls and full PSS
   using a safely cooled machine.
2. Extend local metadata and independent history/notes/ratings. Keep clear
   source provenance and no silent network submission.
3. Explore documented MusicBrainz and ListenBrainz public metadata interfaces
   with their rate limits and licenses before any implementation. Start with
   explainable local ranking. The Record Store, Frequency, Constellation,
   Time Machine, Deep Cuts, Forgotten Records and Discovery Tuner are intended
   later surfaces, not currently claimed working features.
4. Add supported native catalog/search/library/playlist functions only when
   the provider offers an authorized interface; otherwise clearly label the
   limitation and hand off to the official browser.

The memory release target stays 120–200 MB full attributable PSS, including
browser and all child processes. Offscreen renderer timings and daemon-only
measurements are not full-stack playback or hardware qualification.
