# No-developer-account backend

The default backend is now **official browser control**. It launches no
Electron worker, creates no worker socket, and does not register a duplicate
MPRIS player. Apple Music login, library, search, queue selection and actual
streaming stay in the official web player. The native Rust daemon/CLI
communicates only with an explicitly selected browser's standard MPRIS
interface. Full custom catalog access or library editing through MusicKit
requires an authorized Apple Developer Program-backed token; it is not
available in this no-account mode.

## Candidate usage (not yet live-qualified)
After compiling both binaries, start the daemon in browser mode:
```sh
apple-music-daemon --backend=browser
amctl browser open
```
The second command only opens https://music.apple.com/ in the system browser
on the user's explicit action. The user signs in and chooses music themselves.
Then list, explicitly select and confirm the browser media service:
```sh
amctl browser list
amctl browser select org.mpris.MediaPlayer2.firefox.instance123 --confirm
amctl browser status
amctl toggle
```
A minimal stock GTK validation controller can also be launched with
`apple-music-ui --mode=browser`. It provides the same explicit browser
selection, media controls and status. It is not a visual redesign or a
replacement native catalog. The original provider UI is retained separately.

The name above is illustrative; use the exact observed service. It must be
a supported browser MPRIS name. The selected well-known name is pinned to
its exact current D-Bus owner. If it changes, reselect. If the reported
media URL is not the Apple Music page, controls fail closed. When the browser
does not expose a media page URL, selection is explicit but page identity
cannot be verified, and status marks that fact. A browser might switch its
active media tab; do not misrepresent browser-level media control as
guaranteed Apple Music-specific control.

Status includes capability flags and selected browser's owner PID when
available. Play/pause/next/previous/seek/volume are accepted only through
standard supported methods; no arbitrary API forwarding. User initiates
playback. To deselect without stopping the user's browser playback:
`amctl browser clear`.

## Resource acceptance
Use `scripts/check-ram.sh --interval 1 --browser-pid <browser_owner_pid>` for
full native + selected browser process subtree PSS and CPU. The subtree can
include other tabs; report separately and compare a controlled browser-only
baseline for incremental cost. Without an explicit recognized browser PID
the report is **native app scope only**, not an end-to-end measurement.
Never exclude the browser to assert the 120–200 MB hard target.
A sustained, read-only memory gate (30 snapshots, every two seconds) is:
```sh
scripts/check-ram.sh --browser-pid <browser_owner_pid> --interval 2 --qualify-samples 30 --json
```
The gate requires complete PSS for the daemon, GTK UI and identified browser
tree at every sample, no optional audio worker, and peak <= 200 decimal MB.
Missing/recycled browser identity, unavailable PSS, missing native component,
or budget exceedance fails the gate. Measure a fresh isolated browser profile
with no other tabs as well as normal usage; the observed browser subtree is
not a proof of every independently reparented browser helper. The command
does not start playback, change settings, or validate media fidelity.
On the owner's machine, wait until the cooling hardware is repaired before
running any runtime qualification.
For offline native daemon only, `apple-music-daemon --diagnostic-no-session`
reports process PSS/RSS/thread count with no sockets, browser, account or
audio, and is not a full application memory benchmark.

## Current test distinction
Actual Rust daemon and CLI compile and the synthetic daemon stream tests
cover browser-mode routing, explicit selection boundaries, no worker
admission, unsupported API rejection, and clear. The actual MPRIS property decoder and command dispatcher are exercised
against a synthetic MPRIS service over an anonymous D-Bus peer; no actual
browser, external service or audio is used. A real session bus cannot be
started in the restricted cloud environment (named socket bind denied).
Live browser MPRIS, Apple Music streaming, full playback, total 200 MB PSS
and actual GTK runtime behavior remain unqualified. No credentials or
protected media are needed for tests. The owner will direct UI design.
