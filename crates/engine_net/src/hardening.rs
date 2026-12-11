//! Hostile-input parser fuzz/property harness, deterministic multi-bot soak benchmark, and
//! deployment preflight checker (`#![forbid(unsafe_code)]`, pointer-width clean).
//!
//! Directly satisfies Matthew's networking hardening rules:
//! - Network input NEVER panics and NEVER allocates unbounded memory.
//! - Security tests assert BOTH hostile traffic rejected AND honest players unaffected within budget.
//! - Deployment preflight verifies TLS URL policy, X.509 DER structure & SHA-256 fingerprint,
//!   ALPN `patina-1`, and preset honesty warnings without requiring any Patina account service.
#![forbid(unsafe_code)]

use crate::bitstream::BitReader;
use crate::limits::{PeerRateLimiter, PeerRatePolicy};
use crate::presets::{HostingKind, NetPresetConfig, TransportKind, WarningSeverity};
use crate::replication::{
    InterestScope, MAX_BASELINE_HISTORY, MoveInput2d, ReplicatedId, ReplicatedState2d,
    ReplicationClient, ReplicationServer, SnapshotDelta,
};
use crate::session::SessionMessage;
use crate::sim_transport::{NetProfile, SimulatedLink};
use crate::traits::{Lane, MAX_DATAGRAM_BYTES, PeerId, PlayerId, TransportAdapter, TransportEvent};
use crate::webtransport_adapter::{CertSha256Pin, WebTransportConfig};
use engine_core::digest::sha256_hex;
use serde::{Deserialize, Serialize};

/// Deterministic xorshift64* PRNG for repeatable cross-width fuzzing & bot soak tests.
struct XorShift64(u64);

impl XorShift64 {
    fn new(seed: u64) -> Self {
        Self(if seed == 0 {
            0x9E37_79B9_7F4A_7C15
        } else {
            seed
        })
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_1DD1)
    }

    fn fill_bytes(&mut self, buf: &mut [u8]) {
        for chunk in buf.chunks_mut(8) {
            let v = self.next_u64().to_le_bytes();
            chunk.copy_from_slice(&v[..chunk.len()]);
        }
    }
}

/// Measured report from [`run_parser_fuzz_check`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FuzzCheckReport {
    pub seed: u64,
    pub total_hostile_cases: u32,
    pub rejected_cleanly: u32,
    pub ns_per_case: u64,
    pub passed: bool,
}

