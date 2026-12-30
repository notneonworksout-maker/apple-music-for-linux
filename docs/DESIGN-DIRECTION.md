# Design exploration: Listening Room

**Status:** Archived exploration, rejected by the project owner on December 30. The owner will direct UI design. Do not implement this proposal. Backend qualification and a stock, functional validation surface come first.

A native desktop music client should not simply reproduce an existing streaming site's layout. The aesthetic direction is a small independent record store and an editorial music journal, with a calm desktop interface.

## References and lessons

- [Plexamp](https://www.plex.tv/plexamp/): music-first focus and library exploration.
- [Roon](https://roon.app/en/music/discovery): album context, related artists, and discovery as a journey.
- [GNOME Music](https://apps.gnome.org/en/Music/): native Linux design conventions and restraint.
- [Cider](https://cider.sh/): the competitive Apple Music desktop experience, customizable modes and integrations.

Do not replicate any reference interface or claim its provider capabilities. Create our own typography, hierarchy, color tokens and layout.

## Proposed identity

- Warm ivory type on graphite, calm accent derived from a restrained palette; both dark and light themes.
- Large cover / title area, visually reminiscent of an independent record sleeve. Use authorized artwork only when the backend provides an appropriate source, otherwise use a neutral placeholder.
- Listening journal: locally observed recent sessions, explicitly enabled and clearable, with accurate history rather than simulated recommendations.
- Compact transport with keyboard focus, Linux media-key parity and clearly disabled unavailable commands.
- Responsive three-column wide desktop view; fold the journal at smaller widths; compact mode for listening while working.
- Distinguish browser-managed authorization, media-source confidence, and availability. Link to Apple's official web player for functions unavailable to the browser-control adapter; do not render fake native search, queue or library controls.
- Respect system accessibility, text scaling, keyboard navigation and reduced motion.

## Resource discipline

Use Rust + GTK native widgets, bounded image caches, viewport-limited list rows, event-driven media updates, no permanent animation/render loop, no duplicate web engines. The memory target is **120–200 MB for the whole actual listening stack** (measure PSS with browser included, not isolated daemon RSS). No visual effect may be accepted solely on design appeal if it compromises the resource budget.

## Qualification

1. Backend: reliable selection, command/status routing, controlled D-Bus integration, safe disconnect and reconnect.
2. Real authorized playback qualification on supported hardware; provider capability and browser-inclusive memory measurements.
3. Implement native Now Playing and navigation; add locally available journal only after privacy/data model review.
4. Native library/queue/search only when supported by an authorized provider API. UI designs are not proof that these capabilities exist.
