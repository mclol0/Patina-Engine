//! Live cross-transport multiplayer integration test: proves ONE authoritative
//! [`DedicatedServerHost`] wrapped in [`MultiTransportAdapter<QuicServerAdapter, WsServerAdapter>`]
//! seamlessly hosts an encrypted Native **QUIC TLS 1.3** player alongside a degraded **WebSocket
//! fallback** player in the same fixed-tick world with off-wire `OwnerOnly` isolation, combined
//! Prometheus telemetry, and deterministic replay verification.
#![forbid(unsafe_code)]
#![cfg(all(feature = "quic", not(target_family = "wasm")))]

use engine_net::{
    DedicatedServerHost, InterestScope, Lane, MAX_DATAGRAM_BYTES, MoveInput2d,
    MultiTransportAdapter, Net, NetError, PeerId, PinnedInviteCode, PlayerId, QuicClientAdapter,
    QuicClientConfig, QuicServerAdapter, QuicServerConfig, ReplicatedId, ReplicatedState2d,
    ReplicationClient, SnapshotDelta, TransportAdapter, TransportEvent, TransportSlot, WsConfig,
    WsFallbackAdapter, WsServerAdapter, WsServerConfig, loopback_test_credentials,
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
    }) {
        Ok(_) => panic!("non-loopback plaintext ws:// bind must fail closed by default"),
        Err(err) => err,
    };
    assert!(
        matches!(err, NetError::UnencryptedRefused { .. }),
        "expected UnencryptedRefused, got {err:?}"
    );
}

#[test]
fn single_dedicated_host_replicates_between_encrypted_quic_and_degraded_websocket_peers() {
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
    })
    .expect("bind loopback WebSocket fallback listener");
    let ws_addr = ws_server.local_addr();

    let mut transport = MultiTransportAdapter::new(quic_server, Some(ws_server));
    let mut host = DedicatedServerHost::new("cross-transport-coop", Net::coop().dedicated());

    // 1. Connect Player 1 via encrypted Native QUIC TLS 1.3 with SHA-256 certificate pin.
    let invite = PinnedInviteCode {
        addr: quic_addr.to_string(),
        server_name: "localhost".into(),
        cert_pin: pin,
    };
    let parsed = PinnedInviteCode::parse_uri(&invite.format_uri()).expect("parse invite URI");
    let mut quic_client = QuicClientAdapter::connect(QuicClientConfig {
        server_addr: parsed.addr,
        server_name: parsed.server_name,
        pinned_cert_sha256: parsed.cert_pin,
        max_datagram_bytes: MAX_DATAGRAM_BYTES,
    })
    .expect("connect QUIC client");

    // Wait until Player 1 (QUIC) is accepted first so PlayerId(1) / ReplicatedId(1) is deterministic.
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline && transport.primary_peer_count() < 1 {
        host.accept_pending_connections(&mut transport, 0);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(transport.primary_peer_count(), 1);
    assert_eq!(transport.peer_slot(PeerId(1)), Some(TransportSlot::Primary));

    // 2. Connect Player 2 via degraded WebSocket fallback.
    let mut ws_client = WsFallbackAdapter::connect(
        PeerId(1),
        WsConfig {
            url: format!("ws://{ws_addr}"),
            max_send_queue: 32,
            auto_reconnect: false,
            ..WsConfig::default()
        },
    );
    assert!(ws_client.stats().degraded);

    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline && transport.fallback_peer_count() < 1 {
        host.accept_pending_connections(&mut transport, 0);
        let mut ws_ev = Vec::new();
        ws_client.poll(0, &mut ws_ev);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(transport.fallback_peer_count(), 1);
    assert_eq!(
        transport.peer_slot(PeerId(2)),
        Some(TransportSlot::Fallback)
    );

    // 3. Spawn an OwnerOnly(PlayerId(1)) secret into the shared world before tick 1.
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

    let mut rep_p1 = ReplicationClient::new(PlayerId(1), Some(ReplicatedId(1)));
    let mut rep_p2 = ReplicationClient::new(PlayerId(2), Some(ReplicatedId(2)));
    let mut ev_buf = Vec::new();

    // 4. Drive 12 authoritative ticks:
    //    - Player 1 (QUIC) moves right (+127)
    //    - Player 2 (WebSocket) moves left (-127)
    for tick in 1..=12u64 {
        let now_ms = tick * 16;
        let inp1 = MoveInput2d {
            tick,
            axis_x: 127,
            axis_y: 0,
            actions: 0,
        };
        let inp2 = MoveInput2d {
            tick,
            axis_x: -127,
            axis_y: 0,
            actions: 0,
        };
        quic_client
            .send(PeerId(1), Lane::InputUnreliable, &inp1.encode().unwrap())
            .expect("send QUIC input");
        ws_client
            .send(PeerId(1), Lane::InputUnreliable, &inp2.encode().unwrap())
            .expect("send WS fallback input");

        std::thread::sleep(Duration::from_millis(12));
        host.step(&mut transport, now_ms);
        std::thread::sleep(Duration::from_millis(12));

        ev_buf.clear();
        quic_client.poll(now_ms, &mut ev_buf);
        for ev in &ev_buf {
            if let TransportEvent::Message { payload, .. } = ev
                && let Ok(delta) = SnapshotDelta::decode(payload)
            {
                rep_p1.apply_snapshot(&delta);
            }
        }

        ev_buf.clear();
        ws_client.poll(now_ms, &mut ev_buf);
        for ev in &ev_buf {
            if let TransportEvent::Message { payload, .. } = ev
                && let Ok(delta) = SnapshotDelta::decode(payload)
            {
                rep_p2.apply_snapshot(&delta);
            }
        }
    }

    // Drain any final in-flight snapshots.
    for extra in 1..=5u64 {
        let now_ms = (12 + extra) * 16;
        host.step(&mut transport, now_ms);
        std::thread::sleep(Duration::from_millis(10));
        ev_buf.clear();
        quic_client.poll(now_ms, &mut ev_buf);
        for ev in &ev_buf {
            if let TransportEvent::Message { payload, .. } = ev
                && let Ok(delta) = SnapshotDelta::decode(payload)
            {
                rep_p1.apply_snapshot(&delta);
            }
        }
        ev_buf.clear();
        ws_client.poll(now_ms, &mut ev_buf);
        for ev in &ev_buf {
            if let TransportEvent::Message { payload, .. } = ev
                && let Ok(delta) = SnapshotDelta::decode(payload)
            {
                rep_p2.apply_snapshot(&delta);
            }
        }
    }

    // 5. Verify cross-transport replication parity & off-wire OwnerOnly security boundary!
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

    // 6. Combined OpenMetrics snapshot and deterministic replay evidence verification!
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