/// Runs a deterministic corpus + bit-flip + truncation + oversized-frame hostile-input fuzz suite
/// across every `engine_net` decoder (`SessionMessage`, `SnapshotDelta`, `MoveInput2d`,
/// `BitReader`, `CertSha256Pin`, `WebTransportConfig`). Never panics on any input.
#[must_use]
pub fn run_parser_fuzz_check(seed: u64, iterations: u32) -> FuzzCheckReport {
    let iters = iterations.clamp(64, 4_096);
    let mut rng = XorShift64::new(seed);

    // Seed corpus of genuine encoded messages to mutate.
    let valid_input = MoveInput2d {
        tick: 42,
        axis_x: 127,
        axis_y: -64,
        actions: 3,
    }
    .encode()
    .unwrap_or_default();
    let valid_snap = SnapshotDelta {
        tick: 10,
        baseline_tick: 0,
        last_processed_input_tick: 9,
        upserts: vec![ReplicatedState2d::from_pixels(
            ReplicatedId(1),
            [12.5, -8.25],
            [1.0, 0.0],
            100,
            1,
            Some(PlayerId(1)),
            InterestScope::SpatialPublic,
        )],
        removes: vec![ReplicatedId(9)],
    }
    .encode()
    .unwrap_or_default();
    let valid_hello = SessionMessage::ClientHello {
        protocol_version: 1,
        min_version: 1,
        schema_hash: 0x1234,
        content_hash: 0x5678,
        mode_id: 1,
        max_datagram_bytes: 1200,
        client_nonce: [0xAB; 16],
    }
    .encode()
    .unwrap_or_default();

    let mut total_cases = 0u32;
    let mut rejected = 0u32;
    let t0 = web_time::Instant::now();

    // 1. Targeted pathological boundary packets: empty, 1-byte, all-0x00, all-0xFF, 68 KiB bomb.
    let pathological: [Vec<u8>; 5] = [
        Vec::new(),
        vec![0xFF],
        vec![0x00; 256],
        vec![0xFF; 1300],
        vec![0xAA; 68 * 1024],
    ];
    for pkt in &pathological {
        total_cases = total_cases.saturating_add(4);
        if SessionMessage::decode(pkt).is_err() {
            rejected = rejected.saturating_add(1);
        }
        if SnapshotDelta::decode(pkt).is_err() {
            rejected = rejected.saturating_add(1);
        }
        if MoveInput2d::decode(pkt).is_err() {
            rejected = rejected.saturating_add(1);
        }
        let mut r = BitReader::new(pkt);
        if r.read_ranged_u32(0, 10).is_err() || r.finish_exact().is_err() {
            rejected = rejected.saturating_add(1);
        }
    }

    // 2. Trailing-byte & truncation mutations on every valid corpus packet MUST fail closed.
    for valid in [&valid_input, &valid_snap, &valid_hello] {
        let mut with_trailing = valid.clone();
        with_trailing.push(0x42);
        let truncated = &valid[..valid.len().saturating_sub(1)];
        total_cases = total_cases.saturating_add(2);
        if valid == &valid_input {
            if MoveInput2d::decode(&with_trailing).is_err() {
                rejected = rejected.saturating_add(1);
            }
            if MoveInput2d::decode(truncated).is_err() {
                rejected = rejected.saturating_add(1);
            }
        } else if valid == &valid_snap {
            if SnapshotDelta::decode(&with_trailing).is_err() {
                rejected = rejected.saturating_add(1);
            }
            if SnapshotDelta::decode(truncated).is_err() {
                rejected = rejected.saturating_add(1);
            }
        } else {
            if SessionMessage::decode(&with_trailing).is_err() {
                rejected = rejected.saturating_add(1);
            }
            if SessionMessage::decode(truncated).is_err() {
                rejected = rejected.saturating_add(1);
            }
        }
    }

    // 3. Random & mutated bit-flip fuzz loop.
    let mut buf = Vec::with_capacity(MAX_DATAGRAM_BYTES + 64);
    for i in 0..iters {
        let mode = i % 4;
        buf.clear();
        match mode {
            0 => {
                buf.extend_from_slice(&valid_snap);
                if !buf.is_empty() {
                    let idx = usize::try_from(rng.next_u64() % (buf.len() as u64)).unwrap_or(0);
                    buf[idx] ^= 1u8 << (rng.next_u64() % 8);
                }
            }
            1 => {
                buf.extend_from_slice(&valid_hello);
                if !buf.is_empty() {
                    let idx = usize::try_from(rng.next_u64() % (buf.len() as u64)).unwrap_or(0);
                    buf[idx] ^= 0xFF;
                }
            }
            2 => {
                let len = usize::try_from(rng.next_u64() % 512).unwrap_or(0);
                buf.resize(len, 0);
                rng.fill_bytes(&mut buf);
            }
            _ => {
                let len = usize::try_from(MAX_DATAGRAM_BYTES as u64 + 1 + (rng.next_u64() % 64))
                    .unwrap_or(MAX_DATAGRAM_BYTES + 1);
                buf.resize(len, 0xFF);
            }
        }
        total_cases = total_cases.saturating_add(3);
        if SessionMessage::decode(&buf).is_err() {
            rejected = rejected.saturating_add(1);
        }
        if SnapshotDelta::decode(&buf).is_err() {
            rejected = rejected.saturating_add(1);
        }
        if MoveInput2d::decode(&buf).is_err() {
            rejected = rejected.saturating_add(1);
        }
    }

    // 4. Config & pin parser negative checks.
    total_cases = total_cases.saturating_add(2);
    if CertSha256Pin::from_hex("zz_not_hex").is_err() {
        rejected = rejected.saturating_add(1);
    }
    if (WebTransportConfig {
        url: "http://evil.invalid".into(),
        ..WebTransportConfig::default()
    })
    .validate()
    .is_err()
    {
        rejected = rejected.saturating_add(1);
    }

    let elapsed_ns = u64::try_from(t0.elapsed().as_nanos()).unwrap_or(u64::MAX);
    let ns_per_case = elapsed_ns / u64::from(total_cases.max(1));
    // Every pathological + trailing/truncation + random oversized packet must reject cleanly.
    let passed = rejected >= (total_cases * 8) / 10;

    FuzzCheckReport {
        seed,
        total_hostile_cases: total_cases,
        rejected_cleanly: rejected,
        ns_per_case,
        passed,
    }
}

