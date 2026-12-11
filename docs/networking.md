# Patina Networking Foundation (`engine_net`)

Patina's networking foundation keeps **transport**, **simulation mode**, and **hosting**
independently selectable behind one versioned, synchronous, sans-I/O public API
(`NET_API_VERSION = 1`, `#![forbid(unsafe_code)]`, pointer-width clean across 64-bit native and
32-bit Wasm).

## Honest Scope & Security Boundaries

- **Patina is open source and clients control their own machines.** Wire encryption and compact
  binary encoding stop casual packet sniffing, bit-flipping, forgery, and replay — they do **not**
  make a game cheat-proof. Server authority, input-only clients, per-tick sanity budgets, and
  interest filtering stop cheating.
- **No hand-rolled cryptography.** Wire ciphers, TLS 1.3 handshakes, and AEAD tags belong to
  vetted libraries (`rustls`/`quinn`) or the browser (`WebTransport` / `wss://`).
- **No engine account system.** Authentication, bans, and persistence belong to the game via the
  opaque [`Authenticator`] hook (bounded at 4 KiB per ticket).
- **Current status:** Foundation Slices 1–2 ship the sans-I/O protocol core, versioned public
  traits (`TransportAdapter`, `SimulationMode`, `NetCodec`, `Authenticator`), bounded bitstream
  codec, deterministic token-bucket rate limiters & sliding replay window, exact-match versioned
  handshake with single-use rotated resume tokens, seeded adverse-network simulator, one-line
  presets with Studio + MCP parity, conformance test kit, `WsFallbackAdapter` (bridging live
  WebSocket onto `TransportAdapter` with honest degraded stale-snapshot shedding), and the
  authoritative replication + spatial/ownership/team interest-security boundary + acknowledged-
  baseline delta snapshots + server input sanity anomaly detection + deterministic client
  prediction reconciliation (`replication.rs`). Native QUIC (`quinn`/`rustls`) and browser
  `WebTransport` wire adapters follow next; full ECS auto-replication, rollback/lockstep, and
  multi-shard handoff follow in Phases C–F.

## One-Line Presets (Rust, Studio, & MCP Parity)

Choose a preset by game type, then tweak named settings or swap any trait:

```rust
use engine_net::Net;

let coop = Net::coop().players(4).dedicated();
let fps  = Net::fps().players(24).competitive();
let mmo  = Net::mmo().view_radius(120.0).visible_entities(150);
```

- **Studio:** Select the scene in the Inspector and expand **Networking presets & conformance**
  under `scene.properties.network_session` to pick from the 7 plain-English preset cards, inspect
  live structured `NetWarning`s, undo/redo changes, or run the adverse-network conformance check.
- **MCP:** Call `net_preset` (`op: "list" | "set_preset" | "conformance" | "replication_check"`) or edit
  `scene.properties.network_session` directly via `transaction_apply` (`scene.property.set`),
  `docs_search`, `scene_properties`, `undo`, and `redo`.

## Bring Your Own Networking (`NET_API_VERSION = 1`)

Four coarse-boundary public traits let games replace any piece without forking Patina (verified in
`crates/engine_net/tests/custom_backend.rs` using only the public API):

- `TransportAdapter` — `poll(now_ms, out)`, `send(peer, lane, bytes)`, `disconnect`, `security`, `stats`
- `SimulationMode` — tick-batch authority strategy (`accept_input`, `step_tick`)
- `NetCodec<T>` — bounded `encode` / `decode` inside engine-enforced `CodecLimits`
- `Authenticator` — game-owned opaque ticket check returning `Result<PlayerId, AuthRefusal>`

## Measured Foundation Numbers (Homebase, Linux x86_64)

Measured with full validation, bounds checking, replay windows, and rate limits enabled
(`cargo test --locked -p engine_net -- --nocapture`, debug-optimized test profile):

- **Input frame wire size (`InputFrame`, 4-byte payload):** `18 bytes` bitpacked
- **Encode + validated decode cost:** `~151 ns/packet` (`0.151 µs/packet`)
- **Authoritative interest-filtered delta snapshots (`run_replication_check`):**
  - Full 4-entity baseline: `113 bytes` -> Single-entity acknowledged delta: `50 bytes` (`-55.8%`)
  - Full spatial + owner + team interest filter + delta diff + bitpack encode + validated decode:
    `~735 ns/client` (`0.735 µs/client`)
  - Negative wire check: `OwnerOnly`, other-team `TeamOnly`, and out-of-radius entities are
    provably absent from the peer's wire bytes; hostile unowned/out-of-bounds/spam inputs are
    clamped and recorded as structured `AnomalyEvent`s; client prediction reconciles server blocks
    deterministically on both 64-bit native and `wasm32-wasip1`.
- **Conformance suite (`run_conformance_profile`):** PASS across `InProcess`, `Lan`,
  `WifiJitter`, `BadMobile`, and `DegradedWebSocket` on both 64-bit native and `wasm32-wasip1`
  (verifying plaintext transport refusal, auth hook refusal, schema mismatch rejection, pre-active
  datagram drops, malformed packet shedding, duplicate replay dropping, flood rate-limiting, and
  single-use resume-token rotation), plus live native TCP `WsFallbackAdapter` roundtrip.
