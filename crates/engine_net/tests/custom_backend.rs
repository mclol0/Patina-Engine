//! Proves third-party networking extensibility using ONLY the public `engine_net` API
//! (zero `pub(crate)` shortcuts): custom `TransportAdapter`, custom bounded `NetCodec`, custom
//! `Authenticator`, and custom turn-based `SimulationMode` running end-to-end.
use engine_net::{
    AuthRefusal, Authenticator, AuthorityModel, BitReader, BitWriter, CodecLimits, ConnectionFacts,
    Lane, Net, NetCodec, NetError, NetProfile, PeerId, PlayerId, SimulationMode, TransportAdapter,
    TransportEvent, TransportSecurity, TransportStats, run_conformance_profile,
};
use std::collections::VecDeque;

/// Custom third-party in-memory transport implementing ONLY the public `TransportAdapter` trait.
struct CustomRelayTransport {
    peer: PeerId,
    connected: bool,
    inbox: VecDeque<TransportEvent>,
    sent_log: Vec<(Lane, Vec<u8>)>,
    stats: TransportStats,
}

impl CustomRelayTransport {
    fn new(peer: PeerId) -> Self {
        let mut inbox = VecDeque::new();
        inbox.push_back(TransportEvent::Connected {
            peer,
            remote_label: "custom-relay://eu-west".into(),
        });
        Self {
            peer,
            connected: true,
            inbox,
            sent_log: Vec::new(),
            stats: TransportStats::default(),
        }
    }
}

impl TransportAdapter for CustomRelayTransport {
    fn poll(&mut self, _now_ms: u64, out: &mut Vec<TransportEvent>) {
        while let Some(ev) = self.inbox.pop_front() {
            out.push(ev);
        }
    }

    fn send(&mut self, peer: PeerId, lane: Lane, payload: &[u8]) -> Result<(), NetError> {
        if !self.connected || peer != self.peer {
            return Err(NetError::Disconnected { peer });
        }
        self.stats.packets_sent += 1;
        self.stats.bytes_sent += payload.len() as u64;
        self.sent_log.push((lane, payload.to_vec()));
        Ok(())
    }

    fn disconnect(&mut self, peer: PeerId, _reason: &str) {
        if peer == self.peer {
            self.connected = false;
        }
    }

    fn security(&self) -> TransportSecurity {
        TransportSecurity::EncryptedAuthenticated {
            protocol: "custom-relay-tls1.3".into(),
            cipher_note: "AEAD-128".into(),
        }
    }

    fn stats(&self) -> TransportStats {
        self.stats.clone()
    }
}

#[derive(Debug, PartialEq, Eq)]
struct CardPlayMove {
    card_slot: u32,
    target_seat: u32,
}

struct TurnBasedCodec;
impl NetCodec<CardPlayMove> for TurnBasedCodec {
    fn schema_hash(&self) -> u64 {
        0xCAFE_BEEF_0001
    }

    fn encode(
        &self,
        value: &CardPlayMove,
        limits: CodecLimits,
        out: &mut Vec<u8>,
    ) -> Result<(), NetError> {
        let mut w = BitWriter::with_max_bytes(limits.max_packet_bytes);
        w.write_ranged_u32(value.card_slot, 0, 15)?;
        w.write_ranged_u32(value.target_seat, 0, 3)?;
        out.extend_from_slice(&w.finish());
        Ok(())
    }

    fn decode(&self, bytes: &[u8], limits: CodecLimits) -> Result<CardPlayMove, NetError> {
        if bytes.len() > limits.max_packet_bytes {
            return Err(NetError::Malformed {
                reason: "move packet exceeds codec limit".into(),
            });
        }
        let mut r = BitReader::new(bytes);
        let card_slot = r.read_ranged_u32(0, 15)?;
        let target_seat = r.read_ranged_u32(0, 3)?;
        r.finish_exact()?;
        Ok(CardPlayMove {
            card_slot,
            target_seat,
        })
    }
}

