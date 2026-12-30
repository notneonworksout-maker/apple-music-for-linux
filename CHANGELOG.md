# Changelog

## Unreleased — reliability recovery (December 30, 2026)

### Default no-developer backend
- Rust daemon and minimal native GTK controller operate on an explicit, pinned browser MPRIS selection; no default Electron child or duplicate MPRIS service.
- Exact source and capability checks for play, pause, next, previous, seek and volume; stale D-Bus owner, other-page source, missing track and malformed metadata fail closed.
- Explicit confirmation for browser selection; no native catalog/queue claims where the provider does not support them.
- The launcher waits for RPC readiness instead of process-name guessing and never kills a different daemon mode.

### Follow-on backend integration
- Independent audit fixed half-close reply loss, late queued controls, false selection success, stale owner retirement and bounded worker writes.
- Versioned Lumen status and capability contract, explicit approved artwork references, incarnation-scoped controls/disconnect and fresh seek track identity.
- Confirmed source-only local SQLite listening observations; no fabricated plays or remote scrobbles from browser mode.

### Reliability and resource management
- Bounded IPC request/response sizes, correlation, pending commands, optional worker queue and concurrent accepted clients; latest-snapshot coalescing.
- Selection-generation guards, worker retirement, orderly child shutdown and single-instance socket ownership.
- Complete identified browser subtree PSS measurement, reused/missing PID rejection, sustained 200 MB decimal gate.
- Offline native daemon diagnostic, separate from actual browser/GTK/playback measurements.

### Validation
- The shared backend implementation has 35 daemon and 5 core Rust tests passing, alongside the original Node/Python recovery gates. The integrated native UI and preview installer are validated separately on their feature branch.
- One Node named Unix-listener integration test explicitly skipped in the restricted cloud; anonymous peer/socketpair tests passed instead.
- Actual MPRIS wire decoder/dispatcher and owner-replacement exercised with an isolated synthetic D-Bus peer, not a live browser.
- Native GTK, Rust daemon and CLI debug binaries compiled and linked using the isolated GTK development sysroot; static dependency check resolved all libraries.
- Live Apple Music login/streaming, real browser media-session compatibility, GTK runtime, sustained total PSS and hardware qualification remain outstanding.
