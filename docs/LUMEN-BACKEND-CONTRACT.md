# Lumen Music native frontend integration — contract v1

Owner-selected reference: private Lumen Music Tactile Edition, published Site version 4,
commit `216ff69636a18c60490c6631beb92e78784f9dd2`. Reference and previous designs stay
unchanged. The native backend remains Rust; use GTK4/native rendering rather than another
browser runtime just to render the interface.

## Connect without a developer account

The default provider is `official_browser`: Apple's official web player owns the account,
catalog, queue and audio. The sign-in entry point at `https://music.apple.com/` opened its
email/phone dialog in an actual cloud browser on December 30. No credentials were entered,
and neither authenticated streaming nor live MPRIS compatibility has been qualified.

The UI's **Open Apple Music / Sign in** action opens that official URL using the system
browser on an explicit user click. Do not create a fake login form, capture Apple credentials
or session tokens, mirror private provider endpoints, or promise native account details.
Profile options can show browser-managed authorization, selected browser and confidence,
the connection status, a link to manage the account in the official web player, preferences
for the local interface, and a disconnect button. Disconnecting Lumen's controller does
not sign out or stop the browser.

To attach controls: discover available standard MPRIS player names, let the user explicitly
choose and confirm the active Apple Music page, then select the exact discovered name.
The daemon pins its unique bus owner; source confirmation is explicit and limited to the
reported official Apple Music page URL. If URL evidence is missing, mark it **browser selected,
source unverified**. Other-page or lost-owner reports fail closed. The backend never signs in
on the user's behalf or starts media automatically.

## RPC transport and discovery

Use UTF-8 newline-delimited JSON-RPC 2.0 on the per-user Unix socket returned by
`am_core::ipc::daemon_socket_path()` (usually `$XDG_RUNTIME_DIR/apple-music-for-linux/daemon.sock`).
Every request has an ID, one JSON object and a trailing newline. Correlate response IDs;
never infer success from a successful write to a socket. The daemon caps request payloads
at 256 KiB and client replies at 4 MiB + envelope allowance. Follow the version and limits
returned by `lumen.describe`. No external HTTP bridge or embedded browser engine is needed.

```json
{"jsonrpc":"2.0","id":1,"method":"lumen.describe","params":{}}
{"jsonrpc":"2.0","id":2,"method":"browser.list","params":{}}
{"jsonrpc":"2.0","id":3,"method":"browser.select","params":{"name":"org.mpris.MediaPlayer2.firefox.example","confirmed":true}}
{"jsonrpc":"2.0","id":4,"method":"lumen.status","params":{}}
```

The example browser name is fictional. Use the real discovery response and explicit confirmation.
Send controls only while the current state permits them; do not automatically retry a timed-out
or busy command (it may have been accepted by the OS before a response was lost).

## Frontend snapshot

`lumen.status` returns contract v1 fields:

| Field | Meaning |
| --- | --- |
| `version` | 1 |
| `backend_mode` | `official_browser` |
| `phase` | `unselected`, `selecting`, `busy`, `stale`, `ready`, `unavailable` |
| `selected_player` | Exact current MPRIS name or null |
| `selection_id` | Opaque per-selection incarnation, null unless ready; not an authentication token |
| `source` | `unknown`, `browser_selected_unverified`, `apple_page_reported`, `other_page` |
| `authorization` | `browser_managed` |
| `can_control` | True only for valid ready state |
| `capabilities` | Boolean play, pause, toggle, stop, next, previous, seek, volume flags |
| `track` | Current `LiveTrackState` or null, never a fake track |
| `browser_owner_pid` | Selected browser owner PID when reported, for process-tree PSS |
| `error` | Human-readable reason or null |

