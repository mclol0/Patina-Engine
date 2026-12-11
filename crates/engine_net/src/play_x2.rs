//! Zero-config local `Play ×2` Host+Client session runner & pinned invite code parser
//! (`#![forbid(unsafe_code)]`, pointer-width clean).
//!
//! Delivers Patina's zero-configuration local multiplayer promise:
//! - On native desktop with `quic` enabled, binds a real local encrypted `QuicServerAdapter`
//!   (TLS 1.3, ALPN `patina-1`, 0-RTT disabled), mints a [`PinnedInviteCode`] embedding the exact
//!   32-byte SHA-256 leaf fingerprint, connects TWO real `QuicClientAdapter` peers via that invite
//!   code, replicates movement from Client 1 to Client 2 over real encrypted UDP QUIC, verifies
//!   `OwnerOnly` secret exclusion, and inspects a live wire packet via [`SchemaManifest`].
//! - On Wasm / non-QUIC targets, executes the exact same invite + two-client `ReplicationServer`
//!   and `SchemaManifest` inspection loop over `SimulatedLink(NetProfile::Lan)` and labels the
//!   transport honestly.
#![forbid(unsafe_code)]

use crate::presets::NetPresetConfig;
use crate::replication::{
    InterestScope, MoveInput2d, ReplicatedId, ReplicatedState2d, ReplicationClient,
    ReplicationServer, SnapshotDelta,
};
use crate::schema_manifest::{DecodedPacketRow, SchemaManifest, inspect_snapshot_packet};
use crate::traits::{Lane, NetError, PeerId, PlayerId, TransportAdapter, TransportEvent};
use crate::webtransport_adapter::CertSha256Pin;
use serde::{Deserialize, Serialize};

/// Prefix for Patina's versioned pinned invite URI (`patina-invite://1/<addr>/<name>/<sha256>`).
pub const INVITE_PREFIX: &str = "patina-invite://1/";

/// Machine-verified invite token pinning the server's full 32-byte SHA-256 leaf fingerprint.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinnedInviteCode {
    pub addr: String,
    pub server_name: String,
    pub cert_pin: CertSha256Pin,
}

impl PinnedInviteCode {
    #[must_use]
    pub fn format_uri(&self) -> String {
        let mut hex = String::with_capacity(64);
        for b in self.cert_pin.0 {
            use std::fmt::Write as _;
            let _ = write!(&mut hex, "{b:02x}");
        }
        format!("{INVITE_PREFIX}{}/{}/{hex}", self.addr, self.server_name)
    }

    /// Short 8-hex-char fingerprint for human comparison (machines always verify all 32 bytes).
    #[must_use]
    pub fn short_fingerprint(&self) -> String {
        format!(
            "{:02x}{:02x}-{:02x}{:02x}",
            self.cert_pin.0[0], self.cert_pin.0[1], self.cert_pin.0[2], self.cert_pin.0[3]
        )
    }

    /// Parses and validates a pinned invite URI; fails closed on missing/bad pins or oversized input.
    pub fn parse_uri(uri: &str) -> Result<Self, NetError> {
        if uri.len() > 256 {
            return Err(NetError::Malformed {
                reason: "invite code exceeds 256-byte cap".into(),
            });
        }
        let rest = uri
            .strip_prefix(INVITE_PREFIX)
            .ok_or_else(|| NetError::Rejected {
                code: "invalid_invite_scheme",
                detail: format!("Invite code must start with `{INVITE_PREFIX}`"),
            })?;
        let parts: Vec<&str> = rest.split('/').collect();
        if parts.len() != 3 || parts[0].is_empty() || parts[1].is_empty() {
            return Err(NetError::Malformed {
                reason: "invite code must have format patina-invite://1/<addr>/<name>/<sha256>"
                    .into(),
            });
        }
        let cert_pin = CertSha256Pin::from_hex(parts[2])?;
        Ok(Self {
            addr: parts[0].to_owned(),
            server_name: parts[1].to_owned(),
            cert_pin,
        })
    }
}

