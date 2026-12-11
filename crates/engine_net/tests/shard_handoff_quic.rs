#![cfg(all(feature = "quic", not(target_family = "wasm")))]
#![forbid(unsafe_code)]

use engine_net::{
    DedicatedServerHost, InterestScope, Lane, MAX_DATAGRAM_BYTES, MoveInput2d, Net, PeerId,
    PinnedInviteCode, PlayerId, QuicClientAdapter, QuicClientConfig, QuicServerAdapter,
    QuicServerConfig, ReplicatedId, ReplicatedState2d, ShardId, ShardOwnership, ShardRouter,
    SnapshotDelta, TransportAdapter, TransportEvent, loopback_test_credentials,
};
use std::time::Duration;

#[test]
fn two_live_quic_shards_route_not_owner_border_handoff_without_position_pop() {
    let (cert_der, key_der, pin) = loopback_test_credentials();
    let preset = Net::mmo().dedicated();

    // Boot two independent encrypted QUIC TLS 1.3 shard servers (`ShardId(0)` for x < 64, `ShardId(1)` for x >= 64).
    let mut quic_s0 = QuicServerAdapter::bind(QuicServerConfig {
        bind_addr: "127.0.0.1:0".into(),
        cert_der: cert_der.clone(),
        key_der: key_der.clone(),
        max_peers: 16,
        max_datagram_bytes: MAX_DATAGRAM_BYTES,
    })
    .expect("bind shard 0 QUIC");
    let mut quic_s1 = QuicServerAdapter::bind(QuicServerConfig {
        bind_addr: "127.0.0.1:0".into(),
        cert_der,
        key_der,
        max_peers: 16,
        max_datagram_bytes: MAX_DATAGRAM_BYTES,
    })
    .expect("bind shard 1 QUIC");

    let mut host0 = DedicatedServerHost::new("shard-0", preset.clone());
    let mut host1 = DedicatedServerHost::new("shard-1", preset);
    let mut router = ShardRouter::new(64, 2, 1, 150, 200);

    // Client connects to Shard 0 near the eastern border (`x = 60 px`, border at `x = 64 px`).
    let mut client = QuicClientAdapter::connect(QuicClientConfig {
        server_addr: quic_s0.local_addr().to_string(),
        server_name: "localhost".into(),
        pinned_cert_sha256: pin,
        max_datagram_bytes: MAX_DATAGRAM_BYTES,
    })
    .expect("connect to shard 0");

    for _ in 0..80 {
        host0.accept_pending_connections(&mut quic_s0, 0);
        if host0.metrics_snapshot(&quic_s0).active_peers == 1 {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(host0.metrics_snapshot(&quic_s0).active_peers, 1);

    // Place Player 1's avatar at x = 60.0 px on Shard 0.
    let hero_id = ReplicatedId(1);
    host0
        .replication
        .upsert_entity(ReplicatedState2d::from_pixels(
            hero_id,
            [60.0, 0.0],
            [0.0, 0.0],
            100,
            0,
            Some(PlayerId(1)),
            InterestScope::SpatialPublic,
        ));

    // Move right across the x = 64.0 px border (3 ticks * 3.0 px = +9.0 px => x = 69.0 px).
    for tick in 1..=3u64 {
        let inp = MoveInput2d {
            tick,
            axis_x: 127,
            axis_y: 0,
            actions: 0,
        };
        client
            .send(PeerId(1), Lane::InputUnreliable, &inp.encode().unwrap())
            .unwrap();
        std::thread::sleep(Duration::from_millis(3));
        host0.step(&mut quic_s0, tick * 16);
    }

    let crossed = *host0
        .replication
        .entity(hero_id)
        .expect("avatar on shard 0");
    assert!(
        crossed.pos_px()[0] >= 64.0,
        "expected avatar to cross x=64 border, got {:?}",
        crossed.pos_px()
    );

    // Shard 0 detects explicit NotOwner { target_shard: ShardId(1) } and mints a single-use
    // audience-bound ShardHandoffToken + pinned invite for Shard 1.
    assert_eq!(
        router.check_ownership(ShardId(0), crossed.pos_x_q64, crossed.pos_y_q64),
        ShardOwnership::NotOwner {
            target_shard: ShardId(1)
        }
    );
    let token = router
        .issue_handoff(PlayerId(1), ShardId(0), ShardId(1), 1_000)
        .expect("issue shard handoff token");
    let invite_s1 = PinnedInviteCode {
        addr: quic_s1.local_addr().to_string(),
        server_name: "localhost".into(),
        cert_pin: pin,
    }
    .format_uri();

    // Trust-boundary check: wrong destination shard (ShardId(99)) MUST fail closed!
    assert!(router.redeem_handoff(ShardId(99), &token, 1_100).is_err());

    // Client disconnects from Shard 0, parses Shard 1's pinned invite, connects over encrypted QUIC,
    // and Shard 1 redeems the single-use handoff token + restores exact `crossed` position (0 pop!).
    client.disconnect(PeerId(1), "shard_handoff");
    drop(client);

    let parsed = PinnedInviteCode::parse_uri(&invite_s1).unwrap();
    let mut client_s1 = QuicClientAdapter::connect(QuicClientConfig {
        server_addr: parsed.addr,
        server_name: parsed.server_name,
        pinned_cert_sha256: parsed.cert_pin,
        max_datagram_bytes: MAX_DATAGRAM_BYTES,
    })
    .expect("connect to shard 1");

    for _ in 0..80 {
        host1.accept_pending_connections(&mut quic_s1, 1_100);
        if host1.metrics_snapshot(&quic_s1).active_peers == 1 {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let redeemed_player = router
        .redeem_handoff(ShardId(1), &token, 1_150)
        .expect("shard 1 redeems valid handoff token");
    assert_eq!(redeemed_player, PlayerId(1));
    // Replaying the exact same token MUST fail closed!
    assert!(router.redeem_handoff(ShardId(1), &token, 1_160).is_err());

    // Transfer exact quantized state to Shard 1 and verify client receives pop-free position over QUIC!
    host1.replication.upsert_entity(crossed);
    host1.step(&mut quic_s1, 1_200);

    let mut evs = Vec::new();
    let mut received_on_s1 = None;
    for _ in 0..80 {
        client_s1.poll(1_216, &mut evs);
        for ev in evs.drain(..) {
            if let TransportEvent::Message {
                lane: Lane::StateUnreliable,
                payload,
                ..
            } = ev
                && let Ok(delta) = SnapshotDelta::decode(&payload)
            {
                received_on_s1 = delta.upserts.into_iter().find(|s| s.id == hero_id);
            }
        }
        if received_on_s1.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }

    let final_pose = received_on_s1.expect("received pop-free snapshot from Shard 1 over QUIC");
    assert_eq!(final_pose.pos_x_q64, crossed.pos_x_q64);
    assert_eq!(final_pose.pos_y_q64, crossed.pos_y_q64);
    assert_eq!(
        router.check_ownership(ShardId(1), final_pose.pos_x_q64, final_pose.pos_y_q64),
        ShardOwnership::Owned
    );
}
