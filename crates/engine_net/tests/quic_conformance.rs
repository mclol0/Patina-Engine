#![cfg(all(feature = "quic", not(target_family = "wasm")))]
#![forbid(unsafe_code)]

use engine_net::{
    CertSha256Pin, InterestScope, Lane, MAX_DATAGRAM_BYTES, MoveInput2d, PeerId, PlayerId,
    QuicClientAdapter, QuicClientConfig, QuicServerAdapter, QuicServerConfig, ReplicatedId,
    ReplicatedState2d, ReplicationClient, ReplicationServer, SnapshotDelta, TransportAdapter,
    TransportEvent, loopback_test_credentials, run_quic_loopback_check,
};
use std::time::Duration;

#[test]
fn quic_tls13_loopback_datagrams_streams_and_wrong_pin_rejection() {
    let report = run_quic_loopback_check().expect("live localhost QUIC TLS 1.3 check");
    eprintln!(
        "QUIC TLS 1.3 loopback: alpn={}, handshake={}ms, datagrams={}/{}, reliable={}, encrypted_ns_per_pkt={}, wrong_pin_rejected={}",
        report.alpn,
        report.handshake_ms,
        report.datagrams_received,
        report.datagrams_sent,
        report.reliable_messages_received,
        report.encrypted_datagram_ns_per_packet,
        report.wrong_pin_rejected
    );
    assert!(report.passed, "QUIC loopback check failed: {report:?}");
    assert_eq!(report.alpn, "patina-1");
    assert_eq!(report.tls_version, "TLS 1.3");
    assert!(report.zero_rtt_disabled);
    assert!(report.wrong_pin_rejected);
    assert!(report.datagrams_received >= 95);
    assert_eq!(report.reliable_messages_received, 4);
}

#[test]
fn authoritative_replication_delta_over_real_quic_tls13_datagrams() {
    let (cert_der, key_der, pin) = loopback_test_credentials();
    let mut quic_server = QuicServerAdapter::bind(QuicServerConfig {
        bind_addr: "127.0.0.1:0".into(),
        cert_der,
        key_der,
        max_peers: 4,
        max_datagram_bytes: MAX_DATAGRAM_BYTES,
    })
    .expect("bind QUIC server");
    assert!(quic_server.security().is_encrypted_or_in_process());
    assert!(!quic_server.security().is_degraded());

    // Cap enforcement before socket creation.
    assert!(
        QuicServerAdapter::bind(QuicServerConfig {
            bind_addr: "127.0.0.1:0".into(),
            cert_der: vec![],
            key_der: vec![],
            max_peers: 4,
            max_datagram_bytes: MAX_DATAGRAM_BYTES + 1,
        })
        .is_err()
    );
    assert!(
        QuicClientAdapter::connect(QuicClientConfig {
            server_addr: "not-an-ip".into(),
            server_name: "localhost".into(),
            pinned_cert_sha256: CertSha256Pin([1u8; 32]),
            max_datagram_bytes: MAX_DATAGRAM_BYTES,
        })
        .is_err()
    );

    let mut quic_client = QuicClientAdapter::connect(QuicClientConfig {
        server_addr: quic_server.local_addr().to_string(),
        server_name: "localhost".into(),
        pinned_cert_sha256: pin,
        max_datagram_bytes: MAX_DATAGRAM_BYTES,
    })
    .expect("connect QUIC client");

    // Wait for server accept event.
    let mut server_peer = None;
    let mut evs = Vec::new();
    for _ in 0..100 {
        quic_server.poll(0, &mut evs);
        for ev in evs.drain(..) {
            if let TransportEvent::Connected { peer, .. } = ev {
                server_peer = Some(peer);
            }
        }
        if server_peer.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let server_peer = server_peer.expect("server accepted QUIC peer");

    // Client sends encrypted MoveInput2d datagram -> server applies -> sends interest-filtered SnapshotDelta!
    let mut rep_server = ReplicationServer::new(0.0, 32);
    rep_server.add_peer(server_peer, PlayerId(1), 1, [0.0, 0.0]);
    rep_server.upsert_entity(ReplicatedState2d::from_pixels(
        ReplicatedId(1),
        [10.0, 20.0],
        [0.0, 0.0],
        100,
        0,
        Some(PlayerId(1)),
        InterestScope::SpatialPublic,
    ));
    rep_server.upsert_entity(ReplicatedState2d::from_pixels(
        ReplicatedId(2),
        [40.0, 50.0],
        [0.0, 0.0],
        100,
        0,
        Some(PlayerId(99)),
        InterestScope::OwnerOnly {
            owner: PlayerId(99),
        },
    ));

    let inp = MoveInput2d {
        tick: 1,
        axis_x: 127,
        axis_y: 0,
        actions: 0,
    };
    quic_client
        .send(PeerId(1), Lane::InputUnreliable, &inp.encode().unwrap())
        .expect("send MoveInput2d over QUIC datagram");

    let mut received_input = None;
    for _ in 0..100 {
        quic_server.poll(16, &mut evs);
        for ev in evs.drain(..) {
            if let TransportEvent::Message {
                lane: Lane::InputUnreliable,
                payload,
                ..
            } = ev
            {
                received_input = Some(MoveInput2d::decode(&payload).unwrap());
            }
        }
        if received_input.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let srv_inp = received_input.expect("server received encrypted MoveInput2d over QUIC");
    rep_server
        .apply_client_input(server_peer, ReplicatedId(1), srv_inp)
        .unwrap();
    rep_server.tick = 1;
    let delta = rep_server.build_snapshot_for_peer(server_peer).unwrap();
    quic_server
        .send(server_peer, Lane::StateUnreliable, &delta.encode().unwrap())
        .expect("send SnapshotDelta over QUIC datagram");

    let mut rep_client = ReplicationClient::new(PlayerId(1), Some(ReplicatedId(1)));
    let mut got_delta = false;
    for _ in 0..100 {
        quic_client.poll(32, &mut evs);
        for ev in evs.drain(..) {
            if let TransportEvent::Message {
                lane: Lane::StateUnreliable,
                payload,
                ..
            } = ev
            {
                let decoded = SnapshotDelta::decode(&payload).unwrap();
                rep_client.apply_snapshot(&decoded);
                got_delta = true;
            }
        }
        if got_delta {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(
        got_delta,
        "client received encrypted SnapshotDelta over QUIC"
    );
    // Hero 1 moved from x=10.0 to x=13.0 (+3.0 px) and OwnerOnly(99) was NEVER sent over QUIC!
    assert_eq!(rep_client.entities[&ReplicatedId(1)].pos_px(), [13.0, 20.0]);
    assert!(!rep_client.entities.contains_key(&ReplicatedId(2)));
}