Default-closed disconnected/stale/busy/failed states disable controls. Show the last
known art only as a visibly stale display, not as authoritative playback. A ready active
track provides id, title, artist, album, duration_secs, position_secs, status, volume,
shuffle, repeat, bitrate (0=unknown) and artwork_url. Artwork URL is optional and accepted
only from the confirmed Apple-page MPRIS metadata with an HTTPS Apple image-delivery path.
The backend performs **no** artwork requests. The UI may choose the image reference and
bound decode sizes/cache; reject other origins and redirects, and use a local placeholder
otherwise. Do not display a private file:// path from a browser cache. Source references:
[MPRIS metadata spec](https://specifications.freedesktop.org/mpris/latest/Track_List_Interface.html)
and [Apple artwork URL examples](https://developer.apple.com/documentation/applemusicapi/get-a-catalog-album).

## Transport methods

The current native Lumen frontend must use the additive guarded RPC endpoint. The exact
`selection_id` comes from the latest ready `lumen.status` response. It changes with selection,
clear, lost owner and process restart. The daemon checks it while holding the same selection
lock that admits the command; a stale UI cannot dispatch a command to a replacement session.

```json
{"jsonrpc":"2.0","id":5,"method":"lumen.control","params":{"selection_id":"<observed current ID>","method":"playback.toggle","params":{}}}
{"jsonrpc":"2.0","id":6,"method":"lumen.control","params":{"selection_id":"<observed current ID>","method":"playback.seek","params":{"position_secs":12.5,"expected_track_id":"<observed current MPRIS track ID>"}}}
{"jsonrpc":"2.0","id":7,"method":"lumen.clear","params":{"selection_id":"<observed current ID>"}}
```

The original direct method names remain compatible for CLI/stock clients; do not use them as a
fallback from the native Lumen guarded UI. If the daemon is too old to provide a guard, disable
controls and prompt for an updated daemon. The UI keeps at most one pending intent and discards
any not dispatched within 750 ms; it never automatically retries a command. The expected track
ID is checked against the fresh MPRIS snapshot before SetPosition.

`playback.play`, `playback.pause`, `playback.toggle`, `playback.stop`,
`playback.next`, `playback.previous`, `playback.seek` with `{"position_secs":12.5}`,
and `playback.set_volume` with `{"volume":0.72}`.
Only call methods allowed by the current capability flags. A successful reply means
the control request was accepted by the selected media session, not proof the track
was buffered or streaming. Refresh status after commands; no optimistic disc spin
or elapsed timer if the real state is not Playing.

`lumen.clear` retires only the observed selected session; `browser.clear` remains the legacy CLI operation. `events.subscribe` emits bounded/latest
`event.track_state` notifications; subscribe once and re-establish on disconnect. Use one
background request worker, no UI-thread blocking or thread-per-click. A status request
every ~2 seconds plus monotonic local interpolation while Playing is adequate for v1;
stop polling if hidden or disconnected if not needed. Do not send controls from animation.
Duplicates are coalesced and stale status completions cannot restore previous sessions.

## Version-4 component mapping (truthful)

- Recessed LCD deck: real track index/elapsed state only when exposed; duration unknown is blank/unknown.
- Holographic optical disc: rotation follows real Playing state, freezes when Paused/Stopped/unavailable,
  hidden or reduced-motion enabled. Album browsing is independent from playback.
- Mechanical transport and rotary volume: bind explicit user actions to capability-gated RPC methods.
- Archive/cassette fixture library: fictional prototype records are **demo/visual reference** only,
  never present them as the user's Apple Music collection; local labels/color preferences can remain local.
- Native catalog, editable Apple playlists, favorites, queue editing, provider profile fields,
  synchronized lyrics, measured audio meters and DSP are **not available in default browser mode**.
  Hide/disable or explicitly label demo controls; use official browser for provider functionality.
- Local SFX are optional short user-interface effects only; do not mix them into the playback stream or
  use them as evidence of music playback. This contract does not introduce any audio generation/capture.
- Profile settings: local motion/economy and presentation preferences independent of provider credentials.

## Integration acceptance

The frontend can bind to this v1 contract with synthetic fixtures while the physical UI is being developed.
Cloud tests validate real Unix socketpairs, exact source/capability handling and normalized state.
A full native application screenshot requires actual GTK rendering or an honestly labeled offscreen capture
of the same native renderer. Actual account login, streaming/DRM compatibility and sustained whole-stack
PSS <=200 decimal MB remain to be tested on safe hardware. Do not substitute simulated playback/levels for
real measurements.