struct InviteCodeAuth {
    expected_code: &'static [u8],
}
impl Authenticator for InviteCodeAuth {
    fn verify(&mut self, ticket: &[u8], facts: &ConnectionFacts) -> Result<PlayerId, AuthRefusal> {
        if ticket == self.expected_code && facts.security.is_encrypted_or_in_process() {
            Ok(PlayerId(100 + facts.peer.0))
        } else {
            Err(AuthRefusal {
                code: "invalid_invite",
                message: "Wrong invite code".into(),
            })
        }
    }
}

struct MiniTurnMode {
    accepted_moves: Vec<(PlayerId, CardPlayMove)>,
}

impl SimulationMode for MiniTurnMode {
    fn name(&self) -> &'static str {
        "mini_turn_based"
    }
    fn authority(&self) -> AuthorityModel {
        AuthorityModel::ServerAuthoritative
    }
    fn tick_rate_hz(&self) -> u16 {
        20
    }
    fn snapshot_rate_hz(&self) -> u16 {
        5
    }
    fn accept_input(
        &mut self,
        player: PlayerId,
        _tick: u64,
        payload: &[u8],
    ) -> Result<(), NetError> {
        let mv = TurnBasedCodec.decode(payload, CodecLimits::default())?;
        self.accepted_moves.push((player, mv));
        Ok(())
    }
    fn step_tick(&mut self, _tick: u64, out: &mut Vec<(PeerId, Lane, Vec<u8>)>) {
        if let Some((pid, mv)) = self.accepted_moves.last() {
            let mut bytes = Vec::new();
            let _ = TurnBasedCodec.encode(mv, CodecLimits::default(), &mut bytes);
            out.push((
                PeerId(pid.0.saturating_sub(100)),
                Lane::GameplayReliable,
                bytes,
            ));
        }
    }
}

#[test]
fn external_custom_transport_codec_auth_and_mode_work_via_public_api_only() {
    let mut transport = CustomRelayTransport::new(PeerId(7));
    let mut events = Vec::new();
    transport.poll(0, &mut events);
    assert_eq!(events.len(), 1);

    let mut auth = InviteCodeAuth {
        expected_code: b"INVITE-99",
    };
    let facts = ConnectionFacts {
        peer: PeerId(7),
        remote_label: "custom-relay://eu-west".into(),
        protocol_version: 1,
        schema_hash: TurnBasedCodec.schema_hash(),
        content_hash: 1,
        security: transport.security(),
    };
    assert!(auth.verify(b"BAD", &facts).is_err());
    let pid = auth.verify(b"INVITE-99", &facts).unwrap();
    assert_eq!(pid, PlayerId(107));

    let mut mode = MiniTurnMode {
        accepted_moves: Vec::new(),
    };
    let mut wire = Vec::new();
    TurnBasedCodec
        .encode(
            &CardPlayMove {
                card_slot: 11,
                target_seat: 2,
            },
            CodecLimits::default(),
            &mut wire,
        )
        .unwrap();
    assert_eq!(wire.len(), 1, "4-bit card + 2-bit seat packs into 1 byte!");

    mode.accept_input(pid, 1, &wire).unwrap();
    let mut outgoing = Vec::new();
    mode.step_tick(1, &mut outgoing);
    assert_eq!(outgoing.len(), 1);
    transport
        .send(outgoing[0].0, outgoing[0].1, &outgoing[0].2)
        .unwrap();
    assert_eq!(transport.stats().packets_sent, 1);
    assert_eq!(transport.stats().bytes_sent, 1);

    let preset = Net::turn_based().players(4);
    assert!(preset.validate().is_ok());

    let report = run_conformance_profile(NetProfile::WifiJitter, 42).unwrap();
    assert!(report.passed);
    println!(
        "CONFORMANCE_WIFI_JITTER: bytes_per_input={} codec_ns_per_pkt={} rtt_ms={:?} rx={}/{}",
        report.bytes_per_input_packet,
        report.codec_ns_per_packet,
        report.median_rtt_ms,
        report.inputs_received,
        report.inputs_sent
    );
}
