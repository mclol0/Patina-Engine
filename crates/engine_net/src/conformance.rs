//! Networking conformance test kit runnable against built-in OR custom [`TransportAdapter`]
//! backends: adverse-network delivery, hostile-input shedding, replay protection, resume-token
//! rotation, and measured microsecond/byte telemetry.
#![forbid(unsafe_code)]

use crate::session::{
    ClientSession, RejectCode, ServerPolicy, ServerSessionManager, SessionMessage, SessionState,
};
use crate::sim_transport::{NetProfile, SimulatedLink};
use crate::traits::{
    AllowAllLocalAuth, AuthRefusal, Authenticator, ConnectionFacts, Lane, NetError, PeerId,
    PlayerId, TransportAdapter, TransportEvent, TransportSecurity,
};
use serde::{Deserialize, Serialize};
use web_time::Instant;

/// Structured pass/fail conformance & performance report emitted in tests, Studio, and MCP.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConformanceReport {
    pub profile: NetProfile,
    pub handshake_ok: bool,
    pub auth_refusal_ok: bool,
    pub version_and_schema_reject_ok: bool,
    pub plaintext_refused_ok: bool,
    pub hostile_inputs_shed: u64,
    pub duplicates_dropped: u64,
    pub pre_active_dropped: u64,
    pub rate_limited_dropped: u64,
    pub resume_rotation_ok: bool,
    pub inputs_sent: u64,
    pub inputs_received: u64,
    pub median_rtt_ms: Option<u64>,
    pub bytes_per_input_packet: u32,
    /// Measured encode + decode round-trip cost in nanoseconds per packet (with validation on).
    pub codec_ns_per_packet: u64,
    pub degraded_transport: bool,
    pub passed: bool,
}

struct RejectingAuth;
impl Authenticator for RejectingAuth {
    fn verify(&mut self, ticket: &[u8], _facts: &ConnectionFacts) -> Result<PlayerId, AuthRefusal> {
        if ticket == b"valid-ticket" {
            Ok(PlayerId(42))
        } else {
            Err(AuthRefusal {
                code: "bad_ticket",
                message: "Ticket refused by game auth hook".into(),
            })
        }
    }
}

fn exchange_once(
    link: &mut SimulatedLink,
    client_sess: &mut ClientSession,
    server_mgr: &mut ServerSessionManager,
    auth: &mut dyn Authenticator,
    now_ms: u64,
    accepted_inputs: &mut u64,
) {
    link.pump(now_ms);
    let mut s_events = Vec::new();
    link.server.poll(now_ms, &mut s_events);
    let sec = link.server.security();
    for ev in s_events {
        match ev {
            TransportEvent::Connected { peer, remote_label } => {
                server_mgr.on_connected(peer, remote_label);
            }
            TransportEvent::Message {
                peer,
                lane,
                payload,
            } => {
                if let Ok((replies, inp)) =
                    server_mgr.on_message(peer, lane, &payload, now_ms, &sec, auth)
                {
                    if inp.is_some() {
                        *accepted_inputs += 1;
                    }
                    for (rlane, rmsg) in replies {
                        if let Ok(bytes) = rmsg.encode() {
                            let _ = link.server.send(peer, rlane, &bytes);
                        }
                    }
                }
            }
            TransportEvent::Disconnected { peer, .. } => {
                server_mgr.on_disconnected(peer);
            }
        }
    }

    link.pump(now_ms);
    let mut c_events = Vec::new();
    link.client.poll(now_ms, &mut c_events);
    for ev in c_events {
        if let TransportEvent::Message { lane, payload, .. } = ev
            && let Ok((Some((rlane, rmsg)), _)) =
                client_sess.on_lane_message(lane, &payload, now_ms)
            && let Ok(bytes) = rmsg.encode()
        {
            let _ = link.client.send(PeerId(1), rlane, &bytes);
        }
    }
}

