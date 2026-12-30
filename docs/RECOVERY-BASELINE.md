# Reliability recovery baseline (2026-12-30)

Baseline public source: `977bcf12426101f6ab457b733702f834931d4f57`.
Keep existing Rust/GTK UI and daemon while proving essential behavior.
No streaming, account, audio capture, or playback qualification during the
cloud-only recovery. Avoid the existing brittle origin rewriting and token
extraction approach in future architecture; use the service's documented
authorized interfaces, not DRM workarounds. Do not broaden authentication or
playback access while fixing unrelated infrastructure.

## Findings and first changes

- Old RAM script searched command text, missing renderer descendants and
  calling substituted RSS true PSS. New profiler discovers application roots
  and descendants of the current user, counts PSS only if measured, reports
  incomplete data, optionally samples CPU with PID/start identity. No
  unrelated process smaps reads. Six synthetic tests pass.
- Original visualizer interval woke every 50ms while paused, disabled or not
  initialized. New scheduling stops the 20 Hz timer in those conditions,
  preserves active cadence, uses existing playback/config state and 500 ms
  heartbeat for resynchronization. Four exact function/control tests pass,
  simulated 1,200 idle sync cycles start zero fast timers. Not a measured CPU
  or battery improvement.
- Codex independent source review reproduced stale RPC response on reconnect:
  daemon connection IDs restart at 1, renderer callbacks used current global
  socket. The JS router now scopes each pending response to the exact old
  connection and a unique internal ID, bounds pending entries (256 and
  25 s expiry), rejects retired/duplicated replies, gates renderer response
  sender, and retires stale socket callbacks. Direct async replies also bind
  their originating connection (no auth logic change). Five synthetic/wiring
  checks pass. Actual Unix socket integration test is present but sandbox
  listen EPERM blocks it; use AMFL_REQUIRE_UNIX_SOCKET=1 in qualified environment.
- Baseline full Rust/GTK toolchain is absent in cloud. No full build or UI
  test yet; next provision cloud build dependencies without touching laptop.

## Next priority

1. Reproduce and fix Rust daemon disconnect cleanup, stale slot notification,
   fail pending requests immediately, use synthetic worker. Preserve legitimate
   request semantics. Implement single graceful shutdown for MPRIS/interrupt/
   SIGTERM, owned-child bounded termination and socket unlink ownership.
2. Bound/coalesce high-frequency FFT/track snapshots and make broadcast lag
   and reconnect resync explicit. Bound UI event processing per iteration
   and verify control events remain ordered.
3. Compile with locked dependencies, test synthetic IPC against actual daemon,
   then investigate normal supported MusicKit user authorization and playback
   using a consenting user only if needed. Do not infer live success from
   source or synthetic tests. Establish cold/warm, idle/active and playback
   CPU/PSS baseline, UI responsiveness and clean exit; original fidelity.
4. Retain low-resource mode and actual GTK usability. Spotify/podcasts later.
   Preserve public main and release tags; changes are isolated during audit.

Test commands: `python3 -B -m unittest discover -s tests -p 'test_memory_profile.py' -v`
and `node --test tests/test-rpc-router.cjs tests/test-fft-idle.cjs`.
15 passed, 1 explicitly skipped due cloud socket restrictions.

## Additional first-pass implementation
- Official Rust 1.101 toolchain verified and installed in cloud only; the
  real Rust daemon and dependencies compile with the checked-in lockfile.
  Worker connection holds at most 256 pending calls, removes canceled or
  timed-out calls, immediately fails pending calls on connection loss and
  permits only one authoritative reader. Separate backend readiness gates
  actual playback/API commands. Actual production stream handlers passed
  two anonymous Unix socketpair scenarios: backend initializing rejects
  playback, ready forwards and returns synthetic result, disconnect fails
  pending request and clears status; second worker cannot displace first.
- Graceful MPRIS/Ctrl+C/SIGTERM shutdown path replaces immediate exit.
  Exclusive daemon lock and exact inode-owned socket cleanup, consistent
  per-UID fallback path. Actual daemon unit tests verify duplicate lock
  exclusion and refusing to destroy regular files/symlinks. Real socket
  listen on cloud is restricted; socketpair tests are not a process launch.
- Provider-managed playback path no longer intercepts the media element,
  scrapes a developer token, extracts sign-in cookies or rewrites origin/
  response headers. It uses a legitimately provisioned developer token and
  official authorize() interface, with mocked controls. No audio access
  has occurred. Missing configuration reports failure rather than pretending
  the backend is ready. Bounded latest readiness snapshots replay after
  daemon reconnection; no commands or tokens are replayed.
- WebKitGTK 2.54.3 and GTK 4.18.6 native runtime libraries downloaded to
  cloud-only sysroot; actual version preflight compiled/ran, display absent
  (exit 77), so EME/service compatibility and live resource cost are unknown.
  GTK UI qualification is deferred per owner: main function first.
- Actual Rust daemon stream tests passed, including readiness rejection,
  synthetic playback toggle request/response, pending failure on disconnect,
  and second-worker exclusion. An anonymous Unix socketpair is permitted in
  cloud; creating an externally listening Unix socket is not, so the real
  process-level startup integration remains separate from this evidence.
- UI subscriber path now keeps latest track and FFT snapshots in watch
  channels; the per-client control/reply FIFO is bounded to 32 messages.
  On control lag or write timeout, terminate the stream and let clients
  resubscribe. Actual anonymous stream test flooded 10,000 track plus
  10,000 FFT events, received only last snapshots plus subscription reply,
  and then still received a control event. No live CPU or total PSS figure.