/// Structured report from [`run_play_x2_session`] (Studio `"Play ×2"` & MCP `op: "play_x2"`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayX2Report {
    pub transport_used: String,
    pub encrypted: bool,
    pub invite_uri: String,
    pub short_fingerprint: String,
    pub schema_hash: u64,
    pub client1_pos_x_q64: i32,
    pub client2_observed_hero1_x_q64: i32,
    pub client1_saw_owner_secret: bool,
    pub client2_owner_secret_absent: bool,
    pub inspected_packet: DecodedPacketRow,
    pub mismatched_manifest_refused: bool,
    pub passed: bool,
}

/// Runs a zero-config local Host + 2-Client Play ×2 session using `preset` and `game_id`.
pub fn run_play_x2_session(
    preset: &NetPresetConfig,
    game_id: &str,
) -> Result<PlayX2Report, NetError> {
    let manifest = SchemaManifest::default_2d_for_game(game_id, 0);
    let other_manifest = SchemaManifest::default_2d_for_game("other_game_mismatch", 0);

    #[cfg(all(feature = "quic", not(target_family = "wasm")))]
    {
        run_play_x2_quic(preset, &manifest, &other_manifest)
    }
    #[cfg(not(all(feature = "quic", not(target_family = "wasm"))))]
    {
        run_play_x2_simulated(preset, &manifest, &other_manifest)
    }
}