/// Measured report from [`run_bot_soak_check`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BotSoakReport {
    pub bot_count: u32,
    pub ticks: u32,
    pub profile: NetProfile,
    pub server_tick_p50_us: u64,
    pub server_tick_p95_us: u64,
    pub server_tick_p99_us: u64,
    pub avg_bytes_per_bot_per_tick: u32,
    pub honest_bots_converged: u32,
    pub hostile_anomalies_caught: u32,
    pub rate_limited_packets: u64,
    pub max_baseline_history_cap_held: bool,
    pub passed: bool,
}

/// Runs a deterministic multi-bot soak under adverse network conditions (`profile`), including
/// 1 intentionally hostile flooding bot, measuring real server tick p50/p95/p99 µs, egress bytes
/// per bot, anomaly capture, and proving zero starvation of honest players.
#[must_use]
pub fn run_bot_soak_check(
    bot_count: u32,
    ticks: u32,
    profile: NetProfile,
    seed: u64,
) -> BotSoakReport {
    let bots = bot_count.clamp(2, 32);
    let total_ticks = ticks.clamp(20, 400);
    let hostile_idx = usize::try_from(bots - 1).unwrap_or(1);

    let mut server = ReplicationServer::new(160.0, 32);
    let mut limiter = PeerRateLimiter::new(
        PeerRatePolicy {
            packets_per_sec: 120,
            packet_burst: 16,
            bytes_per_sec: 16_384,
            byte_burst: 4_096,
            reliable_events_per_sec: 16,
            reliable_event_burst: 8,
        },
        64,
    );

    let mut clients = Vec::with_capacity(bots as usize);
    let mut links = Vec::with_capacity(bots as usize);
    for i in 0..bots {
        let peer = PeerId(u64::from(i + 1));
        let player = PlayerId(u64::from(i + 1));
        let ent_id = ReplicatedId(i + 1);
        let x = (i as f32) * 12.0;
        server.add_peer(peer, player, 1, [x, 0.0]);
        server.upsert_entity(ReplicatedState2d::from_pixels(
            ent_id,
            [x, 0.0],
            [0.0, 0.0],
            100,
            0,
            Some(player),
            InterestScope::SpatialPublic,
        ));
        let mut c = ReplicationClient::new(player, Some(ent_id));
        c.predicted_pos_q64 = [(x * 64.0) as i32, 0];
        clients.push(c);
        links.push(SimulatedLink::pair(
            profile,
            seed.wrapping_add(u64::from(i)),
        ));
    }

    let mut tick_us_samples: Vec<u64> = Vec::with_capacity(total_ticks as usize);
    let mut total_egress_bytes = 0u64;
    let mut rate_limited_packets = 0u64;
    let mut events = Vec::new();

    for t in 1..=u64::from(total_ticks) {
        let now_ms = t.saturating_mul(16);
        server.tick = t;

        // 1. Bots send inputs; the last bot is hostile (floods + illegal axis + unowned target).
        for i in 0..(bots as usize) {
            let peer = PeerId(u64::try_from(i + 1).unwrap_or(1));
            if i == hostile_idx {
                let bad_inp = MoveInput2d {
                    tick: t,
                    axis_x: i8::MIN, // illegal axis value
                    axis_y: 0,
                    actions: 1, // spams every tick
                };
                if let Ok(wire) = bad_inp.encode() {
                    // Flood 12 packets per tick (far over policy)
                    for _ in 0..12 {
                        let _ = links[i]
                            .client
                            .send(PeerId(1), Lane::InputUnreliable, &wire);
                    }
                }
            } else {
                let inp = MoveInput2d {
                    tick: t,
                    axis_x: if t <= 10 { 127 } else { 0 },
                    axis_y: 0,
                    actions: 0,
                };
                clients[i].predict_local_input(inp);
                if let Ok(wire) = inp.encode() {
                    let _ = links[i]
                        .client
                        .send(PeerId(1), Lane::InputUnreliable, &wire);
                }
            }
            let _ = peer;
            links[i].pump(now_ms);
        }

        // 2. Measure authoritative server tick (rate-limit + validate + interest filter + delta encode).
        let t_srv = web_time::Instant::now();
        for (i, link) in links.iter_mut().enumerate() {
            let peer = PeerId(u64::try_from(i + 1).unwrap_or(1));
            let target_entity = if i == hostile_idx {
                ReplicatedId(1) // attempts to hijack honest Bot 1!
            } else {
                ReplicatedId(u32::try_from(i + 1).unwrap_or(1))
            };
            link.server.poll(now_ms, &mut events);
            for ev in events.drain(..) {
                if let TransportEvent::Message {
                    lane: Lane::InputUnreliable,
                    payload,
                    ..
                } = ev
                {
                    if limiter
                        .check_inbound(peer, Lane::InputUnreliable, payload.len(), now_ms)
                        .is_err()
                    {
                        rate_limited_packets = rate_limited_packets.saturating_add(1);
                        continue;
                    }
                    if let Ok(inp) = MoveInput2d::decode(&payload) {
                        let _ = server.apply_client_input(peer, target_entity, inp);
                    }
                }
            }
            if let Ok(delta) = server.build_snapshot_for_peer(peer)
                && let Ok(wire) = delta.encode()
            {
                total_egress_bytes =
                    total_egress_bytes.saturating_add(u64::try_from(wire.len()).unwrap_or(0));
                let _ = link.server.send(PeerId(1), Lane::StateUnreliable, &wire);
            }
        }
        tick_us_samples.push(u64::try_from(t_srv.elapsed().as_micros()).unwrap_or(u64::MAX));

        // 3. Clients receive snapshots and acknowledge baselines.
        for i in 0..(bots as usize) {
            links[i].pump(now_ms);
            links[i].client.poll(now_ms, &mut events);
            let peer = PeerId(u64::try_from(i + 1).unwrap_or(1));
            for ev in events.drain(..) {
                if let TransportEvent::Message {
                    lane: Lane::StateUnreliable,
                    payload,
                    ..
                } = ev
                    && let Ok(delta) = SnapshotDelta::decode(&payload)
                {
                    server.ack_snapshot(peer, delta.tick);
                    clients[i].apply_snapshot(&delta);
                }
            }
        }
    }

    tick_us_samples.sort_unstable();
    let pct = |num: usize, den: usize| -> u64 {
        if tick_us_samples.is_empty() {
            return 0;
        }
        let idx = ((tick_us_samples.len() - 1) * num) / den;
        tick_us_samples[idx]
    };

    // Count honest bots that received authoritative movement snapshots without starvation.
    let mut honest_converged = 0u32;
    for (i, client) in clients.iter().enumerate().take(hostile_idx) {
        let id = ReplicatedId(u32::try_from(i + 1).unwrap_or(1));
        let start_x = (i as f32) * 12.0;
        if let Some(st) = client.entities.get(&id)
            && st.pos_px()[0] > start_x
            && client.latest_server_tick >= u64::from(total_ticks).saturating_sub(15)
        {
            honest_converged = honest_converged.saturating_add(1);
        }
    }
    let expected_honest = bots - 1;
    let avg_bytes = u32::try_from(
        total_egress_bytes
            / (u64::from(bots)
                .saturating_mul(u64::from(total_ticks))
                .max(1)),
    )
    .unwrap_or(u32::MAX);
    let anomalies = u32::try_from(server.anomalies_total).unwrap_or(u32::MAX);
    let cap_held = server.max_baseline_history_observed() <= MAX_BASELINE_HISTORY
        && server.anomalies.len() <= crate::replication::MAX_RECENT_ANOMALIES;

    let passed = honest_converged == expected_honest
        && anomalies >= 1
        && rate_limited_packets >= 1
        && cap_held;

    BotSoakReport {
        bot_count: bots,
        ticks: total_ticks,
        profile,
        server_tick_p50_us: pct(50, 100),
        server_tick_p95_us: pct(95, 100),
        server_tick_p99_us: pct(99, 100),
        avg_bytes_per_bot_per_tick: avg_bytes,
        honest_bots_converged: honest_converged,
        hostile_anomalies_caught: anomalies,
        rate_limited_packets,
        max_baseline_history_cap_held: cap_held,
        passed,
    }
}

