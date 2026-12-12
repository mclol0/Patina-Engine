//! A QUIC client the server refuses must learn why, so it can act on it: a refused resume
//! falls back to a fresh join. The server sends `Reject` and closes at once, and the close
//! can overtake the `Reject`; the close reason carries the refusal too.
//!
//! In the 3-hour netem soak, QUIC bots whose resume was refused saw only "QUIC connection
//! closed", kept their spent resume secret and were refused again about every 1.5 s, for
//! minutes (HANDOFF item 27).
#![forbid(unsafe_code)]
#![cfg(all(feature = "quic", not(target_family = "wasm")))]

use engine_net::{
    DedicatedServerHost, MAX_DATAGRAM_BYTES, Net, QuicClientAdapter, QuicClientConfig,
    QuicServerAdapter, QuicServerConfig, RejectCode, SessionClient, SessionEvent,
    loopback_test_credentials,
};
use std::time::{Duration, Instant};

#[test]
fn a_refused_resume_reaches_the_client_as_a_rejection() {
    let (cert_der, key_der, pin) = loopback_test_credentials();
    let mut server = QuicServerAdapter::bind(QuicServerConfig {
        bind_addr: "127.0.0.1:0".into(),
        cert_der,
        key_der,
        max_peers: 8,
        max_datagram_bytes: MAX_DATAGRAM_BYTES,
    })
    .expect("bind QUIC listener");
    let mut host = DedicatedServerHost::new("refused-resume", Net::coop().dedicated());
    let target = host.session_target();

    // Several attempts: the race between the Reject and the close goes either way.
    for attempt in 0..5u8 {
        let mut client = QuicClientAdapter::connect(QuicClientConfig {
            server_addr: server.local_addr().to_string(),
            server_name: "localhost".into(),
            pinned_cert_sha256: pin,
            max_datagram_bytes: MAX_DATAGRAM_BYTES,
        })
        .expect("connect");
        // A secret the server never issued (or one already spent).
        let mut session = SessionClient::resuming(target, [0xA5; 16], [attempt + 1; 16]);
        let mut events = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline
            && !events.iter().any(|e| {
                matches!(
                    e,
                    SessionEvent::Rejected { .. } | SessionEvent::Disconnected { .. }
                )
            })
        {
            host.accept_pending_connections(&mut server, 0);
            session.poll(&mut client, 0, &mut events);
            std::thread::sleep(Duration::from_millis(2));
        }
        let rejected = events.iter().find_map(|e| match e {
            SessionEvent::Rejected { code, .. } => Some(*code),
            _ => None,
        });
        assert_eq!(
            rejected,
            Some(Some(RejectCode::ResumeInvalid)),
            "attempt {attempt}: the client must learn its resume was refused: {events:?}"
        );
    }
}
