#![cfg(all(feature = "quic", not(target_family = "wasm")))]
#![forbid(unsafe_code)]

use engine_net::{
    Lane, MAX_DATAGRAM_BYTES, MoveInput2d, NetReplayJournal, PeerId, PinnedInviteCode,
    QuicClientAdapter, QuicClientConfig, SnapshotDelta, TransportAdapter, TransportEvent,
    verify_and_bisect_replay,
};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn http_get(addr: &str, path: &str) -> String {
    let mut stream = TcpStream::connect(addr).expect("connect metrics HTTP server");
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let req = format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
    stream.write_all(req.as_bytes()).unwrap();
    let mut buf = String::new();
    stream.read_to_string(&mut buf).unwrap();
    buf
}

#[test]
fn dedicated_server_subprocess_serves_encrypted_quic_prometheus_metrics_and_verified_replay() {
    let exe = env!("CARGO_BIN_EXE_patina-net-server");
    let replay_path = std::env::temp_dir().join(format!(
        "patina_dedicated_replay_{}.json",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&replay_path);

    let mut child = Command::new(exe)
        .args([
            "--bind",
            "127.0.0.1:0",
            "--metrics-bind",
            "127.0.0.1:0",
            "--preset",
            "coop",
            "--dev-loopback-cert",
            "--max-ticks",
            "20",
            "--export-replay",
            replay_path.to_str().unwrap(),
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn dedicated_server example");

    let stdout = child.stdout.take().expect("child stdout");
    let mut reader = BufReader::new(stdout);
    let mut ready_line = String::new();
    reader
        .read_line(&mut ready_line)
        .expect("read dedicated_server ready JSON");
    let ready: serde_json::Value =
        serde_json::from_str(ready_line.trim()).expect("parse ready JSON");
    assert_eq!(ready["event"], "patina_dedicated_ready");
    assert_eq!(ready["alpn"], "patina-1");

    let invite = PinnedInviteCode::parse_uri(ready["invite_uri"].as_str().unwrap())
        .expect("parse server invite URI");
    let metrics_addr = ready["metrics_addr"].as_str().unwrap().to_owned();

    // Connect a real encrypted QUIC TLS 1.3 client to the live OS subprocess.
    let mut client = QuicClientAdapter::connect(QuicClientConfig {
        server_addr: invite.addr,
        server_name: invite.server_name,
        pinned_cert_sha256: invite.cert_pin,
        max_datagram_bytes: MAX_DATAGRAM_BYTES,
    })
    .expect("connect QUIC client to dedicated_server subprocess");

    // Send 8 encrypted inputs and receive live SnapshotDeltas from the separate OS process.
    let mut snaps_rx = 0u32;
    let mut evs = Vec::new();
    for tick in 1..=8u64 {
        let inp = MoveInput2d {
            tick,
            axis_x: 127,
            axis_y: 0,
            actions: 0,
        };
        let _ = client.send(PeerId(1), Lane::InputUnreliable, &inp.encode().unwrap());
        std::thread::sleep(Duration::from_millis(12));
        client.poll(tick * 16, &mut evs);
        for ev in evs.drain(..) {
            if let TransportEvent::Message {
                lane: Lane::StateUnreliable,
                payload,
                ..
            } = ev
                && SnapshotDelta::decode(&payload).is_ok()
            {
                snaps_rx = snaps_rx.saturating_add(1);
            }
        }
    }

    // Scrape live Prometheus /metrics, JSON /metrics.json, and confirm 404 on unknown route.
    let prom = http_get(&metrics_addr, "/metrics");
    assert!(prom.starts_with("HTTP/1.1 200 OK"), "prom response: {prom}");
    assert!(prom.contains("patina_net_active_peers 1"));
    assert!(prom.contains("patina_net_tick_us{quantile=\"0.99\"}"));

    let json_resp = http_get(&metrics_addr, "/metrics.json");
    assert!(json_resp.starts_with("HTTP/1.1 200 OK"));
    assert!(json_resp.contains("\"active_peers\":1"));

    let not_found = http_get(&metrics_addr, "/admin");
    assert!(not_found.starts_with("HTTP/1.1 404 Not Found"));

    // Wait for clean exit and verify exported replay journal!
    let deadline = Instant::now() + Duration::from_secs(5);
    let status = loop {
        if let Some(st) = child.try_wait().unwrap() {
            break st;
        }
        assert!(Instant::now() < deadline, "dedicated_server timed out");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(status.success(), "dedicated_server exited with {status}");
    assert!(
        snaps_rx >= 1,
        "expected >= 1 encrypted SnapshotDelta from subprocess"
    );

    let raw_journal = std::fs::read_to_string(&replay_path).expect("read exported replay journal");
    let _ = std::fs::remove_file(&replay_path);
    let journal = NetReplayJournal::from_json_str(&raw_journal).expect("parse replay journal");
    assert_eq!(journal.frames.len(), 20);
    let bisect = verify_and_bisect_replay(&journal);
    assert!(
        bisect.verified,
        "exported subprocess replay failed deterministic verification: {bisect:?}"
    );
}