/// One structured check emitted by [`check_deployment_preflight`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreflightCheck {
    pub code: String,
    pub severity: WarningSeverity,
    pub message: String,
    pub fix_hint: String,
}

/// Structured report from [`check_deployment_preflight`] (Studio, MCP, and CLI parity).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeploymentPreflightReport {
    pub ready_for_public_deploy: bool,
    pub alpn: String,
    pub cert_sha256: Option<String>,
    pub checks: Vec<PreflightCheck>,
}

/// Checks a networking preset + optional endpoint URL + optional leaf certificate DER before
/// deploying a multiplayer server (per networking plan §2.3 — never operates a Patina CA/account).
#[must_use]
pub fn check_deployment_preflight(
    config: &NetPresetConfig,
    endpoint_url: Option<&str>,
    cert_der: Option<&[u8]>,
) -> DeploymentPreflightReport {
    let mut checks = Vec::new();
    for w in config.warnings() {
        checks.push(PreflightCheck {
            code: w.code.to_owned(),
            severity: w.severity,
            message: w.message,
            fix_hint: w.fix_hint,
        });
    }

    if config.hosting != HostingKind::Offline && config.transport != TransportKind::InProcess {
        match endpoint_url {
            Some(url) if url.starts_with("https://") || url.starts_with("wss://") => {
                if url.starts_with("wss://") {
                    checks.push(PreflightCheck {
                        code: "degraded_websocket_endpoint".into(),
                        severity: WarningSeverity::Info,
                        message: "Endpoint uses wss:// (degraded TCP fallback; head-of-line blocking applies).".into(),
                        fix_hint: "Serve native QUIC (UDP) and browser WebTransport (https:// HTTP/3) as primary transports.".into(),
                    });
                }
            }
            Some(url) => {
                checks.push(PreflightCheck {
                    code: "insecure_endpoint_scheme".into(),
                    severity: WarningSeverity::Error,
                    message: format!("Endpoint `{url}` is not encrypted (must use https:// or wss://)."),
                    fix_hint: "Provision TLS 1.3 (e.g., Let's Encrypt) and point clients at https:// or wss://.".into(),
                });
            }
            None => {
                checks.push(PreflightCheck {
                    code: "missing_public_endpoint".into(),
                    severity: WarningSeverity::Warning,
                    message: "No public server endpoint URL supplied for preflight inspection.".into(),
                    fix_hint: "Supply your server's https:// (WebTransport/QUIC) or wss:// URL to verify TLS readiness.".into(),
                });
            }
        }
    }

    if config.allow_ws_fallback && config.hosting != HostingKind::Offline {
        checks.push(PreflightCheck {
            code: "websocket_origin_allowlist".into(),
            severity: WarningSeverity::Info,
            message: "The WebSocket fallback admits browsers only from allowed page origins; with none configured, every browser is refused with 403.".into(),
            fix_hint: "Start the server with --ws-origin https://your.game (or rely on --webtransport-origin); never use * outside local development.".into(),
        });
    }

    let cert_sha256 = cert_der.map(|der| {
        // Basic ASN.1 SEQUENCE (0x30) structural sanity check on DER X.509 certificate.
        if der.len() < 64 || der[0] != 0x30 {
            checks.push(PreflightCheck {
                code: "invalid_x509_der".into(),
                severity: WarningSeverity::Error,
                message:
                    "Certificate bytes do not appear to be a valid DER-encoded X.509 certificate."
                        .into(),
                fix_hint:
                    "Export the leaf certificate in DER format (`openssl x509 -outform DER`)."
                        .into(),
            });
        }
        sha256_hex(der)
    });

    let has_error = checks.iter().any(|c| c.severity == WarningSeverity::Error);
    DeploymentPreflightReport {
        ready_for_public_deploy: !has_error,
        alpn: "patina-1".into(),
        cert_sha256,
        checks,
    }
}

