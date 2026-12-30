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
