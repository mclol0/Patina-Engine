//! Authoritative replication, negative-wire interest security, prediction reconciliation,
//! adverse-network soak, and live WebSocket fallback (`WsFallbackAdapter`) integration tests.
use engine_net::{
    InterestScope, MoveInput2d, NetProfile, PeerId, PlayerId, ReplicatedId, ReplicatedState2d,
    ReplicationClient, ReplicationServer, SnapshotDelta, run_replication_check,
};

#[test]
fn authoritative_replication_negative_wire_and_measured_budgets() {
    let report = run_replication_check().unwrap();
    assert!(report.passed, "replication check failed: {report:?}");
    assert!(report.interest_hidden_absent_from_wire);
    assert!(report.delta_snapshot_bytes < report.full_snapshot_bytes);
    assert!(report.prediction_matched_authority);
    assert!(report.hostile_anomalies_recorded >= 3);
    println!(
        "REPLICATION_MEASURED: full_bytes={} delta_bytes={} ns_per_client={} anomalies={}",
        report.full_snapshot_bytes,
        report.delta_snapshot_bytes,
        report.snapshot_ns_per_client,
        report.hostile_anomalies_recorded
    );
}

#[test]
fn client_reconciles_server_correction_after_misprediction_under_bad_mobile() {
    let mut srv = ReplicationServer::new(120.0, 32);
    let p = PeerId(1);
    let pid = PlayerId(1);
    srv.add_peer(p, pid, 1, [0.0, 0.0]);
    srv.upsert_entity(ReplicatedState2d::from_pixels(
        ReplicatedId(1),
        [0.0, 0.0],
        [0.0, 0.0],
        100,
        0,
        Some(pid),
        InterestScope::SpatialPublic,
    ));

    let mut cli = ReplicationClient::new(pid, Some(ReplicatedId(1)));
    srv.tick = 1;
    let init = srv.build_snapshot_for_peer(p).unwrap();
    cli.apply_snapshot(&SnapshotDelta::decode(&init.encode().unwrap()).unwrap());
    srv.ack_snapshot(p, 1);

    // Client predicts moving right for 4 ticks, but server blocks movement on tick 2 (e.g. closed door).
    for t in 1..=4u64 {
        let inp = MoveInput2d {
            tick: t,
            axis_x: 127,
            axis_y: 0,
            actions: 0,
        };
        cli.predict_local_input(inp);
        if t == 1 {
            srv.apply_client_input(p, ReplicatedId(1), inp).unwrap();
        } else if t == 2 {
            // Server processes tick 2 with clamped zero displacement (blocked wall), leaving ticks 3..4 pending.
            srv.apply_client_input(
                p,
                ReplicatedId(1),
                MoveInput2d {
                    tick: 2,
                    axis_x: 0,
                    axis_y: 0,
                    actions: 0,
                },
            )
            .unwrap();
        }
    }

    srv.tick = 2;
    let corr = srv.build_snapshot_for_peer(p).unwrap();
    let dec = SnapshotDelta::decode(&corr.encode().unwrap()).unwrap();
    cli.apply_snapshot(&dec);
    assert_eq!(
        cli.reconciliations, 1,
        "expected smooth correction on server wall block"
    );
    // Expected position = tick 1 (192) + tick 2 blocked (0) + replayed ticks 3 & 4 (192*2) = 576 q64 (9.0 px).
    assert_eq!(cli.predicted_pos_q64, [576, 0]);

    // Ensure NetProfile::BadMobile condition stays consistent across native & WASI.
    assert_eq!(NetProfile::BadMobile.condition().loss_pct, 10);
}

#[cfg(not(target_family = "wasm"))]
#[test]
fn ws_fallback_adapter_frames_lanes_and_roundtrips_snapshot_over_real_tcp() {
    use engine_net::{Lane, TransportAdapter, TransportEvent, WsConfig, WsFallbackAdapter};
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();

    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut ws = tungstenite::accept(stream).unwrap();
        let msg = ws.read().unwrap();
        ws.send(msg).unwrap();
        let _ = ws.close(None);
    });

    let mut adapter = WsFallbackAdapter::connect(
        PeerId(1),
        WsConfig {
            url: format!("ws://{addr}"),
            max_send_queue: 16,
            auto_reconnect: false,
            ..WsConfig::default()
        },
    );
    assert!(adapter.stats().degraded);

    let snap = SnapshotDelta {
        tick: 9,
        baseline_tick: 8,
        last_processed_input_tick: 12,
        upserts: vec![ReplicatedState2d::from_pixels(
            ReplicatedId(5),
            [12.5, -4.25],
            [1.0, 0.0],
            85,
            3,
            Some(PlayerId(1)),
            InterestScope::SpatialPublic,
        )],
        removes: vec![ReplicatedId(99)],
    };
    let wire = snap.encode().unwrap();
    adapter
        .send(PeerId(1), Lane::StateUnreliable, &wire)
        .unwrap();

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    let mut got_snap = None;
    let mut events = Vec::new();
    while std::time::Instant::now() < deadline && got_snap.is_none() {
        events.clear();
        adapter.poll(0, &mut events);
        for ev in &events {
            if let TransportEvent::Message { lane, payload, .. } = ev
                && *lane == Lane::StateUnreliable
            {
                got_snap = Some(SnapshotDelta::decode(payload).unwrap());
            }
        }
        if got_snap.is_none() {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
    let decoded = got_snap.expect("echoed SnapshotDelta over real TCP WebSocket");
    assert_eq!(decoded.tick, 9);
    assert_eq!(decoded.upserts[0].id, ReplicatedId(5));
    assert_eq!(decoded.upserts[0].pos_px(), [12.5, -4.25]);
    assert_eq!(decoded.removes, vec![ReplicatedId(99)]);

    adapter.disconnect(PeerId(1), "done");
    let _ = server.join();
}