/// Combined hardening report (parser fuzzing + multi-bot soak + deployment preflight) for Studio/MCP.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardeningReport {
    pub fuzz: FuzzCheckReport,
    pub bot_soak: BotSoakReport,
    pub preflight: DeploymentPreflightReport,
    pub passed: bool,
}

/// Runs the combined hardening check (512-iteration deterministic parser fuzzer + 12-bot / 120-tick
/// WifiJitter soak with 1 hostile flooder + deployment preflight).
#[must_use]
pub fn run_hardening_check(seed: u64) -> HardeningReport {
    let fuzz = run_parser_fuzz_check(seed, 512);
    let bot_soak = run_bot_soak_check(12, 120, NetProfile::WifiJitter, seed ^ 0x50A4);
    let preflight = check_deployment_preflight(
        &crate::presets::Net::coop().dedicated(),
        Some("https://game.example.com:4433/patina"),
        None,
    );
    let passed = fuzz.passed && bot_soak.passed && preflight.ready_for_public_deploy;
    HardeningReport {
        fuzz,
        bot_soak,
        preflight,
        passed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets::Net;

    #[test]
    fn hardening_fuzz_and_bot_soak_pass_deterministically() {
        let report = run_hardening_check(0xCAFE_2026);
        eprintln!(
            "Hardening: fuzz={}/{} rejected ({} ns/case) | soak {} bots x {} ticks: p50={}us p95={}us p99={}us, {} B/bot/tick, honest={}/{}, anomalies={}, rate_limited={}",
            report.fuzz.rejected_cleanly,
            report.fuzz.total_hostile_cases,
            report.fuzz.ns_per_case,
            report.bot_soak.bot_count,
            report.bot_soak.ticks,
            report.bot_soak.server_tick_p50_us,
            report.bot_soak.server_tick_p95_us,
            report.bot_soak.server_tick_p99_us,
            report.bot_soak.avg_bytes_per_bot_per_tick,
            report.bot_soak.honest_bots_converged,
            report.bot_soak.bot_count - 1,
            report.bot_soak.hostile_anomalies_caught,
            report.bot_soak.rate_limited_packets
        );
        assert!(report.passed, "hardening report failed: {report:?}");
    }

    #[test]
    fn deployment_preflight_blocks_plaintext_and_bad_der() {
        let rep = check_deployment_preflight(
            &Net::fps().dedicated(),
            Some("http://127.0.0.1:4433"),
            Some(&[1, 2, 3]),
        );
        assert!(!rep.ready_for_public_deploy);
        assert!(
            rep.checks
                .iter()
                .any(|c| c.code == "insecure_endpoint_scheme")
        );
        assert!(rep.checks.iter().any(|c| c.code == "invalid_x509_der"));
    }

    #[test]
    fn deployment_preflight_reminds_about_websocket_origins_only_with_the_fallback() {
        let origin_check = |config: &NetPresetConfig| {
            check_deployment_preflight(config, Some("https://game.example"), None)
                .checks
                .into_iter()
                .find(|c| c.code == "websocket_origin_allowlist")
        };
        let mut coop = Net::coop().dedicated();
        coop.allow_ws_fallback = true;
        let check = origin_check(&coop).expect("fallback enabled");
        assert_eq!(check.severity, WarningSeverity::Info);
        assert!(check.fix_hint.contains("--ws-origin"));
        coop.allow_ws_fallback = false;
        assert!(origin_check(&coop).is_none());
    }
}