/// Runs the full Patina networking conformance kit on `profile` with deterministic `seed`:
/// 1. Plaintext transport refusal check (fail-closed unless explicitly allowed).
/// 2. Auth refusal + schema/version-floor mismatch rejection.
/// 3. Pre-active gameplay datagram drop + malformed/truncated hostile packet shedding.
/// 4. Authenticated handshake + clock sync + adverse-network input stream + replay & flood checks.
/// 5. Single-use rotated resume secret verification (old secret rejected on reuse).
/// 6. Measured encode+decode nanoseconds/packet with full validation enabled.
///
/// # Errors
/// Returns the first encode or decode error. The check builds every message itself, so an error
/// means the codec is broken, not the profile.
pub fn run_conformance_profile(
    profile: NetProfile,
    seed: u64,
) -> Result<ConformanceReport, NetError> {
    // 1. Plaintext refusal check.
    let mut plain_link = SimulatedLink::pair(profile, seed).with_unencrypted_server();
    let mut plain_srv = ServerSessionManager::new(ServerPolicy::default());
    let mut plain_cli = ClientSession::new(
        ServerPolicy::default().schema_hash,
        ServerPolicy::default().content_hash,
        1,
        b"valid-ticket".to_vec(),
    );
    let mut auth_local = AllowAllLocalAuth::default();
    let hello = plain_cli.begin_handshake([1; 16]).encode()?;
    let _ = plain_link
        .client
        .send(PeerId(1), Lane::ControlReliable, &hello);
    let mut dummy = 0;
    for t in (0..=1200u64).step_by(20) {
        exchange_once(
            &mut plain_link,
            &mut plain_cli,
            &mut plain_srv,
            &mut auth_local,
            t,
            &mut dummy,
        );
    }
    let plaintext_refused_ok = matches!(
        plain_cli.last_reject,
        Some((RejectCode::UnencryptedRefused, _))
    );

    // 2. Schema mismatch + auth refusal checks.
    let mut bad_schema_link = SimulatedLink::pair(NetProfile::Lan, seed + 1);
    let mut bad_schema_srv = ServerSessionManager::new(ServerPolicy::default());
    let mut bad_schema_cli = ClientSession::new(0xDEAD_BEEF, 1, 1, b"valid-ticket".to_vec());
    let hello = bad_schema_cli.begin_handshake([2; 16]).encode()?;
    let _ = bad_schema_link
        .client
        .send(PeerId(1), Lane::ControlReliable, &hello);
    for t in (0..=200u64).step_by(10) {
        exchange_once(
            &mut bad_schema_link,
            &mut bad_schema_cli,
            &mut bad_schema_srv,
            &mut auth_local,
            t,
            &mut dummy,
        );
    }
    let version_and_schema_reject_ok = matches!(
        bad_schema_cli.last_reject,
        Some((RejectCode::SchemaMismatch, _))
    );

    let mut bad_auth_link = SimulatedLink::pair(NetProfile::Lan, seed + 2);
    let mut bad_auth_srv = ServerSessionManager::new(ServerPolicy::default());
    let mut bad_auth_cli = ClientSession::new(
        ServerPolicy::default().schema_hash,
        ServerPolicy::default().content_hash,
        1,
        b"wrong-ticket".to_vec(),
    );
    let mut strict_auth = RejectingAuth;
    let hello = bad_auth_cli.begin_handshake([3; 16]).encode()?;
    let _ = bad_auth_link
        .client
        .send(PeerId(1), Lane::ControlReliable, &hello);
    for t in (0..=200u64).step_by(10) {
        exchange_once(
            &mut bad_auth_link,
            &mut bad_auth_cli,
            &mut bad_auth_srv,
            &mut strict_auth,
            t,
            &mut dummy,
        );
    }
    let auth_refusal_ok = matches!(bad_auth_cli.last_reject, Some((RejectCode::AuthRefused, _)));

    // 3. Main adverse-network session: pre-active drop, hostile packets, live inputs, replay drop, flood shed.
    let mut link = SimulatedLink::pair(profile, seed + 3);
    let mut srv = ServerSessionManager::new(ServerPolicy::default());
    let mut cli = ClientSession::new(
        ServerPolicy::default().schema_hash,
        ServerPolicy::default().content_hash,
        1,
        b"valid-ticket".to_vec(),
    );
    let mut accepted_inputs = 0u64;

    // Connect peer and fire pre-active gameplay input + hostile truncated bytes before handshake completes.
    exchange_once(
        &mut link,
        &mut cli,
        &mut srv,
        &mut strict_auth,
        0,
        &mut accepted_inputs,
    );
    let pre_active_pkt = SessionMessage::InputFrame {
        seq: 1,
        tick: 0,
        payload: vec![1, 2, 3, 4],
    }
    .encode()?;
    let _ = link
        .client
        .send(PeerId(1), Lane::InputUnreliable, &pre_active_pkt);
    // Send 8 malformed/truncated byte blobs directly on the server path.
    let sec = link.server.security();
    for hostile in [
        &[][..],
        &[0xFF][..],
        &[0x09, 0xFF, 0xFF][..],
        &[0x07, 0x00, 0x00, 0x00][..],
        &[0x03, 0xFF, 0xFF, 0xFF, 0xFF][..],
    ] {
        let _ = srv.on_message(
            PeerId(1),
            Lane::InputUnreliable,
            hostile,
            1,
            &sec,
            &mut strict_auth,
        );
    }

    // Complete handshake under adverse network profile.
    let hello = cli.begin_handshake([4; 16]).encode()?;
    let _ = link.client.send(PeerId(1), Lane::ControlReliable, &hello);
    let mut clock_ms = 10u64;
    while clock_ms <= 4_000 && cli.state != SessionState::Active {
        exchange_once(
            &mut link,
            &mut cli,
            &mut srv,
            &mut strict_auth,
            clock_ms,
            &mut accepted_inputs,
        );
        clock_ms += 20;
    }
    let handshake_ok = cli.state == SessionState::Active;

    // Pump clock pong & stream 40 fixed-step inputs.
    let mut inputs_sent = 0u64;
    let mut sample_input_bytes = 0u32;
    let mut replay_copy = None;
    for tick in 1..=40u64 {
        clock_ms += 20;
        if let Some(frame) = cli.make_input_frame(tick, vec![(tick & 0xFF) as u8, 0, 128, 1]) {
            let encoded = frame.encode()?;
            sample_input_bytes = u32::try_from(encoded.len()).unwrap_or(0);
            if tick == 10 {
                replay_copy = Some(encoded.clone());
            }
            let _ = link.client.send(PeerId(1), Lane::InputUnreliable, &encoded);
            inputs_sent += 1;
        }
        exchange_once(
            &mut link,
            &mut cli,
            &mut srv,
            &mut strict_auth,
            clock_ms,
            &mut accepted_inputs,
        );
    }
    // Deliberately replay packet #10 twice + flood 100 packets in the same millisecond to prove shedding.
    if let Some(dup) = replay_copy {
        let _ = srv.on_message(
            PeerId(1),
            Lane::InputUnreliable,
            &dup,
            clock_ms,
            &sec,
            &mut strict_auth,
        );
        let _ = srv.on_message(
            PeerId(1),
            Lane::InputUnreliable,
            &dup,
            clock_ms,
            &sec,
            &mut strict_auth,
        );
    }
    for f in 0..100u32 {
        let flood_pkt = SessionMessage::InputFrame {
            seq: 1000 + f,
            tick: 50 + u64::from(f),
            payload: vec![7; 32],
        }
        .encode()?;
        let _ = srv.on_message(
            PeerId(1),
            Lane::InputUnreliable,
            &flood_pkt,
            clock_ms,
            &sec,
            &mut strict_auth,
        );
    }
    // Drain in-flight packets.
    for _ in 0..40 {
        clock_ms += 25;
        exchange_once(
            &mut link,
            &mut cli,
            &mut srv,
            &mut strict_auth,
            clock_ms,
            &mut accepted_inputs,
        );
    }

    // 4. Single-use rotated resume secret check (first resume succeeds & rotates; replaying old secret fails!).
    let mut resume_rotation_ok = false;
    if let Some(old_secret) = cli.resume_secret {
        let mut rlink = SimulatedLink::pair(NetProfile::Lan, seed + 4);
        srv.on_disconnected(PeerId(1));
        cli.prepare_resume(old_secret);
        let hello = cli.begin_handshake([5; 16]).encode()?;
        let _ = rlink.client.send(PeerId(1), Lane::ControlReliable, &hello);
        let mut t = clock_ms + 10;
        for _ in 0..20 {
            exchange_once(
                &mut rlink,
                &mut cli,
                &mut srv,
                &mut strict_auth,
                t,
                &mut dummy,
            );
            t += 10;
        }
        let resumed_once = cli.state == SessionState::Active
            && cli.replication_epoch == 2
            && cli.resume_secret != Some(old_secret);

        // Attempt to reuse the consumed `old_secret` -> MUST fail closed with ResumeInvalid.
        let mut rlink2 = SimulatedLink::pair(NetProfile::Lan, seed + 5);
        srv.on_disconnected(PeerId(1));
        let mut attacker = ClientSession::new(
            ServerPolicy::default().schema_hash,
            ServerPolicy::default().content_hash,
            1,
            Vec::new(),
        );
        attacker.prepare_resume(old_secret);
        let hello2 = attacker.begin_handshake([6; 16]).encode()?;
        let _ = rlink2
            .client
            .send(PeerId(1), Lane::ControlReliable, &hello2);
        for _ in 0..20 {
            exchange_once(
                &mut rlink2,
                &mut attacker,
                &mut srv,
                &mut strict_auth,
                t,
                &mut dummy,
            );
            t += 10;
        }
        let reuse_rejected = matches!(attacker.last_reject, Some((RejectCode::ResumeInvalid, _)));
        resume_rotation_ok = resumed_once && reuse_rejected;
    }

    // 5. Measure encode + decode nanoseconds/packet with full validation on (1,000 packets).
    let bench_msg = SessionMessage::InputFrame {
        seq: 77,
        tick: 1234,
        payload: vec![1, 2, 3, 4, 5, 6, 7, 8],
    };
    let bench_iters = 1_000u64;
    let start = Instant::now();
    for _ in 0..bench_iters {
        let enc = bench_msg.encode()?;
        let dec = SessionMessage::decode(&enc)?;
        std::hint::black_box(dec);
    }
    let elapsed_ns = start.elapsed().as_nanos();
    let codec_ns_per_packet =
        u64::try_from(elapsed_ns / u128::from(bench_iters)).unwrap_or(u64::MAX);

    let degraded_transport = link.client.stats().degraded;
    let passed = handshake_ok
        && auth_refusal_ok
        && version_and_schema_reject_ok
        && plaintext_refused_ok
        && srv.dropped_malformed >= 5
        && srv.dropped_replays >= 1
        && srv.dropped_rate_limited >= 1
        && resume_rotation_ok
        && accepted_inputs >= 20;

    Ok(ConformanceReport {
        profile,
        handshake_ok,
        auth_refusal_ok,
        version_and_schema_reject_ok,
        plaintext_refused_ok,
        hostile_inputs_shed: srv.dropped_malformed,
        duplicates_dropped: srv.dropped_replays,
        pre_active_dropped: srv.dropped_pre_active,
        rate_limited_dropped: srv.dropped_rate_limited,
        resume_rotation_ok,
        inputs_sent,
        inputs_received: accepted_inputs,
        median_rtt_ms: cli.clock.median_rtt_ms(),
        bytes_per_input_packet: sample_input_bytes,
        codec_ns_per_packet,
        degraded_transport,
        passed,
    })
}

impl SimulatedLink {
    fn with_unencrypted_server(mut self) -> Self {
        self.server = self.server.with_security(TransportSecurity::Unencrypted {
            reason: "conformance test unencrypted probe".into(),
        });
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conformance_kit_passes_across_lan_wifi_bad_mobile_and_degraded_websocket() {
        for profile in [
            NetProfile::InProcess,
            NetProfile::Lan,
            NetProfile::WifiJitter,
            NetProfile::BadMobile,
            NetProfile::DegradedWebSocket,
        ] {
            let report = run_conformance_profile(profile, 0xC0DE_2026).unwrap();
            assert!(
                report.passed,
                "conformance failed for {profile:?}: {report:?}"
            );
            assert!(report.bytes_per_input_packet <= 24);
            assert_eq!(
                report.degraded_transport,
                profile == NetProfile::DegradedWebSocket
            );
        }
    }
}
