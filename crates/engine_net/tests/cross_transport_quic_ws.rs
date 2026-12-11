//! Live cross-transport multiplayer integration test: proves ONE authoritative
//! [`DedicatedServerHost`] wrapped in [`MultiTransportAdapter<QuicServerAdapter, WsServerAdapter>`]
//! seamlessly hosts an encrypted Native **QUIC TLS 1.3** player alongside a degraded **WebSocket
//! fallback** player in the same fixed-tick world with off-wire `OwnerOnly` isolation, combined
//! Prometheus telemetry, and deterministic replay verification.
#![forbid(unsafe_code)]
#![cfg(all(feature = "quic", not(target_family = "wasm")))]

use engine_net::{
    DedicatedServerHost, InterestScope, MAX_DATAGRAM_BYTES, MoveInput2d, MultiTransportAdapter,
    Net, NetError, PeerId, PinnedInviteCode, PlayerId, QuicClientAdapter, QuicClientConfig,
    QuicServerAdapter, QuicServerConfig, RejectCode, ReplicatedId, ReplicatedState2d,
    ReplicationClient, SessionClient, SessionEvent, SnapshotDelta, TransportAdapter, TransportSlot,
    WsConfig, WsFallbackAdapter, WsServerAdapter, WsServerConfig, loopback_test_credentials,
    verify_and_bisect_replay,
};
use std::time::{Duration, Instant};

#[test]
fn ws_server_adapter_refuses_non_loopback_plaintext_bind_by_default() {
    let err = match WsServerAdapter::bind(WsServerConfig {
        bind_addr: "0.0.0.0:0".into(),
        max_peers: 8,
        allow_non_loopback: false,
        behind_tls_proxy: false,
        ..WsServerConfig::default()
    }) {
        Ok(_) => panic!("non-loopback plaintext ws:// bind must fail closed by default"),
        Err(err) => err,
    };
    assert!(
        matches!(err, NetError::UnencryptedRefused { .. }),
        "expected UnencryptedRefused, got {err:?}"
    );
}

/// QUIC and loopback WebSocket listeners behind one multiplexer, and clients for each.
struct Rig {
    transport: MultiTransportAdapter<QuicServerAdapter, WsServerAdapter>,
    quic_client: QuicClientAdapter,
    ws_addr: std::net::SocketAddr,
}

fn rig() -> Rig {
    let (cert_der, key_der, pin) = loopback_test_credentials();
    let quic_server = QuicServerAdapter::bind(QuicServerConfig {
        bind_addr: "127.0.0.1:0".into(),
        cert_der,
        key_der,
        max_peers: 8,
        max_datagram_bytes: MAX_DATAGRAM_BYTES,
    })
    .expect("bind QUIC TLS 1.3 listener");
    let quic_addr = quic_server.local_addr();
    let ws_server = WsServerAdapter::bind(WsServerConfig {
        bind_addr: "127.0.0.1:0".into(),
        max_peers: 8,
        allow_non_loopback: false,
        behind_tls_proxy: false,
        ..WsServerConfig::default()
    })
    .expect("bind loopback WebSocket fallback listener");
    let ws_addr = ws_server.local_addr();

    // Player 1 connects via encrypted native QUIC TLS 1.3 with a SHA-256 certificate pin.
    let invite = PinnedInviteCode {
        addr: quic_addr.to_string(),
        server_name: "localhost".into(),
        cert_pin: pin,
    };
    let parsed = PinnedInviteCode::parse_uri(&invite.format_uri()).expect("parse invite URI");
    let quic_client = QuicClientAdapter::connect(QuicClientConfig {
        server_addr: parsed.addr,
        server_name: parsed.server_name,
        pinned_cert_sha256: parsed.cert_pin,
        max_datagram_bytes: MAX_DATAGRAM_BYTES,
    })
    .expect("connect QUIC client");
    Rig {
        transport: MultiTransportAdapter::new(quic_server, Some(ws_server)),
        quic_client,
        ws_addr,
    }
}

fn ws_client(addr: std::net::SocketAddr) -> WsFallbackAdapter {
    WsFallbackAdapter::connect(
        PeerId(1),
        WsConfig {
            url: format!("ws://{addr}"),
            max_send_queue: 32,
            auto_reconnect: false,
            ..WsConfig::default()
        },
    )
}