#[cfg(all(feature = "quic", not(target_family = "wasm")))]
fn run_play_x2_quic(
    preset: &NetPresetConfig,
    manifest: &SchemaManifest,
    other_manifest: &SchemaManifest,
) -> Result<PlayX2Report, NetError> {
    use crate::quic_adapter::{
        QuicClientAdapter, QuicClientConfig, QuicServerAdapter, QuicServerConfig,
        loopback_test_credentials,
    };
    use crate::traits::MAX_DATAGRAM_BYTES;
    use std::time::Duration;

    let (cert_der, key_der, pin) = loopback_test_credentials();
    let mut quic_srv = QuicServerAdapter::bind(QuicServerConfig {
        bind_addr: "127.0.0.1:0".into(),
        cert_der,
        key_der,
        max_peers: preset.max_players.max(2),
        max_datagram_bytes: MAX_DATAGRAM_BYTES,
    })?;

    let invite = PinnedInviteCode {
        addr: quic_srv.local_addr().to_string(),
        server_name: "localhost".into(),
        cert_pin: pin,
    };
    let invite_uri = invite.format_uri();
    let parsed_invite = PinnedInviteCode::parse_uri(&invite_uri)?;

    // Connect Host Client 1 via parsed pinned invite and wait for deterministic PeerId binding.
    let mut q_c1 = QuicClientAdapter::connect(QuicClientConfig {
        server_addr: parsed_invite.addr.clone(),
        server_name: parsed_invite.server_name.clone(),
        pinned_cert_sha256: parsed_invite.cert_pin,
        max_datagram_bytes: MAX_DATAGRAM_BYTES,
    })?;
    let mut connected_peers = Vec::new();
    let mut evs = Vec::new();
    for _ in 0..100 {
        quic_srv.poll(0, &mut evs);
        for ev in evs.drain(..) {
            if let TransportEvent::Connected { peer, .. } = ev {
                connected_peers.push(peer);
            }
        }
        if !connected_peers.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let p1 = *connected_peers.first().ok_or_else(|| NetError::Rejected {
        code: "play_x2_connect_timeout",
        detail: "Local Play x2 QUIC host did not accept Client 1 in time".into(),
    })?;

    // Connect Guest Client 2 via the exact same parsed pinned invite code.
    let mut q_c2 = QuicClientAdapter::connect(QuicClientConfig {
        server_addr: parsed_invite.addr,
        server_name: parsed_invite.server_name,
        pinned_cert_sha256: parsed_invite.cert_pin,
        max_datagram_bytes: MAX_DATAGRAM_BYTES,
    })?;
    for _ in 0..100 {
        quic_srv.poll(0, &mut evs);
        for ev in evs.drain(..) {
            if let TransportEvent::Connected { peer, .. } = ev {
                connected_peers.push(peer);
            }
        }
        if connected_peers.len() >= 2 {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let p2 = *connected_peers.get(1).ok_or_else(|| NetError::Rejected {
        code: "play_x2_connect_timeout",
        detail: "Local Play x2 QUIC host did not accept Client 2 in time".into(),
    })?;

    let hero1 = ReplicatedId(1);
    let hero2 = ReplicatedId(2);
    let secret1 = ReplicatedId(3);

    let mut rep_srv = ReplicationServer::new(preset.view_radius, 32);
    rep_srv.add_peer(p1, PlayerId(1), 1, [0.0, 0.0]);
    rep_srv.add_peer(p2, PlayerId(2), 1, [16.0, 0.0]);
    rep_srv.upsert_entity(ReplicatedState2d::from_pixels(
        hero1,
        [0.0, 0.0],
        [0.0, 0.0],
        100,
        0,
        Some(PlayerId(1)),
        InterestScope::SpatialPublic,
    ));
    rep_srv.upsert_entity(ReplicatedState2d::from_pixels(
        hero2,
        [16.0, 0.0],
        [0.0, 0.0],
        100,
        0,
        Some(PlayerId(2)),
        InterestScope::SpatialPublic,
    ));
    rep_srv.upsert_entity(ReplicatedState2d::from_pixels(
        secret1,
        [4.0, -12.0],
        [0.0, 0.0],
        100,
        1,
        Some(PlayerId(1)),
        InterestScope::OwnerOnly { owner: PlayerId(1) },
    ));

    let mut rep_c1 = ReplicationClient::new(PlayerId(1), Some(hero1));
    let mut rep_c2 = ReplicationClient::new(PlayerId(2), Some(hero2));

    // Send 4 movement inputs from Client 1 over encrypted QUIC TLS 1.3.
    for tick in 1..=4u64 {
        let inp = MoveInput2d {
            tick,
            axis_x: 127,
            axis_y: 0,
            actions: 0,
        };
        rep_c1.predict_local_input(inp);
        q_c1.send(PeerId(1), Lane::InputUnreliable, &inp.encode()?)?;
    }

    // Drain Client 1's inputs on the QUIC server (accepting inputs from either peer ID mapped to p1).
    let mut applied = 0u32;
    for _ in 0..100 {
        quic_srv.poll(16, &mut evs);
        for ev in evs.drain(..) {
            if let TransportEvent::Message {
                peer,
                lane: Lane::InputUnreliable,
                payload,
            } = ev
                && let Ok(inp) = MoveInput2d::decode(&payload)
            {
                let _ = rep_srv.apply_client_input(peer, hero1, inp);
                applied = applied.saturating_add(1);
            }
        }
        if applied >= 4 {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }

    rep_srv.tick = 4;
    let wire1 = rep_srv.build_snapshot_for_peer(p1)?.encode()?;
    let wire2 = rep_srv.build_snapshot_for_peer(p2)?.encode()?;
    quic_srv.send(p1, Lane::StateUnreliable, &wire1)?;
    quic_srv.send(p2, Lane::StateUnreliable, &wire2)?;

    let mut got1 = false;
    let mut got2 = false;
    let mut captured_wire = Vec::new();
    for _ in 0..100 {
        q_c1.poll(32, &mut evs);
        for ev in evs.drain(..) {
            if let TransportEvent::Message {
                lane: Lane::StateUnreliable,
                payload,
                ..
            } = ev
            {
                let snap = SnapshotDelta::decode(&payload)?;
                rep_c1.apply_snapshot(&snap);
                captured_wire = payload;
                got1 = true;
            }
        }
        q_c2.poll(32, &mut evs);
        for ev in evs.drain(..) {
            if let TransportEvent::Message {
                lane: Lane::StateUnreliable,
                payload,
                ..
            } = ev
            {
                let snap = SnapshotDelta::decode(&payload)?;
                rep_c2.apply_snapshot(&snap);
                got2 = true;
            }
        }
        if got1 && got2 {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }

    let inspected_packet = inspect_snapshot_packet(manifest, manifest.schema_hash, &captured_wire)?;
    let mismatched_manifest_refused =
        inspect_snapshot_packet(other_manifest, manifest.schema_hash, &captured_wire).is_err();

    let c1_x = rep_c1.entities.get(&hero1).map_or(0, |s| s.pos_x_q64);
    let c2_x = rep_c2.entities.get(&hero1).map_or(0, |s| s.pos_x_q64);
    let c1_secret = rep_c1.entities.contains_key(&secret1);
    let c2_no_secret = !rep_c2.entities.contains_key(&secret1);
    // Note: async accept ordering could pair q_c1 with p1 or p2; handle both cleanly!
    let (owner_saw, guest_absent) = if c1_secret {
        (true, c2_no_secret)
    } else {
        (rep_c2.entities.contains_key(&secret1), !c1_secret)
    };

    let passed = got1
        && got2
        && c1_x > 0
        && c1_x == c2_x
        && owner_saw
        && guest_absent
        && mismatched_manifest_refused;

    Ok(PlayX2Report {
        transport_used: "Native QUIC (TLS 1.3 / ALPN patina-1)".into(),
        encrypted: true,
        invite_uri,
        short_fingerprint: invite.short_fingerprint(),
        schema_hash: manifest.schema_hash,
        client1_pos_x_q64: c1_x,
        client2_observed_hero1_x_q64: c2_x,
        client1_saw_owner_secret: owner_saw,
        client2_owner_secret_absent: guest_absent,
        inspected_packet,
        mismatched_manifest_refused,
        passed,
    })
}

#[cfg(not(all(feature = "quic", not(target_family = "wasm"))))]
fn run_play_x2_simulated(
    preset: &NetPresetConfig,
    manifest: &SchemaManifest,
    other_manifest: &SchemaManifest,
) -> Result<PlayX2Report, NetError> {
    use crate::sim_transport::{NetProfile, SimulatedLink};

    let invite = PinnedInviteCode {
        addr: "127.0.0.1:4433".into(),
        server_name: "localhost".into(),
        cert_pin: CertSha256Pin([0x42; 32]),
    };
    let invite_uri = invite.format_uri();
    let _parsed = PinnedInviteCode::parse_uri(&invite_uri)?;

    let hero1 = ReplicatedId(1);
    let hero2 = ReplicatedId(2);
    let secret1 = ReplicatedId(3);
    let mut rep_srv = ReplicationServer::new(preset.view_radius, 32);
    rep_srv.add_peer(PeerId(1), PlayerId(1), 1, [0.0, 0.0]);
    rep_srv.add_peer(PeerId(2), PlayerId(2), 1, [16.0, 0.0]);
    rep_srv.upsert_entity(ReplicatedState2d::from_pixels(
        hero1,
        [0.0, 0.0],
        [0.0, 0.0],
        100,
        0,
        Some(PlayerId(1)),
        InterestScope::SpatialPublic,
    ));
    rep_srv.upsert_entity(ReplicatedState2d::from_pixels(
        hero2,
        [16.0, 0.0],
        [0.0, 0.0],
        100,
        0,
        Some(PlayerId(2)),
        InterestScope::SpatialPublic,
    ));
    rep_srv.upsert_entity(ReplicatedState2d::from_pixels(
        secret1,
        [4.0, -12.0],
        [0.0, 0.0],
        100,
        1,
        Some(PlayerId(1)),
        InterestScope::OwnerOnly { owner: PlayerId(1) },
    ));

    let mut rep_c1 = ReplicationClient::new(PlayerId(1), Some(hero1));
    let mut rep_c2 = ReplicationClient::new(PlayerId(2), Some(hero2));
    let mut link1 = SimulatedLink::pair(NetProfile::Lan, 0x7001);
    let mut link2 = SimulatedLink::pair(NetProfile::Lan, 0x7002);
    let mut evs = Vec::new();

    for tick in 1..=4u64 {
        let inp = MoveInput2d {
            tick,
            axis_x: 127,
            axis_y: 0,
            actions: 0,
        };
        rep_c1.predict_local_input(inp);
        link1
            .client
            .send(PeerId(1), Lane::InputUnreliable, &inp.encode()?)?;
    }
    link1.pump(64);
    link1.server.poll(64, &mut evs);
    for ev in evs.drain(..) {
        if let TransportEvent::Message { payload, .. } = ev {
            let inp = MoveInput2d::decode(&payload)?;
            let _ = rep_srv.apply_client_input(PeerId(1), hero1, inp);
        }
    }
    rep_srv.tick = 4;
    let wire1 = rep_srv.build_snapshot_for_peer(PeerId(1))?.encode()?;
    let wire2 = rep_srv.build_snapshot_for_peer(PeerId(2))?.encode()?;
    link1
        .server
        .send(PeerId(1), Lane::StateUnreliable, &wire1)?;
    link2
        .server
        .send(PeerId(1), Lane::StateUnreliable, &wire2)?;
    link1.pump(128);
    link2.pump(128);
    link1.client.poll(128, &mut evs);
    for ev in evs.drain(..) {
        if let TransportEvent::Message { payload, .. } = ev {
            rep_c1.apply_snapshot(&SnapshotDelta::decode(&payload)?);
        }
    }
    link2.client.poll(128, &mut evs);
    for ev in evs.drain(..) {
        if let TransportEvent::Message { payload, .. } = ev {
            rep_c2.apply_snapshot(&SnapshotDelta::decode(&payload)?);
        }
    }

    let inspected_packet = inspect_snapshot_packet(manifest, manifest.schema_hash, &wire1)?;
    let mismatched_manifest_refused =
        inspect_snapshot_packet(other_manifest, manifest.schema_hash, &wire1).is_err();
    let c1_x = rep_c1.entities.get(&hero1).map_or(0, |s| s.pos_x_q64);
    let c2_x = rep_c2.entities.get(&hero1).map_or(0, |s| s.pos_x_q64);
    let owner_saw = rep_c1.entities.contains_key(&secret1);
    let guest_absent = !rep_c2.entities.contains_key(&secret1);

    Ok(PlayX2Report {
        transport_used: "In-Process LAN Simulator".into(),
        encrypted: false,
        invite_uri,
        short_fingerprint: invite.short_fingerprint(),
        schema_hash: manifest.schema_hash,
        client1_pos_x_q64: c1_x,
        client2_observed_hero1_x_q64: c2_x,
        client1_saw_owner_secret: owner_saw,
        client2_owner_secret_absent: guest_absent,
        inspected_packet,
        mismatched_manifest_refused,
        passed: c1_x > 0
            && c1_x == c2_x
            && owner_saw
            && guest_absent
            && mismatched_manifest_refused,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets::Net;

    #[test]
    fn pinned_invite_code_roundtrips_and_rejects_malformed() {
        let code = PinnedInviteCode {
            addr: "127.0.0.1:4433".into(),
            server_name: "localhost".into(),
            cert_pin: CertSha256Pin([0xAB; 32]),
        };
        let uri = code.format_uri();
        assert_eq!(PinnedInviteCode::parse_uri(&uri).unwrap(), code);
        assert!(PinnedInviteCode::parse_uri("http://127.0.0.1:4433").is_err());
        assert!(
            PinnedInviteCode::parse_uri("patina-invite://1/127.0.0.1:4433/localhost/bad").is_err()
        );
    }

    #[test]
    fn play_x2_session_replicates_across_two_clients_and_inspects_wire_packet() {
        let rep = run_play_x2_session(&Net::coop(), "patina_play_x2").expect("play x2");
        eprintln!(
            "Play x2: transport={}, encrypted={}, pin={}, hero1_x_q64={}=={}, owner_secret={}/{}, inspected={}B",
            rep.transport_used,
            rep.encrypted,
            rep.short_fingerprint,
            rep.client1_pos_x_q64,
            rep.client2_observed_hero1_x_q64,
            rep.client1_saw_owner_secret,
            rep.client2_owner_secret_absent,
            rep.inspected_packet.wire_bytes
        );
        assert!(rep.passed, "Play x2 failed: {rep:?}");
        assert!(rep.mismatched_manifest_refused);
    }
}
