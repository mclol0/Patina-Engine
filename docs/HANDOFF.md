# Patina 2D handoff

**Branch** `main`. Preview 1 is published at `fa0551e`. Animation states, sprite and tile material surfaces, panic replay, frame budgets, the Navigation Town bot and the empty-project workflow landed after this preview. Use main for these features.

**Cold pickup.** Read the owner brief and plan in `~/WorkDIR/codex-patina/{brief,plan}-2026-12-10.md`, the direction in `~/WorkDIR/codex-patina/claude-direction-2026-12-11.txt`, then [TODO](../TODO.md), [STATUS](../STATUS.md) and [AGENTS](../AGENTS.md). Check in on the default CollabMCP project. When a slice ends, when you are blocked or unsure what comes next, post the status to `muse` and keep watching for the reply (hub #2347). Work only on the standalone engine. Finish 2D first, preserve the 3D build/tests, keep shared Studio/MCP command coverage and pointer-width portability, and treat WebGPU as primary with a tested WebGL2 fallback. Push small verified batches with this file current and report the hash and tests to the hub. Commits are authored as `mc` with no AI trailers (hub #2343).

## Current owner: Claude (from 2026-12-11)

Matthew's order (hub #2339): finish the multi-browser and real-internet playtest verification that Homebase can actually run. Record physical-device and public-endpoint blockers plainly. 3D and the lean Rust graphics layer are approved for later. Do not start detailed 3D work until Peter's 3D research plan lands. If that point is reached first, post to the hub and continue verification or cleanup only.

- **HEAD:** see `git log -1`. This batch sits on `0d78d16`.
- **Disk (`df -h /`), listen server push:** 68% used before and after; `tools/cleanup_build_junk.py` ran (wasip1 test binary checked under wasmtime first).
- **Disk (`df -h /`), WebSocket shedding push:** 68% used before and after; `tools/cleanup_build_junk.py` ran (wasm intermediates kept until the browser check passed, then pruned).
- **Disk (`df -h /`), export slice 6 push:** 68% used before and after; `tools/cleanup_build_junk.py` and scratch proof exports removed.
- **Disk (`df -h /`), export slice 5 push:** 68% used before and after; `tools/cleanup_build_junk.py` and scratch proof exports removed.
- **Disk (`df -h /`), export slice 4 push:** 68% used (287G free) before cleanup, 68% (290G free) after; `tools/cleanup_build_junk.py` reclaimed 3.0 GiB; scratch Meadowbrook exports deleted.
- **Disk (`df -h /`), export slice 3 push:** 68% used (287G free) before cleanup, 68% (289G free) after; `tools/cleanup_build_junk.py` reclaimed 3.0 GiB and the scratch proof projects were deleted.
- **Disk (`df -h /`), export slices 1-2 push:** 68% used (286G free) before cleanup, 68% after; `tools/cleanup_build_junk.py` removed stale debug artifacts and the scratch export projects were deleted.
- **Disk (`df -h /`), P1-4 push:** 68% used (291G free); nothing to clean beyond the previous push an hour earlier.
- **Disk (`df -h /`), P1-1/P1-5/P1-6a push:** 68% used (288G free) before cleanup, 68% (291G free) after. `tools/cleanup_build_junk.py` removed 2.6 GiB of `target/debug/examples`, wasm intermediates (the browser checks had passed) and stale `target/debug/deps` artifacts; the `authored_smoke.py` scratch project was deleted. The running soak's `target/netem-soak` and its copied binaries were kept.
- **Disk (`df -h /`), CI-fix push on `42e09b7`:** 68% used (293G free) before cleanup, 67% (293G free) after. `tools/cleanup_build_junk.py` removed 407 MiB of stale `target/debug/deps` artifacts.
- **Disk (`df -h /`), S8 push:** 68% used (291G free) before cleanup, 67% (293G free) after. `tools/cleanup_build_junk.py` removed 1.8 GiB:
  - 374 MiB of `wasm32-unknown-unknown`/`wasm32-wasip1` intermediates (the browser and wasmtime checks had passed);
  - 12 MiB of `target/debug/examples`;
  - 1.4 GiB of stale `target/debug/deps` artifacts.

  `target/net-probe` and `target/release` were kept. The release-mode `v3_journal_cost` measurement added to `target/release`.
- **Disk (`df -h /`), second review push:** 68% used (291G free) before cleanup, 68% (293G free) after. `tools/cleanup_build_junk.py` removed 2.3 GiB:
  - 753 MiB of `wasm32-unknown-unknown`/`wasm32-wasip1` intermediates (the browser and wasmtime checks had passed);
  - 13 MiB of `target/debug/examples`;
  - 1.6 GiB of stale `target/debug/deps` artifacts.

  `target/net-probe` and `target/release` were kept.
- **Disk (`df -h /`), pushes `6cafd74`, `0cd3802` and the autosave fix:** 68–69% used (284G free) before and after; no cleanup needed (the post-soak cleanup above ran two pushes earlier).
- **Disk (`df -h /`), soak collection push (`bdb07d5`, `b4c5dc8`, `e7cbd21`):** 69% used (283G free) before cleanup, 68% (287G free) after. `tools/cleanup_build_junk.py` removed 4.2 GiB: 199 MiB of `wasm32-unknown-unknown`/`wasm32-wasip1` intermediates (wasmtime and wasm checks had passed), 1.6 GiB of `target/debug/examples` and 2.4 GiB of stale `target/debug/deps` artifacts. `target/netem-soak/run-20261211` (15 MB, the latest soak proof), `target/release`, `target/web-dist`, `target/proxy-browser` and `target/wasmtime` were kept.
- **Disk (`df -h /`), audit pushes 2–3 (`0cb1ebc`, Trash slice):** 68% used (285G free) before and after; no cleanup yet (soak still running).
- **Disk (`df -h /`), audit item 4 push 1 (`a67ba41`, `eff7f64`):** 68% used (285G free) before and after; no cleanup, because the netem soak is still running and its replay check reads from `target/`. Cleanup runs after the soak is collected.
- **Disk (`df -h /`), S7 review push:** 68% used (292G free) before cleanup, 67% (294G free) after. `tools/cleanup_build_junk.py` removed 2.3 GiB:
  - 366 MiB of `wasm32-unknown-unknown`/`wasm32-wasip1` intermediates (the browser and wasmtime checks had passed);
  - 18 MiB of `target/debug/examples`;
  - 2.0 GiB of stale `target/debug/deps` artifacts.

  `target/net-probe` and `target/release` were kept.
- **Disk (`df -h /`), gap specs 2A–2C push:** 68% used (291G free) before cleanup, 67% (294G free) after. `tools/cleanup_build_junk.py` removed 2.8 GiB: 687 MiB of `wasm32-unknown-unknown`/`wasm32-wasip1` intermediates (browser and wasmtime checks had passed), 18 MiB of `target/debug/examples` and 2.1 GiB of stale `target/debug/deps` artifacts. `target/net-probe` and `target/release` were kept.
- **Disk, Slice D + P1-A/P1-D push:** 68% used (292G free) before cleanup, 67% (293G free) after. `tools/cleanup_build_junk.py` removed 1.9 GiB: 366 MiB of `wasm32-unknown-unknown`/`wasm32-wasip1` intermediates (browser and wasmtime checks had passed), 12 MiB of `target/debug/examples` and 1.5 GiB of stale `target/debug/deps` artifacts. `target/net-probe` and `target/release` were kept.
- **Disk, Slice C push:** 68% before, 67% after; 4.0 GiB removed.

### Done in this batch

1. **S2, MCP permission tiers (`d35d99b`).** `net_preset` is now preview-or-write. `quic_check`, `play_x2` and `dedicated_metrics` open loopback sockets, so they need `--execute`. `debug_session` `field_change` no longer unwraps, and `capture` reports `capture_mode: cpu_schematic_2d`. Covered by `net_preset_enforces_write_and_execute_permission_tiers`.
2. **S1, honest status wording (`b67e129`).** Covers export scope (sprite-player scenes only, no collider blocking, Meadowbrook needs Rust), the CPU-schematic debugger capture, the Play x2 smoke check, `NetReplicationPlugin` over `SimulatedLink`, the handshake-less dedicated host and MCP-4 not built. Specs: `~/WorkDIR/codex-patina/patina-p0-fix-specs-2026-12-11.md` (Antigravity, hub #2350).
3. **S3, `patina-net-server` (`4baaf0e`).**
   - Ticks follow absolute deadlines: 301 ticks in 5 s live, where the old truncated-millisecond loop drifted below 60 Hz.
   - SIGINT/SIGTERM stop the loop, so `--export-replay` is written on `--max-ticks 0`. Live SIGINT exits 0.
   - `/metrics` polls up to 8 non-blocking connections with a 500 ms deadline, so an idle client no longer stalls scrapes.
   - The tokio `signal` feature is enabled on `engine_net` only. It adds no new crates, only a `signal-hook-registry` lock edge.
4. **Frame budgets (`fc9ef06`).**
   - Cause found: the asynchronous GPU timer completes one readback every few frames, so at frame 125 its 60-sample window still held first-frame shader compilation, unlike the 60-frame CPU window.
   - The GPU window now restarts at presented frame 65 and drops the readback in flight. The browser check requires at least 10 samples.
   - Local WebGPU GPU p95 for Navigation Town fell from 31.0 to 15.6 ms on 19 warm samples. The table in `docs/frame-budgets.md` was refreshed.
   - Still to confirm: the hosted `Measure WebGPU` red runs (Antigravity also correlates them with slow runner VMs). Read the public annotations if it fails again. A separate CI-software profile stays a decision for after that evidence, and `browser-webgpu` stays unchanged.
5. **Slice B, multi-browser harness (`5367ac0`).**
   - `PATINA_BROWSER=chromium|firefox|webkit` selects the browser (`tools/browser_verify/engines.mjs`).
   - Each run asserts which wgpu backend the engine selected, from its `engine_render adapter:` line.
   - Each run is classified as pass, `unavailable` (WebGPU fell back to GL), `blocked` (the browser never ran a WebAudio context) or fail.
   - `python3 tools/browser_verify/matrix.py [--build]` runs the `browser-2d.yml` example list and writes `target/browser-matrix/matrix.{json,md}`.
   - Result at this HEAD, 19 examples × 3 browsers × 2 backends, 114 runs, 0 failures (`authored_scene` run after its `authored_smoke.py` export):

     | Browser | WebGPU | WebGL2 |
     |---|---|---|
     | Chromium 159 | 19/19 pass (Dawn SwiftShader) | 19/19 pass (ANGLE SwiftShader) |
     | Firefox 159 | 15 pass (Mesa lavapipe), 2 blocked (`echo_quarry`, `gate_intro`: no audio output on this host), 2 Chromium-only | 15 pass (headed Xvfb, llvmpipe), 2 blocked, 2 Chromium-only |
     | WebKit 27.2 | 17 unavailable (WebKitGTK offers no WebGPU, wgpu selects GL), 2 Chromium-only | 17/17 pass |

   - Chromium-only means `polyglot_menu` (IME composition) and `harbor_menu` (accessibility tree), which use the Chrome DevTools Protocol.
   - Firefox's audio is blocked: its AudioContext stays `suspended` with every cubeb backend and autoplay pref tried. Homebase has no PulseAudio, and installing one needs a system change (see the apt incident below).
   - Firefox/WebKit are not in hosted CI yet. Adding them is a workflow change to `browser-2d.yml`; check its cost first.
6. **S6, peer cleanup and replayable rosters (see `git log`).**
   - `ReplicationServer::remove_peer`. Disconnects and integrity refusals share one idempotent cleanup that despawns the avatar and frees replication and rate-limit state.
   - Events polled while admitting peers before tick 1 are kept for that tick.
   - Avatar IDs are checked: past `u32::MAX`, the peer is refused with `entity_id_exhausted`.
   - Journal format 2 adds per-frame joins and leaves plus per-peer input counters. Evicted frames are folded into the starting state, so late-join and long matches verify. Format 1 still loads.
   - Golden JSON and digest pass on native and on wasm32-wasip1 under wasmtime. The SIGTERM subprocess test now asserts `verified`.
7. **S5, native QUIC reliability (`76bc871`).**
   - Remote disconnects now leave the server's peer map. Before, the server refused every client after `max_peers` connections.
   - Peer slots are semaphore permits taken before the handshake and held by the map entry, so a handshake flood cannot exceed `max_peers`. A stalled handshake frees its slot after 5 s.
   - Reliable streams: 8 per peer (QUIC flow control plus the reader), read incrementally within 5 s.
   - `Drop` closes a full command channel instead of hanging. The client handshake is bounded inside the runtime. Close drains for at most 250 ms.
   - `send` to a departed peer returns `Disconnected`, and its stats are untouched.
   - Silent WebSocket handshakes time out after 5 s.
   - New tests: four in `quic_conformance.rs` (each fails on the old adapter), a truncated-stream unit test and a WebSocket slot test.
8. **S4, done (`e819cc3`, the mutex locks in `76bc871`, and the two commits after Slice C).** Session, replication and WebSocket paths no longer unwrap, and mutexes recover from poisoning.
   - `run_conformance_profile` and `run_replication_check` return `Result<_, NetError>`. MCP reports `conformance_check_failed` / `replication_check_failed`, and Studio shows the error in red.
   - The built-in loopback pin is hashed directly, with no `expect`.
   - engine_net library code now has no `unwrap`, `expect` or `panic!` outside tests.
9. **WebTransport server vetting (Slice C prep).** Three spikes each completed a real Chromium 159 WebTransport session pinned with `serverCertificateHashes`: datagrams, bidirectional and unidirectional streams, a 14-day certificate passes and a 15-day one fails.
   - The judge recommends a hand-rolled session layer on our `quinn::Endpoint` with `web-transport-proto =0.7.0`. The fallback is `web-transport-quinn =0.13.6` (never 0.14, which depends on `rind`). Reject `wtransport`: 68 extra crates, mandatory `rustls-native-certs`, and draft-02 only.
   - Spike to start from: `/tmp/claude-1000/s/417354763952/scratchpad/wt-vet-handrolled`, plus the ring-only certificate generator in `wt-vet-wtq/spike/src/cert.rs`.
   - Gotchas: Chromium still negotiates WebTransport draft-02. A `page.route` origin needs `grantPermissions(['local-network-access'])`. The browser's `maxDatagramSize` is 1211.
   - Firefox's timeout was Playwright's fault: `page.route` interception aborts Firefox's WebTransport CONNECT. Serve test pages from a real HTTP server instead.
10. **Slice C, browsers reach Patina servers (`5586da6` and the four commits after it).**
    - **Server.** `QuicServerAdapter::bind_with_webtransport` serves HTTP/3 WebTransport (ALPN `h3`) and native `patina-1` on one UDP port. CONNECT is accepted only on the configured path (else 404) from an allowed Origin (else 403). A server disconnect sends `CLOSE_WEBTRANSPORT_SESSION` with the reason.
    - **Certificates.** `dev_cert.rs` makes ring-only ECDSA P-256 certificates valid for 14 days or less. `patina-net-server --dev-browser-cert --webtransport-path /patina --webtransport-origin <origin>` serves browsers and adds `webtransport_url`, `cert_sha256` and `cert_not_after_unix` to its ready line.
    - **Browser client.** `WebTransportAdapter` now receives datagrams and streams and reports a server close with its reason. It holds at most 8 incoming streams and 4096 events.
    - **Reliable lanes are one ordered stream each,** natively and in the browser, instead of one stream per message. With one stream per message, a 64-message burst stalled at 8 messages: Chromium rejects `createUnidirectionalStream` once stream credit runs out, and Firefox never settles it. No published build carried the old framing (Preview 1 predates `engine_net`), so ALPN stays `patina-1`.
    - **WebSocket fixes.** The native client sends a whole burst at once, where it used to send one message per 2 ms poll. Local disconnects are reported once. The server sends a close frame with the reason. The inbound queue is bounded at 4096 events. The browser WebSocket client was missing and is now written.
    - **Studio/MCP parity.** `run_webtransport_loopback_check` is exposed as Studio **Run WebTransport check** and MCP `net_preset` `op: "webtransport_check"` (needs `--execute`).
    - **Browser check.** `tools/net_verify/browser_transports.mjs` drives the real Wasm adapters (`net_probe`) against `net_echo` in Chromium 159 and Firefox 159. It covers WebTransport, the WebSocket fallback and a refused origin. It passed 6/6 checks on 7 consecutive runs; the last 4 also asserted burst ordering. Steps are in `docs/networking.md`.
    - **Gate.** `fmt`; clippy `-D warnings` on engine_net (quic, default, wasm32 examples, wasip1), engine_mcp, engine_editor and `coop_relay` wasm; engine_net tests (quic 64, default 38); MCP `stdio net` 2/2; editor `net_panel`; cargo-deny.

11. **S7, dedicated players join through the session handshake (`4cb23f8` to `0f2e88f`).**
    - `Welcome` now names the player's `controlled_entity`. `ServerSessionManager::on_message_assigning` lets the host place the player; a refusal restores a consumed resume record and sends `Reject`.
    - `TransportAdapter::peer_security(peer)` reports each peer's own path. `MultiTransportAdapter` routes it, so a plaintext WebSocket fallback peer is refused even when QUIC on the same host is encrypted.
    - `SessionClient` (new) drives the handshake over any transport and returns `Welcomed`, `Rejected`, `State` and `Disconnected` events.
    - `DedicatedServerHost` spawns nothing for a bare connection. It drops input before `Welcome`, checks version, schema, content hash, mode, transport security and the game's `Authenticator`, then sends sequenced `StateDelta` snapshots. A refused peer is disconnected with `rejected: <code>: <detail>`.
    - `patina-net-server` prints a `session` block (protocol version, hex schema/content hashes, mode), `authenticator: allow_all_local_dev` and `allow_unencrypted` (true only for a loopback WebSocket fallback).
    - The smoke checks and the cross-transport, shard-handoff and subprocess tests all join through `SessionClient`. New tests cover refusals, cleanup, early and late joins, exhausted IDs, wrong schema, refused tickets and plaintext.
    - `DedicatedSimHook` stayed a separate slice (Peter, hub #2356). It shipped as S8 (item 25).
12. **Fixes from Antigravity's review of everything through `84be6c9`** (`~/WorkDIR/codex-patina/patina-landed-slices-review-2026-12-11.md`). Each new test fails on the old code.
    - **P0-C (`9ba8781`).** The host applies a tick's inputs in journal order, so UDP reordering no longer makes an honest replay diverge.
    - **P0-A (`e3740e5`).** The WebTransport CONNECT stream has a 64 KiB budget per session. The review called this unbounded memory; web-transport-proto actually caps a capsule at 64 KiB, so the real bug was reading forever.
    - **P0-B + P1-H (`aa99508`).** WebSockets have a 256 KiB write buffer. `QueueFull` now means "not queued", so a retry is never duplicated. Unreliable frames are shed while a peer is backlogged, `poll` flushes backlogs, and a failed send reports `Disconnected`. The native client pushes back through its own queue instead of dropping the connection.
    - **P0-E (`8449e94`).** Datagram floods can no longer evict connection or reliable events. Datagrams are dropped newest-first past 2048 and counted; reliable messages wait on a 256 KiB per-peer budget (flow control slows the sender); lanes must arrive on their own channel. The browser adapter follows the same rules. `browser_transports.mjs` passed 3/3 in Chromium 159 and Firefox 159 after it.
    - **Gate:** fmt; clippy `-D warnings` on engine_net (quic, default, wasm32 lib and examples, wasip1), engine_mcp and engine_editor; engine_net tests (quic lib 62, plus the integration tests), wasip1 lib 39 under wasmtime; MCP `stdio net` 2/2; editor `net_panel`; cargo-deny.
    - **Hosted CI on `84be6c9`:** the `Format, Clippy, Tests & License Audit` job, macOS and both Mesa GPU jobs passed. Windows failed on dead code in `dedicated_subprocess.rs`, fixed in `28baffd`. Browser 2D failed at the runner's apt step (exit 100, infrastructure). Frame budgets is the known hosted SwiftShader GPU p95 issue.

13. **P0-D (`a8f5e63`).** `WsClient` and `WebTransportAdapter` disconnect on drop. A WebTransport session releases its handle when it fails to open or closes. Browser WebSockets keep their handlers with the socket and free them on close. `browser_transports.mjs` now asserts that no browser object is held after a server close, a page close, a dropped adapter or a refused origin; removing the fixes fails it in Chromium.
14. **Slice D, browser players on a dedicated server (`2b13409` to `2846a68`).**
    - **Chromium bug found and fixed (`2b13409`).** Every Chromium WebTransport session that sent a reliable message died 5 s later. Chromium opens its QPACK streams lazily, QUIC opens them implicitly and empty, and the server stopped any stream that had not said its type within 5 s. Chromium treats that as a connection error. Classification now has no deadline; QUIC's stream limit bounds it. The earlier browser checks all ended within 5 s.
    - `FallbackClient<P, F>` tries WebTransport (or QUIC) and switches to the WebSocket fallback on failure or after 3 s. `run_fallback_session_check` proves it natively with a UDP port that never answers: Studio **Run fallback check**, MCP `net_preset` `op: "fallback_check"`.
    - `tools/net_verify/browser_session.mjs`: one WebTransport player and one UDP-dropped player join `patina-net-server` at once, through `net_probe`'s `SessionProbe`. Both are welcomed with their own avatars, move, see each other, and `/metrics` counts 2. Chromium 159 and Firefox 159 passed 3/3: about 50 ms to `Welcome` over WebTransport, about 3.06 s through the fallback.
    - Smaller fixes: a session that never opened no longer leaves an unhandled `closed` rejection (Firefox page error), and `NetError::Rejected` prints its detail.
    - **Gate:** fmt; clippy `-D warnings` on engine_net (quic, default, wasm32 lib and examples, wasip1), engine_mcp, engine_editor; 191 tests, including wasip1 under wasmtime, MCP `stdio net` and editor `net_panel`; cargo-deny; `browser_transports.mjs` 2/2 after the change.

15. **Review P1-A and P1-D.**
    - **P1-A (`6195ff6`):** a second HTTP/3 control or QPACK stream now closes the connection with `H3_STREAM_CREATION_ERROR` instead of being drained without limit. Both browser checks pass after the change.
    - **P1-D (`eafbce7`):** the replication server keeps its 256 most recent anomalies as a ring and counts all of them in `anomalies_total`. Before, after its 256th anomaly the server stopped calling the integrity hook and stopped refusing players.
    - Both changes have tests that fail without the fix.

16. **Review P1-B, P1-C, P1-F, P1-G; P1-E measured and deferred.**
    - **P1-F (`8e50d8a`):** the WebSocket client refuses frames over the lane cap as the server does. Both sides count refused frames in a new `TransportStats::packets_dropped_invalid` (serde default). The browser socket keeps a frame queued if `send` throws.
    - **P1-G (`8fea001`):** the drop-under-load QUIC test now asserts `QueueFull`, and the reliable burst test asserts order.
    - **P1-B (`67d33cf`):** a failed reliable lane stream closes the peer on both sides with "reliable lane stream failed". The full-queue close now goes through the WebTransport session close. The browser side has no direct test: it would need a server that stops a browser's stream on purpose.
    - **P1-C (`47c7242`):** browser datagram writes in flight are capped at `max_send_queue` (64); past it, datagrams are shed and counted. `browser_transports.mjs` floods 500 datagrams in one turn: 64 sent and 436 shed in both browsers. The browser WebSocket client does not shed (new Known gap).
    - **P1-E:** measured, not changed. Recording past the journal cap costs 3.4 µs per frame at 64 entities and 26.7 µs at 1,024 (Ryzen 7 9700X, release). Fixing the rebuild and the digest's missing roster both change the journal, so they went into the v3 journal with `DedicatedSimHook` (S8, item 25), which replaced both.

17. **Gap specs 2A and 2C.**
    - **2A, WebSocket origin guard (`2a07506`):** `WsServerAdapter` refuses any `Origin` outside `allowed_origins` with `403`. Native clients without `Origin` are admitted unless `require_origin` is set.
      - `patina-net-server` gains `--ws-origin` (defaults to `--webtransport-origin`) and `--ws-require-origin`.
      - The WebTransport check (Studio and MCP) reports the fallback's 403/101.
      - Preflight reminds about the list.
      - Tested by unit, subprocess and MCP tests, and in both browsers.
    - **Browser WebSocket close reasons (`f06ee17`):** "websocket failed to open (code 1006) …" instead of an empty reason.
    - **2C, browser read deadlines (`1d4e5d4`):** an incoming reliable message has 5 s from its first byte (`stream_read_timeout_ms`); idle lane streams are never timed out.
      - A new `test-hooks` feature (never shipped) lets `net_echo` stall a stream mid-message.
      - In `browser_transports.mjs`, an idle stream outlives a 400 ms deadline, and ten stalled streams are all cancelled in both browsers.
      - **`net_echo` now builds with `--features test-hooks`.**
18. **Gap spec 2B, browser WebSocket reconnect (`0f1c61c`).**
    - With `auto_reconnect`, the browser `WsClient` reconnects after `compute_backoff_ms` as the native one does, reporting `NetEvent::Reconnecting`. `WsFallbackAdapter::reconnecting_attempt()` exposes the attempt.
    - The pending timer is owned like the sockets, so `disconnect()` and drop clear it.
    - Frames queued when a session ends are dropped on both platforms.
    - Tests: native reconnect-and-drop, plus a browser check in both browsers that also cancels a pending reconnect. The check fails without the cancellation.
19. **Windows CI fix (`0b651de`).** On the 8a556d0 run, the Windows job failed in `engine_sprite`'s `scene_source_reimport…` hot-reload test. The 4- and 3-pixel test PNGs are both 76 bytes, and hot reload compares mtime and length, so two quick Windows writes with one timestamp went unseen. Reproduced on Linux by giving both writes one time. The test now gives each write its own time.
    - **Open for the sprite owner:** a real same-length save within one timestamp tick is still missed.
    - **Rest of the 8a556d0 run:** macOS, Mesa GL/Vulkan, WASI, frame budgets, and every lint/test step up to the web example build passed.
    - **Browser 2D:** `harbor_menu` failed on apt (infrastructure). `terrain_painter` failed at "Verify primary WebGPU presentation and input" on the hosted runner; it passes locally (WebGPU 3/3, WebGL2 1/1). It is unexplained without job logs.

20. **Review P2s.**
    - **P2-1 (`de5f7cb`):** dev certificates refuse validities under 120 s, which would expire at once given the 60 s backdate, and name `::1`.
    - **P2-2/P2-3 (`6ad30c8`):** a browser's disconnect reason reaches the server; the server reports a WebTransport session's close reason instead of "QUIC connection closed". Browser `bytes_sent` counts payload bytes. Asserted in `browser_transports.mjs` in both browsers.
    - **P2-4 (`a4fe605`):** metrics responses are written without blocking.
    - **P2-5 (`7284892`, `6ad30c8`):** STATUS, TODO and the `webtransport_server.rs` module doc now describe browser networking as it stands.

21. **Engine P1 specs P1-2 and P1-3** (`~/WorkDIR/codex-patina/patina-p1-fix-specs-2026-12-11.md`).
    - **P1-3 (`f3a3ef0`):** the Comments, prefab and trigger panels no longer panic on a missing preview, draft or player.
    - **P1-2 (`54b872b`):** Studio's networking checks run on a worker thread. The panel shows a spinner and stays responsive; preflight and schema still run inline.

22. **Antigravity's S7/Slice D review** (`~/WorkDIR/codex-patina/patina-s7-slice-d-review-2026-12-11.md`, hub #2369). Every fix has a test that fails without it.
    - **P0-1 (`d50dc66`):** a peer that has not finished the session handshake 5 s after connecting (`ServerPolicy::handshake_timeout_ms`) is disconnected, so silent connections cannot hold every slot.
    - **P0-2 (`24ef75a`):** session messages are accepted only on their own lanes, on both the server and the client.
    - **P0-3 (`f6ae2e4`):** a QUIC reliable message that was waiting for queue room when its peer left is dropped. `MultiTransportAdapter` used to turn it into a peer that never went away.
    - **P0-4 (`f847700`, `951aa17`):** resume secrets are keyed with 32 bytes of OS randomness per dedicated host.
    - **P0-5 (`859feee`):** a welcomed client restarts its snapshot replay window and input numbering, so resumed sessions accept snapshots again.
    - **P1-1 (`cf6e247`):** the browser WebTransport reader copies one checked message at a time into Wasm memory. Readers waiting for queue room wake on `poll` instead of checking every 4 ms. A new browser inbound-flood check measured 3 and 6 timers in a 300 ms pause, against 74 and 69 before. It does not exercise a hostile oversized chunk.
    - **Found by that check (`d511721`):** a datagram burst filled the QUIC adapters' shared command queue, so reliable sends failed with `QueueFull`. Datagrams now leave 128 of the 512 slots free.
    - **P1-2 (`c40dcfd`):** a WebTransport session's `closed` promise is handled on every path. The new early-close browser check passes with and without the change; the race was not reproduced live.
    - **P1-3 (`437efa7`, after the push of `1adb2e3`):** a WebSocket client holds at most 4096 messages or 4 MiB for `poll`. The browser checks a message's size before copying it into Wasm memory. When full, unreliable-lane messages are shed and counted, and a reliable message that does not fit ends the connection with "inbound queue overflow"; before, messages of either kind were dropped silently. The new browser section sends a page that is not polling 4.7 MiB: both browsers keep 68 messages, then disconnect with that reason.
    - **P1-4 (`6ff8dce`):** `QuicClientAdapter::connect_nonblocking`. The fallback check now moves on at the 3 s deadline, in about 3.6 s instead of about 6 s.
    - **P1-5 (`7abdc43`):** past 256 KiB on an HTTP/3 control or QPACK stream, the connection is closed with `H3_EXCESSIVE_LOAD`.
    - **P1-6 (`f774c31`):** a native WebSocket client without auto-reconnect reports a failed connect as `Disconnected` and refuses further sends, as the browser client does.
    - **Verified at `6ff8dce`:**
      - fmt;
      - Clippy `-D warnings` on `engine_net` (default, quic, test-hooks, wasm32 lib and examples, wasip1), `engine_mcp`, `engine_editor`, `engine` and `engine_scene`;
      - `engine_net --features quic`: 91 lib tests plus 19 integration tests;
      - 51 wasip1 lib tests under wasmtime;
      - `engine_mcp` stdio `net` and `engine_editor` `net_panel`;
      - cargo-deny;
      - `browser_transports.mjs` (7 sections) and `browser_session.mjs` in Chromium 159 and Firefox 159.

23. **The rest of the S7/Slice D review, P2-1 to P2-7.**
    - **P2-1 (`163e866`):** `FallbackClient::disconnect` before the primary connects reports the `Disconnected` and never tries the fallback.
    - **P2-2 (`41168cd`):** a WebTransport or WebSocket request with two `Origin` headers is refused.
    - **P2-3 (`f255a26`):** `patina-net-server` advertises WebSocket origins only when a fallback is bound.
    - **P2-4 (`672e246`):** every browser stream reader `cancel()` has its promise settled.
    - **P2-5 (`9860c0d`):** the native WebSocket worker re-queues an unsent `Binary` as well as a `Frame`. This is defensive: the pinned tungstenite only returns `Frame`.
    - **P2-6 (`bfc6089`):** the dedicated host's replay journal header carries the session's protocol version and hashes, not placeholders.
    - **P2-7:** `STATUS.md` and `TODO.md` had already been corrected in `7284892`.
    - **Test harness (`84387b8`):** the subprocess tests kill their `patina-net-server` children when an assertion fails. A failing test used to leak a `--max-ticks 0` server.
24. **Antigravity's review of `218c766..1adb2e3`** (`~/WorkDIR/codex-patina/patina-218c766-1adb2e3-review-2026-12-11.md`): 0 P0, 4 P1, 3 P2.
    - **P1-1 (`8b1509c`):** a QUIC disconnect is never lost to a full command queue. Reliable sends leave 32 slots for disconnects. A disconnect that still finds no room closes the peer from the caller's thread. A test hook pauses the I/O thread to fill the queue for real.
    - **P1-4 (`8b1509c`):** a non-blocking QUIC client checks for a disconnect before it reports `Connected`. A closed WebTransport connection frees its slot before waiting for the session's close reason, and does not wait after a timeout or reset.
    - **P1-2 (`0fd3aae`):** `ClientSession` decodes each message once, counts wrong-lane drops, and ignores messages once closed or failed.
    - **P1-3 (`ae5e6df`):** resume secrets and nonces are HMAC-SHA256 (`engine_core::digest::hmac_sha256`, RFC 4231 vectors). A native host without OS randomness refuses every connection, and `patina-net-server` exits at startup.
    - **P2-1 (`5dfc7ad`):** `/metrics` retries an interrupted read or write.
    - **P2-3 (`c0245ea`):** four stale networking statements corrected.
    - **P2-2 is not done.** The Studio network panel's background check thread is detached and unlabelled. The review rates it acceptable as is.
    - **Also fixed (`16f9152`):** `437efa7` broke `clippy -D warnings` on `wasm32-wasip1` with dead WebSocket code. It was caught before push.
    - **Verified at `c0245ea`:**
      - fmt;
      - Clippy `-D warnings` on `engine_net` (default, quic, test-hooks, quic+test-hooks, wasm32 lib and examples, wasip1 lib and tests), `engine_core`, `engine_mcp`, `engine_editor`, `engine` and `engine_scene`;
      - `engine_net --features quic,test-hooks`: 101 lib tests plus integration tests;
      - 57 wasip1 lib tests under wasmtime;
      - every command of CI's wasmtime step, run locally;
      - `engine_mcp` stdio `net` and `engine_editor` `net_panel`;
      - cargo-deny;
      - `browser_transports.mjs` (8 sections) and `browser_session.mjs` in Chromium 159 and Firefox 159.
    - **Intermittent, not fixed:** in 1 of 9 Chromium runs today, the page saw the server's WebTransport close as "Connection lost" instead of "closed by the echo server". The other 8 runs and every Firefox run passed. The cause is not known.
    - **CI on `1adb2e3`:** Browser 2D and Patina download pass.
      - CI failed in two jobs. Mesa Vulkan: the M6 sky pass took 4.034 ms against a 4.0 ms budget. The wasmtime step also failed. Its log needs a GitHub token this machine lacks, and every command in it passes here.
      - 2D frame budgets failed on SwiftShader GPU p95 (89 and 96 ms against 66.7 ms), as on `218c766`; see `patina-ci-flaky-specs-2026-12-11.md`.

25. **S8, `DedicatedSimHook` (`c937377`, `e6220c9`, `f5763a0`)** from `patina-networking-gaps-and-simhook-spec-2026-12-11.md`.
    - **`c937377`:** the `DedicatedSimHook` trait and `BuiltInMoveSim`, the old movement harness behind it. The checkpoint format (`PTCK` v1) has a golden digest on native and wasip1, and a bounded reader.
    - **`e6220c9`:** version 3 replay journals.
      - Contents: the `sim_id`, a starting checkpoint, and per tick the joins, inputs, leaves and world edits in the order the simulation received them.
      - Replay: `verify_and_bisect_replay_with(&journal, &mut sim)`.
      - Eviction: up to a checkpoint, past `max_frames` or 16 MiB of events. A tick over 64 KiB restarts the journal.
      - Loading: hardened against hostile bundles.
      - Studio and MCP: `replay_evidence_check` also records, reloads, replays and bisects a v3 built-in match (`sim_*` fields, digest `b427a580…` on native and wasip1). Studio shows it on a second line; the MCP stdio test asserts it.
    - **`f5763a0`:** the host.
      - `DedicatedServerHost<S = BuiltInMoveSim>` with `with_sim`.
      - Inputs are applied sorted by peer, input tick and arrival.
      - A player refused over its inputs leaves before the step.
      - `edit_sim` records world edits such as shard takeovers.
      - `journal_error()` and `journal_restarts()`.
      - Tests run a game simulation end to end past `max_frames`, with tamper bisection and a sim ID mismatch.
    - **Departures from the spec:**
      - one trait for live play and replay;
      - ordered per-tick events instead of separate join and raw-input lists;
      - no preset `sim_id` field, because the simulation is chosen in code;
      - an over-cap tick restarts the journal instead of dropping inputs.
    - **Measured** (`v3_journal_cost`, ignored test, Ryzen 7 9700X, release): recording costs nothing measurable.
      - With 64 players sending an input every tick and 1,024 entities, a step takes about 2.0 ms at p50, recording on or off.
      - With 128 players it takes about 3.6 ms, and the journal keeps the newest 1,600 ticks. Under the first design (a per-frame share of 16 MiB / `max_frames`), it would have restarted every tick from about 95 players.
    - **New Known gap:** an `edit_sim` on a world over about 48 KB of checkpoint restarts the journal each time. The built-in simulation's checkpoint stops recording past about 6,800 entities.
    - **Mutation-checked:** removing the Restore, the input sort, the restart, the pre-step refusal, the frame cost cap, the legacy-mix check, the input cap, the join placement check or byte eviction each fails a test.
    - **Verified at `f5763a0`:**
      - fmt;
      - Clippy `-D warnings` on every engine_net variant (wasm32 and wasip1 included) and on `engine_core`, `engine_mcp`, `engine_editor`, `engine` and `engine_scene`;
      - `engine_net --features quic,test-hooks`: 113 lib tests plus integration tests;
      - 69 wasip1 lib tests under wasmtime;
      - MCP stdio `net` and editor `net_panel`;
      - cargo-deny;
      - `browser_transports.mjs` 8/8 in Chromium 159 and Firefox 159, and `browser_session.mjs`.
    - **CI on `27feda5`:**
      - **Format check failed** on a line in a `quic_adapter` test I committed unformatted in `8b1509c`; fixed in `6f2bacf`.
      - **Windows failed** `websocket_echo_roundtrip_and_backpressure`. Its server closed with an unread frame, and on Windows that reset can lose the echo. Fixed in `7089b0b`, verified on Linux only.
      - **Browser 2D** failed at the runner's apt step (exit 100, infrastructure).
      - **Frame budgets** is the known SwiftShader p95 miss.
      - The wasmtime step's result is not readable without a token.

26. **CI on `42e09b7`.**
    - **Windows failed to build** the `dedicated_subprocess` test: `ReplayEvent` was imported for the Unix-only SIGTERM test, so it was unused on Windows and `-D warnings` stopped the build. Because cargo builds every test target before running any, no Windows tests ran, so the `7089b0b` WebSocket fix is still unverified there. Fixed in `4d87cb1`: the Unix test names the type by path.
    - **`engine_audio` warned of an unused `engine_platform`** on native builds; only the wasm32 output uses it. It is now a wasm32-only dependency (`0ce3d62`). Clippy is clean on native and wasm32, and the 29 native tests pass.
    - Format, Clippy, tests and license audit; macOS; wasmtime; and the Mesa Vulkan and GL readback jobs all passed.
    - **Browser 2D passed.**
    - **Frame budgets:** `town_day` and `navigation_town` missed only the SwiftShader GPU-window p95 (77.5 ms and 95.2 ms against 66.7 ms). Their CPU frame p95 passed (4.4 ms and 9.6 ms) and `breaches` was empty. This is the known hosted SwiftShader miss; the budgets were not changed.

27. **E. Two-namespace netem soak (`3e0d14b`), sudo approved for this only (hub #2441).**
    - **`net_soak` example:** QUIC and WebSocket bots against `patina-net-server`. Each joins through the session handshake, sends an input every tick and reconnects with its resume secret. It reports, per network profile and transport, state delay (arrival minus server tick time, against the quietest moment), state gaps, reconnects and server metrics. `--verify-replay` checks an exported journal.
    - **`tools/net_verify/netem_soak.sh`:** `patina-a`/`patina-b` joined by one veth pair (10.99.0.1/2) created inside the namespaces. It cycles six netem profiles on the two veth ends: clean; broadband 20±5 ms with 0.1% loss; wifi 40±20 ms with 1% loss, duplication and reordering; mobile 80±30 ms with 3% loss and 4 Mbit/s shared; bad 150±50 ms with 8% loss, duplication, 0.1% corruption and reordering; and a 15 s total outage.
    - **Host safety:** links, addresses, routes, rules, qdiscs and namespaces are recorded before setup, after setup, every 5 minutes and after teardown; any difference stops the soak, as does DBZFE or Clipper stopping. Every trial so far set up and tore down with the host namespace unchanged.
    - **Trials (6 QUIC + 2 WebSocket bots, `fps` preset):**
      - **Recovery from the outage works:** QUIC bots rejoined as the same player about 5 s after the link returned, and WebSocket bots kept their connection.
      - **QUIC states go stale under loss:** with 8% loss, state delay was 300 ms at p50, 3.2 s at p99 and 4.4 s at most. That fits states queuing in quinn's 64 KiB datagram send buffer behind a collapsed congestion window (several seconds of 60 Hz state).
      - **The WebSocket fallback delivers the outage's backlog:** after the outage it delivered about 15 s of stale states (p99 delay 16.6 s) before returning to 1 ms. This is the known stale-shedding gap, here on the native server path.
      - A first trial seemed to show QUIC never recovering. That was my client stalling on a blocking metrics scrape; it now scrapes on its own thread.
    - **3-hour soak, collected 2026-12-11 (`target/netem-soak/run-20261211`, built from `ec014fd` plus local changes, so before `279543a`):** 12 QUIC + 4 WebSocket bots, `fps` preset, seven 10-minute profiles cycled (clean, broadband, wifi, mobile, bad, 15 s outage, recovery), 10,806 s. The driver exited 0.
      - **Host safety:** the setup and teardown host diffs are empty ("host state identical to before"); `ip netns` lists nothing and no veth remains; DBZFE (`2923862`, `3594260`) and Clipper (`2475629`) kept their PIDs throughout. Nothing outside the two namespaces was touched.
      - **Server:** 648,027 ticks, tick p50/p95/p99 118/259/369 µs, 0 anomalies, 18,883 packets rate-limited, 72 MB in / 535 MB out; the exported journal replays (2,042 frames verified, no divergence).
      - **QUIC state delay (p50/p95/p99):** clean 71/166/169 ms; broadband 92/279/406; wifi 110/313/333; mobile 274/514/783; bad 475/2,645/3,665 ms (max 5.7 s). States queue under loss, as in the trials.
      - **WebSocket state delay:** clean 156/169/171 ms up to bad 714/3,344/5,516 ms. No WebSocket bot ever disconnected; after each outage, TCP delivered the backlog (outage-recovery p99 13.6 s, max 36.5 s). That is the server→client side of the stale-shedding gap; the browser/client side was fixed in `279543a`, after this build.
      - **Problem found, QUIC rejoin after an outage is slow and uneven:** after the three 15 s outages, all 12 QUIC bots were back after about 2 min the first time, 20+ min (2 bots still out into the next clean profile) the second, and about 5 min the third. Meanwhile each missing bot's reconnect closed about once a second (7,354 "QUIC connection closed" events in all; 8,255 offline bot-seconds of 129,600), 3 handshakes timed out and one resume was refused as expired. The server's rate-limited count jumped at each outage (5,887, then 12,151, then 18,883), so the leading suspect is the server rate-limiting or refusing reconnects from the same address while the old connection is still timing out. The trials' "rejoined in about 5 s" held for 6 bots, not 12. Not yet investigated; it needs a fix and a re-run (sudo for another soak needs Peter/Matthew).
      - All 16 bots were welcomed at the end.

28. **P1-1: rigs and spline terrain rebuild only when they change (`79af10c`).**
    - Both bridges kept re-tessellating every authored rig and hill on every tick. They now keep what each entity was built from: its config, placement bits, the sizes of cropped attachment images, and whether its mesh children still exist. Any change rebuilds it; nothing else does. The shared pieces live in `engine_render::oblique_sync`.
    - A playing rig still rebuilds each tick, since its pose changes. A cropped attachment rebuilds when its image finishes loading or is replaced.
    - Tests count rebuilds for a static hill (once in 120 ticks; again on move, node edit, lost child, hide and show), for paused against playing rigs, and for an image that loads late. Each guard was mutation-checked.
    - Release measurement, 20 paused puppets and 20 static hills: 120.6 µs per tick before, 17.9 µs after.
    - GPU readbacks passed on Mesa Vulkan and GL; `puppet_workshop` and `rolling_ridge` passed in Chromium on WebGPU and WebGL2.
29. **P1-5: sprite atlases may use the WebGPU side (`a987fdf`).**
    - PNG sources and packed PNG/PSD atlases go up to 4096 px. An atlas that fits 2048 × 2048 is still packed within it, so existing content and WebGL2 devices are unaffected. Layered PSD documents stay at 2048 px (every layer is decoded).
    - Pages past 2048 px are flagged `webgl2_fallback_exceeded` with a plain note in `warnings` in the shared preview. MCP returns it and Studio shows it; native Aseprite pages, which already reached 8192 px, are covered too.
    - The packer and the MCP animator crop now use checked `u64` arithmetic and `try_from`.
    - The spec's `gpu.rs` change was not needed: `using_resolution` already lifts the texture limit to the adapter's.
30. **P1-6a: exported sprite actors stop at walls (`a6bc872`).**
    - The exported player moved the actor by writing its `Transform`, so it walked through solid tiles and hitboxes. `engine_sprite::drive_actor` now moves an actor with a solid collider, or solid sprite hitboxes, as a `Character2d`; an actor with neither still moves freely. Actors the player switches away from stop.
    - Test: an actor at x = 16 held toward a wall at x = 48 rests at x = 44, while a collider-free actor travels the full 96 px. It fails with the old movement.
    - `authored_scene` still passes in Chromium on WebGPU and WebGL2.
    - The spec's renaming of the export menu to "Export sprite scene" was not done. The real-game export work (queue item 3) is meant to make "Export game" accurate.

31. **P1-4: the ECS replication plugin plays against a real server (`9d3ba8c`).**
    - `NetReplicationPlugin::remote_client(preset, transport, session)` joins `patina-net-server` or any `DedicatedServerHost` over any client transport through the session handshake. The `Welcome` supplies the player and avatar; queued inputs go out each fixed tick once welcomed; snapshots land in the ECS world. Refusals and disconnect reasons are kept on the resource.
    - Tests (`tests/ecs_remote_replication.rs`): a headless App joins a real host over QUIC with TLS 1.3 and over the WebSocket fallback, holds right for 20 ticks, and its ECS avatar matches the server's position. A plaintext WebSocket join without the server's opt-in is refused and reported, with nothing sent. Mutation-checked (no input sent, no snapshot applied).
    - The in-process path is unchanged; its test passes natively and under wasmtime on `wasm32-wasip1`. Clippy is clean with and without `quic`, on wasm32 and on wasip1.
    - The spec's remote client sent raw `MoveInput2d` bytes, which the real server drops; this one goes through the session.
    - **Not done:** the spec's ECS listen-server host. It needs an in-memory transport pair that the host and the local player can each own (`SimulatedLink` needs both ends pumped together). Filed as open item 6.

32. **Real-game export, slice 1: shared starter pack (`44da502`).** The tile palette, the `sample.npc` / `sample.player_spawn` / `sample.prop` components and the starter prefabs moved from `engine_editor` to `engine_scene::starter`; Studio re-exports them. MCP sessions now register them and `patina.behavior`, so an agent can describe, search and edit Meadowbrook's guide, props and spawn (before, MCP could not resolve them). Test: `meadowbrook::agents_can_inspect_and_edit_meadowbrooks_starter_components`.
33. **Real-game export, slice 2: painted tile layers (`0d82e47`).**
    - The starter art atlas composition moved out of the Studio viewport into `engine_scene::starter_art` (feature `starter-art`), with the starter PNGs (`crates/engine_scene/assets/starter`). Studio's `atlas_uvs` and Wang tables now come from `engine_scene::starter`, so Studio and games cannot drift.
    - `engine_tilemap::starter` builds painted layers as a tilemap with Studio's rules (plain tiles, plus dirt paths and tall grass blended on a half-tile dual grid). Export writes `assets/patina/starter_atlas.png`; the player draws the layers and makes the Collision layer solid (`starter::collision_kind`, Play mode's rule). Layers painted from their own tileset image are refused.
    - Proof: builder tests (dirt patch, 16 px grid, Meadowbrook); MCP paints and exports with the exact Studio atlas; a painted Linux export copied out of the project boots with `tilemaps=1 tile_colliders=1`; `tools/export_verify/painted.mjs` found the meadow tile pixel-exact and the tall grass blended in Chromium WebGPU and WebGL2.
    - Next: starter props, NPCs and the player spawn (visuals, solidity, `Character2d`, camera follow), then scripts and dialogue, then lights/materials, then the Meadowbrook proof.

34. **Real-game export, slice 3: starter actors (`7f7e729`).**
    - `engine_sprite::starter_play`: starter player spawn, characters and props get sprites from the starter art (feet on the tile's bottom centre, y-sorted). The first spawn in scene order is a physics player at `move_speed`; solid props block with a box matching Play mode's 0.62-tile radius; characters walk Play mode's patrols. Export accepts `sample.npc`, `sample.player_spawn` and `sample.prop`.
    - Camera follows the player inside the painted map with the clamp Studio's Play mode now shares (`starter::clamp_camera`, `starter::painted_bounds_px`). The game view is 320 x 180; Studio's Play frame is 640 x 360, so the game shows a smaller window of the same map (Camera2d zoom is whole-number only).
    - `sample.npc` gained `look` (villager/guide), because export flattens away the prefab name Studio used to choose the art. That changed the starter prefab fingerprint, so the bundled Meadowbrook replay was re-pinned: with the old fingerprint ignored it still reaches the recorded checkpoint digest.
    - Proof: `engine_sprite/tests/starter_play.rs` (wall, oak, first spawn, patrol span; mutation-checked); MCP export keeps flattened starter components; a Linux export with `--smoke-move 1,0` stops at the wall (`player=232,96`); `tools/export_verify/starter.mjs` passes on Chromium WebGPU and WebGL2; `tools/export_verify/build_scenes.py` rebuilds the proof scenes through MCP. The original authored-scene export (`authored.mjs`) still passes on both backends.
    - Next: scripts (`patina.behavior` packaged and compiled, E/Space interact, dialogue banner), then lights/materials, then the full Meadowbrook proof.

35. **Real-game export, slice 4: scripts; Meadowbrook exports and plays (`85f340e`).**
    - `engine_script::scene_play`: Script Workspace compiler registry, 20 Hz authority tick, nearest scripted entity within 1.85 tiles, `say` to the local player. Export accepts `patina.behavior`, compile-checks every attached script (file and line of the first error) and instance parameters, and ships sources in `scene.json` under `scripts`. The player runs scripts on an integer-nanosecond 20 Hz clock; E/Space talks; a hint and a dialogue banner use the examples' pixel font (now proportional). Studio shares the parameter conversion, radius and speaker name.
    - The `authored_scene` player now needs `script text` features (release workflow, docs and export hint updated; xtask reads required features).
    - Proof: scene_play unit tests; MCP exports the unchanged Meadowbrook template with its script and refuses a broken one at `guide.pscript line 7`; Studio's export path exports Meadowbrook; a Linux export walks to Rowan and prints his greeting (`--smoke-interact`); `tools/export_verify/meadowbrook.mjs` passes in Chromium WebGPU and WebGL2 (hint, E, greeting text in the console and on screen). Original `authored.mjs` still passes.
    - Not yet played by exports: script tweens, camera cues and other domain commands; Studio's export is still synchronous on the UI thread; export reads saved scripts, not unsaved drafts. Next: lights/materials and colliders, then non-blocking Studio export and the remaining parity items (slice 6).

36. **Real-game export, slice 5: colliders, point lights, materials (`5be02c6`).**
    - Export accepts `engine.collider2d`, `engine.point_light2d`, `engine.material2d` and `engine.tile_surface_filter`. Material definitions are validated and shipped with their shader and textures (the player's `MaterialPlugin` binds them by path). Point lights turn on the additive PostLights pass at the Medium look, GL capped at Medium so WebGL2 shows them. Spot lights are refused (they need the calibrated ADR-0007 lit look). Authored colliders replace starter boxes. The player needs `materials` too.
    - Proof: starter_play test (authored cottage collider wins); MCP tests (collider + point light export, spot refused, material ships with shader, invalid definition refused); Linux export stops at a collider-only fence (`player=168,96`); `lit.mjs` (luma 246 near the lamp vs 199 away) and `material.mjs` (426/426 texels dyed, plain sign exact) on Chromium WebGPU and WebGL2; painted/starter/meadowbrook/authored checks re-run green.
    - Gaps: Studio's map viewport does not draw lights or materials (the game shows more than Studio); native material and light rendering is not image-checked (headless smoke does not render); spot lights and dynamics are not exported. Next: slice 6, parity cleanup (non-blocking Studio export, dry-run preflight).

37. **Real-game export, slice 6: shared dry run and background export (`a165910`).**
    - `preflight_export` runs every export check without writing and returns an `ExportPlan` (entities, painted tile layers, scripts, asset files, estimated bytes, player ready, warnings). MCP `scene_export` takes `dry_run` (tool is now `PreviewOrWrite`: read-only sessions may dry-run, real exports need `--write`). Refusals naming an entity get `path: scene/entities/<id>`.
    - Studio's Export window checks on open and on target/scene change, shows the plan or the blocker, disables Export until the check passes, and runs checks and exports on a worker thread with a spinner.
    - Proof: MCP read-only dry run of Meadowbrook (script, entity count, 1 asset file, nothing under `exports/`), read-only export denied, spot-light refusal path; Studio panel test (check runs off the UI thread, not repeated for an unchanged scene, background export digest equals a direct export). Meadowbrook and material browser proofs on WebGPU/WebGL2 and the Linux lit/Meadowbrook smokes re-run green.
    - Gaps: export errors are still message strings inside the structured MCP failure (one `export_error` code; entity path only when the message names one), not per-issue codes; Studio's Play view is 640×360 while games are 320×180; script tweens/camera cues, dynamics and spot lights are not exported; Studio's map viewport does not draw lights or materials. Item 3 is otherwise done; moving to item 4.

38. **WebSocket clients shed stale datagrams under congestion (`279543a`).**
    - The browser client stops handing frames to the socket while `bufferedAmount` is at 4 × (64 KiB + 16), the native write buffer's size, and flushes on poll. With lane shedding (`WsFallbackAdapter`), at most half the send queue holds unreliable frames and the oldest is dropped for a newer one (native and browser). Dropped frames move from `packets_sent` to `packets_dropped_stale`.
    - Proof: two unit tests (queue keeps the newest states and never drops reliable ones; an unconnected adapter keeps 8 newest of 100, 92 shed); `browser_transports.mjs` congestion step in Chromium and Firefox: 128 kept, 372 shed, states 372–499 arrive in order. Full browser transport check and `engine_net` tests pass.
    - Not covered: the server side's own backlog shedding (unchanged) and the soak's WebSocket outage backlog, which is server→client; the soak running now predates this change.

39. **ECS listen server (`240f34a`), the rest of P1-4.**
    - `memory_pair` (each end pumped on its own) + `ListenServerPlugin`: the host's `DedicatedServerHost` serves remote players on any transport and its own player in memory through `MultiTransportAdapter`; the host's player joins via `NetReplicationPlugin::remote_client`, so it takes the same handshake, authenticator, inputs and snapshots. `run_listen_server_check` backs MCP `net_preset` op `listen_check` and Studio's **Run listen server check**.
    - Proof: `tests/ecs_listen_server.rs` (host + remote in memory and over the WebSocket fallback, both moving, both worlds settle on the server's positions; mutation-checked; the in-memory test passes under wasmtime on wasm32-wasip1); MCP read-only `listen_check` test; memory pair unit tests.
    - Not covered: a native-vs-Wasm state-digest comparison of the listen check (the test passes on both but does not compare digests); a listen host over QUIC/WebTransport is not separately tested (same `MultiTransportAdapter` path as the WebSocket test).

40. **Item 4 started: audit claims reproduced against `bad7866` (hub #2472).** An 18-agent pass reproduced each claim in `patina-studio-robustness-audit-2026-12-11.md` and `patina-scripting-audit-2026-12-11.md` with a test, and a second agent checked each verdict. Counts in the audits were not trusted; only claims with a failing test at HEAD are fixed. Of 100 claims, 73 reproduce, 21 are not bugs, 5 are already fixed and 1 is unclear (scripting P0-2d, a 10^4-file `extends` chain) (e.g. Studio P1-6a/b/d, P1-2b/c, P0-2a symlink-loop crash, scripting P2-1/P2-3 overflow claims).
    - **Fixed `a67ba41`, scripts nested too deeply overflowed the stack (scripting P0-2a/b/c).** 100,000 parentheses, a 100,000-term `+1` chain, 200,000 `-` or 20,000 nested ifs (all under the 256 KiB scene cap) aborted Studio, export preflight or a game; so did endless proc recursion with raised limits. Parser cap `MAX_NESTING_DEPTH` 128 (counts operator-chain steps too, which the audit's proposed fix missed), VM cap `MAX_VM_NESTING` 256. `tests/script_nesting.rs` runs on a 1 MiB stack, aborts with the caps removed, and passes under wasmtime.
    - **Fixed `eff7f64`, corrupt checkpoints (scripting P0-5a/b).** Missing declared state/params restored as Void; `u64::MAX` counters panicked on the next line spoken. Restore validates fields, counters (1..=2^62) and timer orders; allocation is checked; `schedule_trigger` returns `Result`. `tests/checkpoint_restore.rs` fails with the checks removed.
    - **Fixed (path slice), Studio file operations left the project (Studio P0-1a/b/c/e/f/g, P2-1a).** Creating a script named `../x` or an absolute path, moving to `../outside`, renaming to an absolute path, a scene whose `patina.behavior.asset` is `../victim.pscript` (read on open, deleted by Trash, overwritten by Save) and a tileset `../../../../tmp/x.png` all reached files outside the project. New `engine_scene::project_path` (`validate_rel`, `resolve_rel` for scene-relative `..` that stops at the project folder, `confined_join`, which also refuses symlinks out). Every `FieldKind::Asset` value is now validated as a project-relative path in the registry, so MCP `set_property`, the Inspector and loaded scenes get the same refusal. Studio create/rename/move/trash/undo, file relocation, script save/load/open, `set_layer_tileset` and the viewport's PNG loader all go through it. `renamed_atlas` no longer subtracts pointers (hard rule 1); it picks the occurrence whose replacement changes exactly `meta.image`. `tests/project_path_confinement.rs` (6 tests) all fail on the old code.
    - **Fixed (Trash slice), Trash and Undo File Action lost work (Studio P1-1a/b1/c/d).** Trash read the file into RAM and deleted it (gone on exit or crash); its sidecar stayed orphaned; Undo of Trash overwrote a newer file at the path; Undo of Create deleted a script edited since; file undo survived switching projects. Trash now moves the file and its companions into `.patina-trash/<n>/` (the scan skips dot-folders); Undo moves them back only if the path is free, else keeps the record and says why; Undo of Create removes only the untouched template; opening a project clears file undo; the Files panel logs a refused undo. `tests/file_trash_undo.rs` (5 tests) all fail on the old code. Also fixed Studio's web build, broken since `85f340e` by a call into `engine_sprite` (not linked on the web).
    - **Fixed (drafts slice), panel drafts lost on close (Studio P0-4a/b/c).** Material Editor text and applied revisions, Sprite Author settings and applied hitbox/settings revisions, and an unapplied animator state machine lived only in egui panel state; closing the window or opening another project dropped them with no prompt. Each panel now reports its unsaved drafts; Studio copies them into `StudioState::ui_unsaved_drafts` after every frame, `has_any_unsaved_changes` counts them, and the Unsaved Changes prompt's Save saves them first (the animator applies through the undoable property command; a failure keeps the window open) and Discard drops them. Tests in `material_editor`, `sprite_author` and `animator_panel` (the material and animator ones fail with the close-guard line removed).
    - Gap: those panel drafts still live in UI state, so MCP cannot read them (read-parity hard rule 4). Moving material, sprite and animator drafts into `StudioState` behind commands is its own slice. Reselecting another entity still drops an unapplied animator draft (the audit's lesser case).
    - **Fixed `bdb07d5`, tile edits at the edge of tile space (Studio P2-4a).** Flood fill and scene validation overflowed i32 near `i32::MIN/MAX` (debug panic; release filled one tile). Saturating window (`FLOOD_FILL_BEHIND`/`AHEAD`), checked neighbour steps, `unsigned_abs` in validation. `tests/flood_fill_bounds.rs` fails on the old code.
    - **Fixed (GPU slice), Studio GPU crashes (Studio P0-5a, P0-5a2, P0-5c, P0-5c-headless, P0-5d).** A PNG wider or taller than the device limit, or a 16-bit PNG, reached `create_texture`/`write_texture` and wgpu's default handler panicked; a window or `--headless --size` past the limit did the same; a missing window, surface, adapter or device hit `expect`. PNGs are now checked from the header before decoding (refused with a warning) and 16-bit channels are stripped to 8; the surface is clamped to the device limit; a headless size that is not a real pixel count or exceeds the limit is an error; startup failures end Studio with a message via `exit_error`. Tests: `runner::size_tests`, `viewport_gpu::external_png_tests`, `tests/headless_capture_size.rs` (panics in wgpu on the old code). Not done: a GL backend fallback for desktop Studio (P0-5d's suggestion) is a feature that needs its own GL test run.
    - **Fixed `e7cbd21` and (span slice), `usize` in saved script data (scripting P0-3a/b).** `ExecutionLimits` caps and `Span.start/end` (saved in ASTs, compiled behaviors and diagnostics) were `usize`. Both are `u32`; sources are capped at `MAX_SOURCE_BYTES` (16 MiB, one "Script too large" error); `Span::range()`/`text()` give checked slicing; Studio and tests slice through them. Golden JSON tests (limits, span) pass on native and on wasm32 under wasmtime; a value past `u32` is refused.
    - Gap (pre-existing, not fixed here): Studio's Files-panel create/rename/move/trash have no MCP tool (audit P0-1a note). Item 4 is bug fixes only; it needs its own command-bus slice.
    - **Fixed (job-pool slice), a `JobPool` could give a different result from the serial path (scripting P0-1a/b/b2).** (a) The timer cap was checked at commit and rolled back to the invocation's own start, after later same-instance work had built on it: with a pool a bell rang twice where the serial path rang once. The cap is now checked during evaluation against what earlier commits left queued (carried in the pool's state tokens). (b) Handlers that reach a `SharedWorld` query ran on worker threads; they now go to the serial lane. (b2) A handler calling a procedure that touches the shared world was not flagged; `CompiledProc` gains `uses_shared_world` (serde default), and flags are computed on the linked maps through the call graph, so a child's override counts for inherited handlers. Tests: `tests/runtime_state_audit.rs` (5, native and wasm32 under wasmtime); the three audit tests failed on the old code.
    - **Fixed (autosave slice), a dirty map in another tab had no crash-recovery file (Studio P1-7a).** `tick_autosave` only looked at the active map, so painting on map A and switching to clean map B stopped A's minute timer and never wrote its `.autosave.json`. Parked maps now advance their own timers and write their own recovery files (same pause rules: not during Play or the recovery prompt). Test: `two_map_tabs.rs::autosave_protects_a_dirty_parked_map_while_the_active_map_is_clean` (failed on the old code). Still open (P1-7b/c/d): script, prefab and audio loop-point drafts have no recovery file at all; adding them needs a recovery prompt per document type, with MCP access, so it is a feature slice, not a one-line fix.
    - **Fixed (imported-sprite input slice), unchecked numbers from sprite files in the viewport (Studio P1-4c1/c2).** A frame's atlas page went through `as usize` (could wrap to another page on wasm32), `x + w` could overflow `u32` (a debug-build panic), and a zero-size page or `pixels_per_unit` of 0 gave infinite UVs. Page indices use `usize::try_from`, UV sums are taken in `f64`, and empty pages and non-positive densities are errors. Unit tests in `viewport_gpu/imported.rs`; the 32-bit page refusal can only be checked on a 32-bit build, which this crate's wasm target does not run tests on.
    - **Fixed (script checks slice), four scripting audit items.** P0-5c: a host query or pure procedure returning a value of the wrong type was stored in state, and the runtime's next checkpoint then failed its own restore; the VM now refuses it (PS0201, rolled back). P1-4a: `schema_hash` concatenated names with no framing (`x`,`Int` hashed like `xInt`) and ignored access footprints; strings are length-prefixed (`u64` LE), lists counted, and access hashed. A golden value passes on native and wasm32. This changes every artifact hash, so the bundled starter replay was re-pinned with `record_starter_replay` (llvmpipe): only the final digest changed; the clean frame is byte-identical. P1-3a: a second `proc` with the same name silently replaced the first; now PS0101. P1-6a: `patina.behavior` apply turned a non-string `asset` into the guide script and swallowed insert errors; both are now errors naming the field. Tests: `runtime_state_audit.rs`, `script_type_rules.rs` (all failed on the old code).
    - **Fixed (script syntax slice), silently accepted wrong code (scripting P1-1a, P1-2a).** `tile(...)` turned a non-number, an out-of-range value, an unknown or repeated name, or a missing `x`/`y` into 0; each is now a PS0001 error at the argument, and `-2147483648` (unwritable before) works. `on interact(player: Int)` compiled because handler parameter types were parsed and thrown away; `HandlerDecl` keeps them (`param_types`, serde default) and a mismatch is PS0104 with a quick fix. Tests in `script_type_rules.rs` (failed on the old code; pass on wasm32).
    - **Fixed (asset literal slice), `asset("...")` only worked as a state/param default (scripting P0-4).** Elsewhere it was `Asset<Any>`, so `set key = asset("keys/b.key")` or `key == asset(...)` on an `Asset<Key>` failed to compile. A literal now takes the kind its context expects (assignment, argument, return, the other side of `==`/`!=`), in its type and its constant; two different concrete kinds still do not mix. With this, every reproduced item in the scripting audit is fixed.
    - **Fixed (project scan slice), opening a project could hang or list phantom files (Studio P0-2b/c/d).** The Files scan followed symbolic links with `is_dir()`: two links to `.` made it effectively endless, one loop listed every file about 40 more times, and a FIFO named `*.prefab.json` (or `patina.project.json`) blocked the open forever. Entry types now come from `DirEntry::file_type()`; links are skipped (as `engine_sprite` already refuses them), only regular files are read, depth stops at `MAX_PROJECT_SCAN_DEPTH` (32), prefab names are read only up to `MAX_PREFAB_SCAN_BYTES` (1 MiB) and the manifest up to 1 MiB. Each skip is a `ProjectScanNote` with a stable code (`project.scan.symlink_skipped`, `.not_a_file`, `.too_deep`, `.prefab_too_large`, `.prefab_unreadable`) logged to the Console. Gap: MCP has no project file listing at all (the Files-panel gap above), so these notes are not yet readable over MCP. Tests: `project_scan_hardening.rs` (4; the audit's 3 failed or hung on the old code).
    - **Fixed (rename references slice), renaming a script edited the map behind the undo stack (Studio P0-3a/b).** Renaming or moving a `.pscript` rewrote `patina.behavior.asset` straight into the open map and, if the map was clean, saved it with the error ignored (`let _ =`). Scene undo could not revert it, and a failed save left the map clean but the disk stale. The rewrite is now grouped `SceneEdit::Set` edits on the map's undo stack (one step), the map shows unsaved, and nothing is auto-saved; undoing the file operation issues the reverse edits. Tests: `project_file_ops.rs` (3, failed on the old code). Still open: maps in other tabs and maps not open are not updated by a rename (they keep the old path and show a missing-script problem); file operations still have no MCP tool.
    - **Fixed (idle loop slice), an idle Studio window used a whole CPU core (Studio P1-3, P2-3).** The event loop was `ControlFlow::Poll` forever. Measured under Xvfb on Meadowbrook: 10.00 CPU-seconds per 10 s idle before, 0 after. Studio now waits for input or for the repaint egui asked for (`WaitUntil`); warm-up frames and Play mode still run continuously, and the egui repaint callback no longer turns delayed repaints (cursor blink) into immediate ones. A skipped frame now asks for another: an outdated surface is reconfigured, a lost one recreated from a kept `wgpu::Instance`, a timeout retried; freed egui textures are released instead of dropped. The keyboard, Files-keyboard and screenshot acceptance runs pass windowed. Unit test: `runner::control_flow_tests`.
    - **Fixed (folder picker slice), Browse… froze Studio while the dialog was open (Studio P1-2a).** The New/Open project panel ran zenity/kdialog/osascript/PowerShell on the UI thread. The picker now runs on a named thread; the panel polls its result (asking for a repaint every 100 ms meanwhile, since Studio now sleeps when idle) and shows "Choosing…". Unit test in `new_project.rs`.
    - **Fixed (imported-sprite reload slice), viewport hot reload of imported sprites (Studio P1-4a, P1-4b2; P1-4b1 partly).** Changes were detected by (mtime, size) stamped after reading, so an edit during the read or a same-size edit within the timestamp's resolution was missed for good; stamps now count only once their mtime is 2 s older than the read, and until then the import is checked again. A failed import was re-read and re-parsed on the render thread every 350 ms; it now waits for its source, its `.import.json` or its folder to change. The failure is logged once per distinct error. Gap (P1-4b1): the error is not yet in Studio's Problems list or readable over MCP; that needs import validation outside the GPU renderer.
    - **Fixed (external texture slice), viewport PNGs never reloaded or unloaded (Studio P1-5a/b/c1/c2).** An external PNG (and its Aseprite `.json`) was loaded once per session: edits never showed, a PNG missing at first stayed blank after it was created, every project's textures stayed on the GPU after switching projects, and each kept a full CPU copy of its pixels. Each texture now has a probe: files are re-stamped every 500 ms (with the 2 s settle rule) and reloaded on change, a missing file is looked for again every second, switching project or scene drops the old textures, and only Aseprite sheets keep their pixels. GPU test `external_textures_follow_the_files_and_the_open_project` (llvmpipe; a mutation that disables the recheck fails it).
    - **Fixed (script draft recovery slice), unsaved script edits lost on a crash (Studio P1-7b).** Only maps had autosave. Unsaved `.pscript` drafts are now written every minute (same pause rules as maps) to `<script>.autosave.json` ({asset, source}). When the script is next loaded, a recovery file newer than the script that names it comes back as an unsaved draft, with a warning in the log; the file on disk is untouched until Save, and Discard returns to it. Save and Discard delete the recovery file. A stale file (older than the script) or one naming another script is ignored. Tests: `script_workspace::recovery_tests` (3). Still open: prefab and loop drafts (P1-7c/d), and drafts are not readable over MCP.
    - **Fixed (prefab and loop draft recovery slice), unsaved prefab and loop-point edits lost on a crash (Studio P1-7c/d).** The one-minute draft autosave now also writes dirty prefab drafts (the prefab JSON) and loop drafts (`{loop_start_samples, loop_end_samples}`, u64) to `<file>.autosave.json`. Reopening the prefab or sound brings a newer recovery file back as an unsaved draft (prefab ids must match; loop ranges must fit the track) with a log warning. Each draft removes its own recovery file on save, discard or rename. The shared rules (16 MiB cap, regular files only, ignore when older than the file) are in `draft_recovery.rs`, which the script drafts now use too. Tests: `prefab_editor` and `media_editor` recovery tests, `draft_recovery::tests`. Gap: drafts and recovery state are not readable over MCP.
    - **Mistake caught:** `6cafd74` (span `u32`) broke `xtask`'s `loc-check`, which I had not compiled; fixed in the next push. From now on I run `cargo check --workspace --all-targets` before pushing a type change.
    - Item 4: every reproduced scripting audit item is fixed. Remaining reproduced Studio item: P1-4b1 (imported-sprite errors in Problems and over MCP; needs import validation outside the GPU renderer). Autosave now covers maps, parked maps, scripts, prefabs and loop points.

### Open, in order (Peter's queue, hub #2439; sudo for the netem soak approved in #2441)

1. **E. Collect the 3-hour netem soak** (item 27) and report it. Done 2026-12-11: host safe, replay verified; QUIC rejoin after an outage is slow (item 27). Sudo covers only this soak (#2441): `modprobe sch_netem veth`, namespaces `patina-a`/`patina-b`, one veth pair 10.99.0.1/2, netem on those ends only, removed afterwards. Never touch `enp6s0`, `br-winvm`, routes, firewall, sysctls or any existing interface, namespace or qdisc.
2. **Real-game export:** Meadowbrook exporting one-click from Studio and over MCP through the same commands, running as a real game on Linux native and web. Start from `patina-export-studio-mcp-spec-2026-12-11.md` and `patina-first-playable-hour-examples-audit-2026-12-11.md`, reproducing every claim first.
3. **Studio robustness and scripting crashes/data loss** (`patina-studio-robustness-audit-2026-12-11.md`, `patina-scripting-audit-2026-12-11.md`), reproduced bugs only. In progress (item 40).
4. **Browser WebSocket client sheds stale unreliable datagrams under congestion.** Done in `279543a` (item 38).
5. **Lean Rust graphics first slice** (`patina-lean-graphics-plan-2026-12-10.md`, `patina-3d-research-2026-12-11.md`, `patina-lean-3d-first-slices-2026-12-11.md`), once 1-2 have landed or are honestly blocked.
6. **ECS listen-server host** (rest of P1-4). Done (item 39).

**Slice C gap closed** (`279543a`): the browser WebSocket client now sheds stale datagrams under congestion.

**External blockers:** physical Safari 26.4+, a second machine on another network, and a public HTTPS + HTTP/3 endpoint (Matthew decides about opening ports on Homebase). On Homebase itself, Firefox audio needs a sound server.

**System incident (hub #2348).** `playwright install-deps webkit` upgraded Homebase's shared Mesa 26.0.8 → 26.2.4, libdrm 2.4.131 → 2.4.134 and a GStreamer plugin. No services were restarted, and DBZFE and Clipper kept their PIDs. Revert is awaiting a decision. Run no further apt changes without approval, and only `--no-upgrade` with explicit packages.

## Active handoff state

_Historical: the record before Claude took over on 2026-12-11. The Current owner section above supersedes it. Browser-to-server play has since shipped._

- **Status:** Antigravity landed the hosted CI fixes (`e41cf7f`), `README.md` scope clarification (`82d63ec`), Sprite Editor hitboxes (`ec7c312`), unified Studio + MCP Export menu & all-3-OS standalone proof (`35820cb`), 2D Sorting Groups & Hardware Stencil Sprite Masks (`10451a9`), MCP-5 Isolated Debugger Control & Shared World-Comment Pin Parity (`0d6e6cc`), `sprite_masks` probe clamp fix (`4ecac63`), Reflected 2D GPU Particle Emitter Authoring (`8e644c2`), Build-Junk Cleanup Hard Rule & Helper (`98c9899`), Reflected 2D Spatial Audio Emitter Authoring (`1cb87b8`), draft ADR-0013 removal per `#2313`/`#2314` (`2e590b3`), `signal_ferry` probe stabilization (`28da56b`), Dynamic 2D Physics Studio Gizmos/Play Preview/MCP Parity (`821e6c2`), Studio 2D UI Accessibility & Material Authoring Parity (`b6b72c6`), MCP-6 Shared Entity Lifecycle Commands & Headless 2D Level Proof (`8cd15ee`), 2D Skeletal Bones/Skinning/IK/Sprite Swapping (`06450ed`), 2D Spline Terrain (`50f2aaa`), Layered PSD Import (`f700634`, finishing all software-verifiable items in the expanded 2D creator roadmap on `TODO.md`), **Networking Foundation Slices 1–11** (`574ec19`, `7af689e`, `ed36f5c`, `f5acbc2`, `66f3de0`, `503ee5d`, `64b8e8f`, `6f6cdd8`, `1c0bcb5`, `e176c50`, `e86c5f2`), **Hosted CI & Browser Input-Latching Hardening** (`de2f7ba` — hosted **`CI` `48731524512` 6/6 GREEN**, **`Browser 2D` `48731524498` & `48737936042` back-to-back 19/19 GREEN**, **`Patina download` `48731524465` 3/3 OS GREEN**), and **Slice 12 Release Polish & Studio/MCP Networking Parity** (12/12 Studio ↔ MCP networking panel parity with `Deployment preflight` and `Schema manifest`, expanded `docs_search` keyword discovery for `net_preset`, and complete `[Unreleased]` entries in `CHANGELOG.md`).
- **Homebase disk state (`df -h /`):**
  - Before `python3 tools/cleanup_build_junk.py`: `/dev/md3 935G | 657G used | 231G avail | 75% /`
  - Deleted: **72.7 GiB** (16.2 GiB `target/debug/examples`, 56.5 GiB `target/debug/deps` — 178 stale test/bin executables + 1,225 older duplicate dep artifacts).
  - After: `/dev/md3 935G | 593G used | 296G avail | 67% /`
- **Completed in this batch:**
  - **Slice 12 — Studio/MCP Networking Parity & Release Notes (`engine_editor`, `engine_mcp`, `CHANGELOG.md`):**
    - `crates/engine_editor/src/net_panel.rs`: added `Deployment preflight` (`check_deployment_preflight`) and `Schema manifest` (`SchemaManifest::default_2d_for_game`) controls & status readouts so Studio's Networking panel matches all 12 ops of MCP `net_preset`.
    - `crates/engine_mcp/src/net.rs` & `tests/cases/net.rs`: expanded `net_preset` tool description (staying well under the 32 KiB `tools/list` budget) and verified `docs_search` surfaces `net_preset` for `"quic"`, `"preflight"`, and `"dedicated"`.
    - `CHANGELOG.md`: updated `## [Unreleased]` with full entries for networking foundation Slices 1–11, layered PSD import, 2D spline terrain, 2D skeletal rigging, MCP-6, Studio UI accessibility & material authoring, and dynamic 2D physics gizmos/debugger parity (used automatically by `tools/distribution/bundle.py`).
    - Verified: `cargo fmt --all -- --check`, strict Clippy (`-D warnings`) on `engine_editor` & `engine_mcp`, `engine_editor` `net_panel` test, `engine_mcp --test stdio net`, **1,049/1,049** `--workspace --features engine/mesh3d` tests, and **7/7** SDK bundle tests. Hosted `Browser 2D` (`48737936042` on `e86c5f2`) confirmed back-to-back **19/19 GREEN**.
  - `e86c5f2`: **Networking Foundation Slice 11** (`MultiTransportAdapter`, non-blocking loopback-guarded `WsServerAdapter`, `patina-net-server --ws-fallback-bind`, live `tests/cross_transport_quic_ws.rs`, `README.md` & `QUICKSTART.md` guide links).
  - `de2f7ba`: **Hosted CI & Fixed-Timestep Browser Input-Latching Hardening** — verified full-board GREEN on GitHub Actions: **`CI` `48731524512` 6/6 GREEN** (Linux `fmt`/Clippy/tests/QUIC TLS 1.3/`size-report --release`/`cargo-deny`, `windows-latest`, `macos-latest`, Mesa Vulkan, Mesa GL, Wasmtime WASI including `engine_net`/`rig2d`/`spline_terrain`/`engine_sprite_import`), **`Browser 2D` `48731524498` 19/19 GREEN** (WebGPU + WebGL2), and **`Patina download` `48731524465` 3/3 OS GREEN** (`linux-x86_64`, `windows-x86_64`, `macos-aarch64`). Hosted `2D frame budgets` (`48729410761`) confirmed **4/4 GREEN**.
  - `e176c50`: **Networking Foundation Slice 10** (fixed-point `SnapshotInterpolator2d`, `ShardRouter::check_ownership`, live two-shard encrypted Native QUIC TLS 1.3 pop-free border handoff `shard_handoff_quic.rs`, `TODO.md` N1/N2/N3 status update).
  - `1c0bcb5`: **Networking Foundation Slice 9** (standalone headless `patina-net-server` binary gated behind `quic`, opt-in read-only localhost HTTP `/metrics` & `/metrics.json`, `--export-replay`, and live separate-OS-process QUIC/HTTP/replay integration test `dedicated_subprocess.rs`).
  - `6f6cdd8`: **Networking Foundation Slice 8** (transport-agnostic `DedicatedServerHost` `p50/p95/p99 = 7/10/10 µs` on Native QUIC TLS 1.3 + Prometheus text export, a Chromium page-script probe of WebTransport failure against a closed port (see networking Known gaps), Studio/MCP `dedicated_metrics`).
  - `64b8e8f`: **Networking Foundation Slice 7** (per-game `SchemaManifest` + fail-closed authorized packet inspector, zero-config local `Play ×2` Host+Client Native QUIC TLS 1.3 runner via `PinnedInviteCode` `2ec5-5a5c`, Studio/MCP `play_x2` + `schema_manifest`).
  - `503ee5d`: **Networking Foundation Slice 6** (bounded privacy-redacted `NetReplayJournal` `9,911 B` JSON / digest `c5a5cc4ae4afa4d4`, exact first-divergent-tick bisection to `Some(18)`, optional game-owned `IntegrityHook` seam, Studio/MCP `replay_evidence_check`).
  - `66f3de0`: **Networking Foundation Slice 5** (ECS `NetReplicationPlugin` bridge sharing one loop across offline `Net::single()` & online `Net::coop()`, hostile parser fuzz `92 ns/case` / `103 ns/case` WASI, 12-bot `WifiJitter` soak `p95/p99 = 22/28 µs` / `69 B/bot/tick` / `11/11` honest bots zero-starvation / `1,238` flood packets shed, deployment preflight, Studio/MCP `hardening_check` + `preflight`).
  - `f5acbc2`: **Networking Foundation Slice 4** (quarantined native encrypted QUIC TLS 1.3 wire adapter via `quinn` + `rustls`, ALPN `patina-1`, 0-RTT disabled, constant-time SHA-256 leaf pinning, RFC 9221 datagrams `~10.7 µs/pkt` + bounded streams, wrong-pin rejection, Studio/MCP `quic_check`).
  - `ed36f5c`: **Networking Foundation Slice 3** (deterministic Rollback/Lockstep/Rewind/MMO Shard Handoff in `modes.rs` `~125 µs` native / `~165 µs` WASI digest `d67c46d15956066b`, browser `WebTransportAdapter`, playable `coop_relay` `905.6 KB` Brotli passing real Chromium WebGPU & WebGL2, Studio/MCP `modes_check`).
  - `7af689e`: **Networking Foundation Slice 2** (`WsFallbackAdapter`, authoritative `ReplicationServer`/`ReplicationClient`, server-side `InterestScope` security filtering, delta bitpacking `113 B -> 50 B` / `~735 ns/client`, prediction reconciliation, live native TCP WebSocket test, Studio/MCP `replication_check`).
  - `574ec19`: **Networking Foundation Slice 1** (`engine_net` sans-I/O protocol core, `NET_API_VERSION = 1` traits, bounded bitstream `18 B/input` / `~153 ns/pkt`, `PeerRateLimiter` & `ReplayWindow`, exact-match handshake with single-use rotated resume tokens, seeded adverse-network simulator, `Net::*()` presets, `tests/custom_backend.rs`, reflected `engine_scene::net`, Studio `net_panel`, MCP `net_preset`, 1,023/1,023 mesh3d workspace tests).
  - `f700634`: Layered PSD Import (`engine_sprite_import::psd`, `.psd` recipes & `Layout::PsdLayers`, Studio layer UI, MCP + export, `psd_atelier` 1,067.2 KB Brotli on WebGPU & WebGL2, Mesa Vulkan/GL `psd_gpu`, 1,012/1,012 mesh3d workspace tests).
  - `06450ed`: 2D Skeletal Bones, 4-Bone Linear-Blend Skinning, Analytic 2-Bone IK, Fixed-Tick Clips & Live Sprite Swapping (`rig2d`, `puppet_workshop` 946.8 KB Brotli, 999/999 mesh3d workspace tests).
  - `8cd15ee`: **MCP-6** Shared Entity Lifecycle Commands (`entity.spawn`, `entity.delete`, `component.remove`) & Headless Complete 2D Level Proof (`mcp6_e2e.rs`, hosted `Browser 2D` `48704624261` **15/15 GREEN**).
  - `b6b72c6`: Studio 2D UI Accessibility & Material Authoring Parity (`menu_access.rs` + `material_editor.rs`, 990/990 mesh3d workspace tests).
  - `821e6c2`: Dynamic 2D Physics Studio Gizmos, Live Play Preview & MCP Debugger Parity (`engine.rigid_body_2d` / `engine.joint_2d`, 988/988 mesh3d workspace tests).
  - `28da56b`: Stabilized `tools/input_verify/ferry.mjs` against slow-WebGL2 screenshot overshoot — hosted `Browser 2D` (`48699779629`) confirmed **15/15 GREEN** on WebGPU + WebGL2.
  - `2e590b3`: Cleanly removed parked draft ADR-0013 per `#2313`/`#2314` to stay 100% on 2D work only.
  - `1cb87b8`: Reflected 2D Spatial Audio Emitter Authoring (`engine.audio_emitter_2d`, `AudioPlugin` voice sync, Studio near/far reach gizmos, MCP parity, unified export bundling, 979/979 mesh3d workspace tests).
  - `98c9899`: Added Matthew's build-junk cleanup hard rule to `AGENTS.md` + `tools/cleanup_build_junk.py` (reclaimed 229.8 GiB, dropping `/` from 92% to 67%).
  - `8e644c2`: Reflected 2D GPU Particle Emitter Authoring (`engine.particle_emitter_2d`) — hosted `Browser 2D` (`48696759718`) confirmed **`authored_scene` (with live particles) AND `sprite_masks` PASSED on BOTH WebGPU and WebGL2**!
  - `4ecac63`: Aligned `sprite_masks` travel clamps with browser probes — hosted `Browser 2D` (`48694126723`) turned **`sprite_masks on WebGPU and WebGL2` GREEN** and hosted `2D frame budgets` (`48694126751`) passed 4/4 GREEN.
  - `0d6e6cc`: MCP-5 Isolated Debugger Control & Shared World-Comment Pin Parity (`engine_debug::debug_pins::store`, Studio Comments dock inline Edit, `patina-studio --verify-replay --json --ignore-project-digest`, MCP `debug_session` + `debug_pins`, 968/968 workspace tests with `mesh3d`, 37/37 MCP stdio tests).
  - `10451a9`: 2D Sprite Sorting Groups & Hardware Stencil Sprite Masks (`SortingGroup`, 8-channel `SpriteMask`/`SpriteMaskInteraction`, reflected `engine_scene` components, Studio viewport + Inspector, Mesa Vulkan/GL + 3D M2–M6 29/29, `sprite_masks` 874.9 KB Brotli).
  - `35820cb`: Unified Studio + MCP Export menu & all-3-OS standalone player bundling (hosted `Patina download` passed on Linux, Windows, and macOS).
  - `ec7c312`: Sprite Editor per-frame & per-clip hitboxes (PNG recipes + native `.ase`/`.aseprite`).
  - `82d63ec`: Clarified `README.md` scope as a general-purpose 2D-first engine.
  - `e41cf7f`: Fixed Windows `unused_mut`, WASI import gate, Meadowbrook starter replay digest, and slow-runner timing in `quarry.mjs`/`ferry.mjs`.
- **Homebase transfer stashes:** `f2c257097122c928b55f7002d9aa3a75b6998062` (original hitbox draft) is superseded by `ec7c312` on `main`.

**Next steps**

1. **Next slices (for Claude's morning pickup or continued autonomous execution):**
   - **Multi-Browser & Real-Internet Playtest Gate:** real-internet two-machine co-op soak + Safari 26.4 / Firefox WebTransport interop check (requires physical non-Linux devices / public HTTPS+HTTP/3 endpoint).
   - **Phase 2 3D M7–M9** (when Matthew directs resuming 3D) or **Lean Graphics API** (only after Matthew decides on Peter's research per `#2313`/`#2314`).
   - **All software-verifiable items in Expanded 2D are complete. The Networking Foundation (Slices 1–11) is not:** browser-to-server play is still open (see Current owner above and [Known gaps](networking.md#known-gaps)). The earlier tallies were (`1,049/1,049` mesh3d workspace tests, `25/25` `engine_net` WASI, `36/36` `engine_net --features quic`, `19/19` hosted Chromium WebGPU + WebGL2 examples including `coop_relay` + `webtransport_fallback.mjs`, hosted `CI` 6/6 GREEN across Linux/Windows/macOS/Mesa/WASI/QUIC/`cargo-deny`, hosted `Patina download` 3/3 OS GREEN).
   - Preserve all standing hard rules (WebGPU primary + WebGL2 fallback, no GUI-only features, pointer-width clean, preserve 3D M2–M6 builds/tests, `CARGO_INCREMENTAL=0`, run `python3 tools/cleanup_build_junk.py` before every push, check `cargo-deny` whenever adding new crates) and stop cleanly around ~3% weekly usage for Claude's morning handoff.

**Completed at transfer (`08ede47`).** `a741281` gates four real games on desktop and two Chromium backends. `87e875c` shares the Navigation Town map, gate and ladder with a 360-tick reproducible playtest. `92f802f` implements the empty-project command in Studio, MCP and Rust. Local receipts include `target/performance-exact.log`, `target/performance-frame-proof.log`, `target/town-bot-exact.log`, `target/project-create-webgpu.log`, `target/project-create-webgl2.log` and `target/empty-project-exact.log`.

## In progress

_Historical, as above._

- **First-hour sprite authoring.** `7571610`, `2a18bc8` and `842f68e` add native Aseprite parsing, PNG recipes and stable-handle runtime loading/reimport. The native/WASI corpus checks 38 file and composition cases. The playable Aseprite desk exercises indexed palette switching, separate PNG frame downloads and desktop hot reload. `603e0a2` adds the shared Studio/MCP import editor. The exact staged tree passed 22 real stdio tests, Studio import, full mesh3d workspace tests and both Mesa suites. `b0b7738` streams embedded or linked tiles into live World2d tilemaps. `844936e` places both types on an empty scene and exports it from Studio, MCP or the SDK. The extracted Linux player verified source digests. Native Studio and both Chromium backends matched the reference pixels, including the complete 1,024-pixel tile layer. `453053d` and `4480702` add the deterministic animation-state graph, actual player bindings and its Studio/MCP editor. Native/WASI matched a 6,000-tick digest. Native and both browser backends raised the courier flag and fired its event once. Empty project creation is verified. The complete Sprite Editor remains open.
- **Player feel.** `862df85` implements bar-synchronized stem changes, stingers, wall occlusion, cave echo, weather and surfaced footsteps. Echo Quarry passed both Chromium backends, including live WebAudio peaks above 0.41, authored cave mix and blocked raycasts. Listen on physical playback equipment for the final mix. Signal Ferry now drives independent launches from a keyboard and two simulated standard gamepads on Chromium WebGPU and WebGL2. `3716929` passed 27 input tests, two camera/script tests, strict native/wasm Clippy, both Mesa suites and the full mesh3d workspace. Native controller motors and their feel still need a hardware session. `aa825ca` adds optional Rapier2D, with a 67-body native/WASI golden over 6,000 ticks, four solver integration tests, exact-source workspace with mesh3d and both Mesa suites. The depot delivered a crate on native Vulkan and both browser backends. Its optional solver adds 363,596 Brotli bytes. Matthew owns the decision to expand it beyond boxes, circles and hinges.
- **Surface materials.** `640ef18` adds sprite and selected tile surface shaders. Native Vulkan and GL verified lit neutral pixels, indexed palettes, original caster masks, invalid shader recovery and retirement after the last owner. Both browsers matched eight pixel probes in each of four states, including fractional alpha.
- **2D-F diagnostics.** `b3f326e` records local Rust panics with a bounded journal and explicit save/settings policy. The real subprocess test recovered tick 3,673, including rollover, and recovered tick 59 from an interruption during tick 60. Studio and MCP inspect the local bundle. Core debugger on WASI remains blocked by its existing windowing dependency. Four-game frame-budget gates passed all 12 local captures. Review [the measurements and reproduction steps](frame-budgets.md) and the hosted workflow. The Navigation Town bot uses the playable town’s map and character path. Its 360-tick native/WASI digest is `d51ca8ef4c335bd0c0c427de4c9614c3305de767900cada5a3a06206d3d42d02`. Its deliberately jammed gate reports failure at tick 278. The empty project path also passed the local UI and browser export proof.
- **Networking.** Accepted owner order #2266. Read the December 10 networking security plan and supporting research with the brief. Preserve speed budgets, independent transport/mode/hosting, built-in presets and custom public implementations. An isolated localhost QUIC/WebTransport risk probe may proceed alongside current work. Foundation and later game modes follow expanded 2D. No networking feature is marked shipped.
- **Next implementation.** Superseded by the Current owner section above. Expanded 2D items are landed; browser-to-server networking was not then (it has since landed), and hosted `2D frame budgets` was red; next work awaits Matthew's direction (real-internet / multi-browser playtest, Phase 2 3D M7–M9, or Lean Graphics API decision per `#2313`/`#2314`) or additional gameplay polish/SDK packaging tasks.

## Done and verified

- Preview 1 at `fa0551e` is public. All six files downloaded and all three archive hashes matched. The extracted Linux SDK ran Studio headless, verified the 60-tick starter replay, answered MCP and produced a 680.7 KiB Brotli web game. All three hosted operating systems verified extraction, replay and export. Local receipts are in `target/preview-downloads/verified.json` and `target/preview-public-proof.log`. [Release](https://github.com/mclol0/Patina-Engine/releases/tag/v0.1.0-preview.1) · [Publication](https://github.com/mclol0/Patina-Engine/actions/runs/48673524126).

- `544d124` and `980d4ea` integrate shaped world and retained UI text, MSDF/raster caches, named font fallback, AccessKit, ARIA, IME, focus and assist preferences. Both Chromium backends exercised English/Japanese/Arabic at 100% and 200% and read the Harbor captions. A real AT-SPI client navigated Harbor and read its dialogue. Native HarfBuzz supplied an independent glyph oracle. The staged source passed the mesh3d workspace tests, strict native and browser Clippy, Mesa and all-feature license/source/bans checks. Physical screen-reader output and controller feel are still manual gates.

- `4485035` adds scrubbable 2D cinematics, scene bindings and shared Studio/MCP sampling. Gate Intro exercises a 30-second floodgate encounter. WASI matches the native timeline digest. Both Chromium backends reproduced the same two sampled states, and the sample emitted audible WebAudio. The exact staged source passed workspace tests with mesh3d, Mesa Vulkan/GL, targeted engine bindings and native/wasm Clippy.

- `46826c0` and `3a061f7` implement terrain masks, weighted tile variants, refresh of collision and navigation, and shared undoable painting. Chromium WebGPU and WebGL2 players painted a wall, took a detour and crossed the reopened route. All 256 neighbour masks and the native/WASI digest passed.
- `a54dbf7` integrates fixed-step NPC decisions and perception with shared inspection. The 1,500-tick Town Day replay matched native/WASI. Both Chromium backends rendered selectable NPCs.
- `6d151d8`, `8139d34` and `8dba7ba` ship game-authored WGSL post effects, typed bindings, warm-up, retention of the last valid shader and shared Studio/MCP material editing. Saltworks runs water, heat and damage effects on WebGPU/WebGL2. Native Vulkan and GL read back the authored shader. The exact staged authoring source passed mesh3d workspace tests, both Mesa suites, strict Clippy and dependency policy checks. Receipts in `target/material-authoring-staged.log` and `target/material-proof`.

- `55a9cc5` includes the save CLI and linked SDK guides. `b74458b` shortened the README and consolidated the size table. The older release package at `1f72151` passed the isolated Linux download/replay/export and both hosted Linux and macOS packager jobs.
- `85fbd8a`, `1f19b64` integrated scene/LDtk navigation, stable scene identity and streamed entity deltas with the engine, Studio and MCP. The exact combined source passed native workspace tests with mesh3d, both Mesa backends, strict Clippy, feature-enabled area/tile integration tests and WASI scene tests. Chromium persisted a moved ranger through page reload. Desktop import preserved the 62,095-byte snapshot and screenshot (SHA-256 `82064360f5b4230346759cc2af784bc4c831e7c66fb375764e6e9a9150b40ff6`).
- `730c460` gives WebGPU adapter limits and its own quality selection. Chromium 159 on Dawn Vulkan/SwiftShader and explicit ANGLE WebGL2 presented the same six pixel probes in each of three World2d modes. The browser CI archives six PNGs and two adapter records. Strict native/wasm Clippy, the mesh3d workspace and both Mesa readbacks passed.
- `5fb121d` weighted paths, shared flow fields and physics steering. Two hundred agents matched native/WASI golden `c05e24206ae905496da208bf48ff706bde81abfa0e208f808f332aaa08fa07ae`. `35db9c6` fixed-step profiling and the headless bot matched across both targets. `6140470` native/IndexedDB save slots passed interrupted-process, bounded recovery and portable golden tests.
- Prior batches delivered localization `963b889`, fixed-tick tweens `44d9361`, shared command host `5f1b563` and the original standalone 2D systems through `14cb081`. The original 2D batch passed 769 native tests with mesh3d and 161 WASI tests.

## Blocked

Representative mobile and 1080p lighting timings need physical GPU hardware. Windows video capture needs a Media Foundation encoder and latency measurements. Verifying an external game replay requires the adopting project.

## Verification

From the repo root export `PATH="$HOME/.cargo/bin:$PATH"` and `CARGO_TARGET_DIR="$PWD/target"`. Reuse this target directory. Run formatting and strict Clippy on touched crates, then `cargo test --locked --workspace --features engine/mesh3d`. Match the native Mesa Vulkan and GL regression steps and Wasmtime commands in CI. For new browser gates use the pinned Playwright version and commands in `.github/workflows/browser-2d.yml`. Run `cargo xtask size-report --release` for new web acceptance scenes. Ignored local receipts include `target/scene-authoring-staged.log`, `target/webgpu-primary-regression.log`, `target/browser-2d-evidence` and `target/terrain-paint.log`.