/// Run handshakes before tick 1 until `done` holds or 3 s pass.
fn handshake(
    host: &mut DedicatedServerHost,
    transport: &mut MultiTransportAdapter<QuicServerAdapter, WsServerAdapter>,
    client: &mut SessionClient,
    client_transport: &mut dyn TransportAdapter,
    events: &mut Vec<SessionEvent>,
) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline
        && !events.iter().any(|e| {
            matches!(
                e,
                SessionEvent::Welcomed { .. } | SessionEvent::Rejected { .. }
            )
        })
    {
        host.accept_pending_connections(transport, 0);
        client.poll(client_transport, 0, events);
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Apply every snapshot among `events` to `replica`.
fn apply_snapshots(events: &mut Vec<SessionEvent>, replica: &mut ReplicationClient) {
    for event in events.drain(..) {
        if let SessionEvent::State { payload, .. } = event
            && let Ok(delta) = SnapshotDelta::decode(&payload)
        {
            replica.apply_snapshot(&delta);
        }
    }
}

#[test]
fn single_dedicated_host_replicates_between_encrypted_quic_and_degraded_websocket_peers() {
    let Rig {
        mut transport,
        mut quic_client,
        ws_addr,
    } = rig();
    // The fallback listens on loopback ws://, so this host accepts plaintext peers; QUIC peers
    // are still encrypted.
    let mut preset = Net::coop().dedicated();
    preset.allow_unencrypted_transport = true;
    preset.unencrypted_reason = "loopback WebSocket fallback test".into();
    let mut host = DedicatedServerHost::new("cross-transport-coop", preset);
    let target = host.session_target();

    // Player 1 completes the session handshake over QUIC first, so its IDs are deterministic.
    let mut s1 = SessionClient::new(target, b"player-1".to_vec(), [1; 16]);
    let mut ev1 = Vec::new();
    handshake(
        &mut host,
        &mut transport,
        &mut s1,
        &mut quic_client,
        &mut ev1,
    );
    assert!(s1.is_active(), "QUIC player not welcomed: {ev1:?}");
    assert_eq!(transport.peer_slot(PeerId(1)), Some(TransportSlot::Primary));

    // Player 2 joins over the degraded WebSocket fallback.
    let mut ws_client = ws_client(ws_addr);
    assert!(ws_client.stats().degraded);
    let mut s2 = SessionClient::new(target, b"player-2".to_vec(), [2; 16]);
    let mut ev2 = Vec::new();
    handshake(&mut host, &mut transport, &mut s2, &mut ws_client, &mut ev2);
    assert!(s2.is_active(), "WebSocket player not welcomed: {ev2:?}");
    assert_eq!(
        transport.peer_slot(PeerId(2)),
        Some(TransportSlot::Fallback)
    );
    assert_eq!(host.peer_count(), 2);

    // Welcome told each client its player and avatar.
    let (p1, hero1) = (
        s1.session().player_id.unwrap(),
        s1.session().controlled_entity,
    );
    let (p2, hero2) = (
        s2.session().player_id.unwrap(),
        s2.session().controlled_entity,
    );
    assert_eq!((p1, hero1), (PlayerId(1), Some(ReplicatedId(1))));
    assert_eq!((p2, hero2), (PlayerId(2), Some(ReplicatedId(2))));

    // Spawn an OwnerOnly(PlayerId(1)) secret into the shared world before tick 1.
    let secret_id = ReplicatedId(99);
    let secret = ReplicatedState2d::from_pixels(
        secret_id,
        [10.0, -14.0],
        [0.0, 0.0],
        100,
        7,
        Some(PlayerId(1)),
        InterestScope::OwnerOnly { owner: PlayerId(1) },
    );
    host.replication.upsert_entity(secret);
    host.journal.initial_entities.push(secret);

    let mut rep_p1 = ReplicationClient::new(p1, hero1);
    let mut rep_p2 = ReplicationClient::new(p2, hero2);
    ev1.clear();
    ev2.clear();

    // Drive 12 authoritative ticks: Player 1 (QUIC) moves right, Player 2 (WebSocket) left.
    for tick in 1..=12u64 {
        let now_ms = tick * 16;
        let input = |axis_x| {
            MoveInput2d {
                tick,
                axis_x,
                axis_y: 0,
                actions: 0,
            }
            .encode()
            .unwrap()
        };
        s1.send_input(&mut quic_client, tick, input(127))
            .expect("send QUIC input");
        s2.send_input(&mut ws_client, tick, input(-127))
            .expect("send WS fallback input");

        std::thread::sleep(Duration::from_millis(12));
        host.step(&mut transport, now_ms);
        std::thread::sleep(Duration::from_millis(12));

        s1.poll(&mut quic_client, now_ms, &mut ev1);
        apply_snapshots(&mut ev1, &mut rep_p1);
        s2.poll(&mut ws_client, now_ms, &mut ev2);
        apply_snapshots(&mut ev2, &mut rep_p2);
    }

    // Drain any final in-flight snapshots.
    for extra in 1..=5u64 {
        let now_ms = (12 + extra) * 16;
        host.step(&mut transport, now_ms);
        std::thread::sleep(Duration::from_millis(10));
        s1.poll(&mut quic_client, now_ms, &mut ev1);
        apply_snapshots(&mut ev1, &mut rep_p1);
        s2.poll(&mut ws_client, now_ms, &mut ev2);
        apply_snapshots(&mut ev2, &mut rep_p2);
    }

    // Verify cross-transport replication parity & off-wire OwnerOnly security boundary!
    let p1_hero1 = rep_p1
        .entities
        .get(&ReplicatedId(1))
        .expect("QUIC client received own Hero 1");
    let p1_hero2 = rep_p1
        .entities
        .get(&ReplicatedId(2))
        .expect("QUIC client received WS peer's Hero 2");
    let p2_hero1 = rep_p2
        .entities
        .get(&ReplicatedId(1))
        .expect("WS client received QUIC peer's Hero 1");
    let p2_hero2 = rep_p2
        .entities
        .get(&ReplicatedId(2))
        .expect("WS client received own Hero 2");

    // Hero 1 started at x=0 and moved right (+); Hero 2 started at x=24 px (1536 q64) and moved left (-).
    assert!(p1_hero1.pos_x_q64 > 0, "Hero 1 should move right over QUIC");
    assert_eq!(
        p2_hero1.pos_x_q64, p1_hero1.pos_x_q64,
        "WebSocket peer must converge to exact QUIC Hero 1 position"
    );
    assert!(
        p2_hero2.pos_x_q64 < 24 * 64,
        "Hero 2 should move left over WebSocket fallback"
    );
    assert_eq!(
        p1_hero2.pos_x_q64, p2_hero2.pos_x_q64,
        "QUIC peer must converge to exact WebSocket Hero 2 position"
    );
    assert!(
        rep_p1.entities.contains_key(&secret_id),
        "OwnerOnly(1) secret must replicate to Player 1 over QUIC"
    );
    assert!(
        !rep_p2.entities.contains_key(&secret_id),
        "OwnerOnly(1) secret MUST NEVER cross the wire to Player 2 over WebSocket"
    );

    // Combined OpenMetrics snapshot and deterministic replay evidence verification!
    let metrics = host.metrics_snapshot(&transport);
    assert_eq!(metrics.active_peers, 2);
    assert!(
        metrics.degraded,
        "active fallback WebSocket peer must mark operational snapshot degraded=true"
    );
    let prom = metrics.to_prometheus_text();
    assert!(prom.contains("patina_net_active_peers 2"));

    let bisect = verify_and_bisect_replay(&host.journal);
    assert!(
        bisect.verified,
        "cross-transport replay journal failed verification: {bisect:?}"
    );

    quic_client.disconnect(PeerId(1), "done");
    ws_client.disconnect(PeerId(1), "done");
}

/// With the default preset, the session layer sees each peer's own transport: the encrypted
/// QUIC player is admitted and the plaintext WebSocket player on the same host is refused.
#[test]
fn default_preset_refuses_the_plaintext_fallback_peer_but_admits_quic() {
    let Rig {
        mut transport,
        mut quic_client,
        ws_addr,
    } = rig();
    let mut host = DedicatedServerHost::new("cross-transport-default", Net::coop().dedicated());
    let target = host.session_target();

    let mut s1 = SessionClient::new(target, b"player-1".to_vec(), [1; 16]);
    let mut ev1 = Vec::new();
    handshake(
        &mut host,
        &mut transport,
        &mut s1,
        &mut quic_client,
        &mut ev1,
    );
    assert!(s1.is_active(), "QUIC player not welcomed: {ev1:?}");

    let mut ws_client = ws_client(ws_addr);
    let mut s2 = SessionClient::new(target, b"player-2".to_vec(), [2; 16]);
    let mut ev2 = Vec::new();
    handshake(&mut host, &mut transport, &mut s2, &mut ws_client, &mut ev2);
    assert!(!s2.is_active());
    // The close reason carries the refusal even if the Reject itself is lost in the close.
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline
        && !ev2
            .iter()
            .any(|e| matches!(e, SessionEvent::Disconnected { .. }))
    {
        host.accept_pending_connections(&mut transport, 0);
        s2.poll(&mut ws_client, 0, &mut ev2);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        ev2.iter().any(|e| matches!(
            e,
            SessionEvent::Rejected {
                code: Some(RejectCode::UnencryptedRefused),
                ..
            }
        ) || matches!(
            e,
            SessionEvent::Disconnected { reason } if reason.contains("unencrypted_refused")
        )),
        "{ev2:?}"
    );
    assert_eq!(host.peer_count(), 1);
    assert_eq!(transport.fallback_peer_count(), 0);
    quic_client.disconnect(PeerId(1), "done");
}
