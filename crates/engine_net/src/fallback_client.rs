//! A client transport that falls back to a second transport when the first cannot connect.
//!
//! [`FallbackClient`] tries a primary transport (WebTransport in browsers, QUIC natively). If the
//! primary fails before connecting, or has not connected within a deadline (UDP blocked or
//! silently dropped), it drops the primary and connects the fallback (the WebSocket adapter)
//! instead. Callers such as [`crate::SessionClient`] see one transport either way: the primary's
//! failure is never reported, only the connection that worked. Once a transport has connected,
//! its disconnects are reported normally; reconnecting is the game's decision.
#![forbid(unsafe_code)]

use crate::traits::{
    Lane, NetError, PeerId, TransportAdapter, TransportEvent, TransportSecurity, TransportStats,
};

/// How long the primary may take to connect before the fallback is tried. Long enough for a
/// WebTransport handshake on a slow link, short enough that a player behind a UDP-dropping
/// network is not left waiting.
pub const DEFAULT_PRIMARY_CONNECT_DEADLINE_MS: u64 = 3_000;

enum Active<P, F> {
    Primary {
        adapter: P,
        connected: bool,
    },
    Fallback(F),
    /// The caller disconnected before any transport connected.
    Closed,
}

type MakeFallback<F> = Box<dyn FnOnce() -> F + Send + Sync>;

/// Primary transport with a fallback; see the module docs.
pub struct FallbackClient<P, F> {
    active: Active<P, F>,
    make_fallback: Option<MakeFallback<F>>,
    primary_deadline_ms: u64,
    started_ms: Option<u64>,
    fallback_reason: Option<String>,
    fell_back_at_ms: Option<u64>,
    scratch: Vec<TransportEvent>,
    /// A `Disconnected` for the caller's own disconnect before anything connected, reported by
    /// the next `poll`.
    pending_disconnect: Option<TransportEvent>,
}

impl<P: TransportAdapter, F: TransportAdapter> FallbackClient<P, F> {
    /// Use `primary`, or the transport `make_fallback` connects if the primary failed to
    /// construct, fails before connecting, or has not connected `primary_deadline_ms` after the
    /// first `poll`.
    pub fn new(
        primary: Result<P, NetError>,
        make_fallback: impl FnOnce() -> F + Send + Sync + 'static,
        primary_deadline_ms: u64,
    ) -> Self {
        let mut client = Self {
            active: Active::Closed,
            make_fallback: Some(Box::new(make_fallback)),
            primary_deadline_ms,
            started_ms: None,
            fallback_reason: None,
            fell_back_at_ms: None,
            scratch: Vec::new(),
            pending_disconnect: None,
        };
        match primary {
            Ok(adapter) => {
                client.active = Active::Primary {
                    adapter,
                    connected: false,
                };
            }
            Err(error) => client.fall_back(format!("primary transport failed: {error}"), None),
        }
        client
    }

    /// Whether the fallback transport is in use.
    #[must_use]
    pub fn using_fallback(&self) -> bool {
        matches!(self.active, Active::Fallback(_))
    }

    /// Why the primary was abandoned, if it was.
    #[must_use]
    pub fn fallback_reason(&self) -> Option<&str> {
        self.fallback_reason.as_deref()
    }

    /// Milliseconds from the first `poll` to the switch, if the switch happened during a poll.
    #[must_use]
    pub fn fallback_after_ms(&self) -> Option<u64> {
        Some(self.fell_back_at_ms?.saturating_sub(self.started_ms?))
    }

    fn fall_back(&mut self, reason: String, now_ms: Option<u64>) {
        let Some(make) = self.make_fallback.take() else {
            self.active = Active::Closed;
            return;
        };
        // Dropping the primary closes it and releases its resources.
        self.active = Active::Fallback(make());
        self.fallback_reason = Some(reason);
        self.fell_back_at_ms = now_ms;
    }
}

impl<P: TransportAdapter, F: TransportAdapter> TransportAdapter for FallbackClient<P, F> {
    fn poll(&mut self, now_ms: u64, out: &mut Vec<TransportEvent>) {
        if let Some(event) = self.pending_disconnect.take() {
            out.push(event);
        }
        let started = *self.started_ms.get_or_insert(now_ms);
        if let Active::Primary { adapter, connected } = &mut self.active {
            self.scratch.clear();
            adapter.poll(now_ms, &mut self.scratch);
            if *connected {
                out.append(&mut self.scratch);
                return;
            }
            let mut failure = None;
            for event in self.scratch.drain(..) {
                match event {
                    TransportEvent::Connected { .. } => {
                        *connected = true;
                        out.push(event);
                    }
                    TransportEvent::Disconnected { reason, .. } if !*connected => {
                        failure = Some(format!("primary transport failed: {reason}"));
                        break;
                    }
                    other => out.push(other),
                }
            }
            if *connected {
                return;
            }
            let failure = failure.or_else(|| {
                (now_ms.saturating_sub(started) >= self.primary_deadline_ms).then(|| {
                    format!(
                        "primary transport did not connect within {} ms",
                        self.primary_deadline_ms
                    )
                })
            });
            match failure {
                Some(reason) => self.fall_back(reason, Some(now_ms)),
                None => return,
            }
        }
        if let Active::Fallback(adapter) = &mut self.active {
            adapter.poll(now_ms, out);
        }
    }

    fn send(&mut self, peer: PeerId, lane: Lane, payload: &[u8]) -> Result<(), NetError> {
        match &mut self.active {
            Active::Primary { adapter, .. } => adapter.send(peer, lane, payload),
            Active::Fallback(adapter) => adapter.send(peer, lane, payload),
            Active::Closed => Err(NetError::Disconnected { peer }),
        }
    }

    fn disconnect(&mut self, peer: PeerId, reason: &str) {
        match &mut self.active {
            Active::Primary { adapter, connected } => {
                adapter.disconnect(peer, reason);
                if !*connected {
                    // The caller gave up: do not try the fallback afterwards, and report the
                    // disconnect as a connected transport would.
                    self.make_fallback = None;
                    self.active = Active::Closed;
                    self.pending_disconnect = Some(TransportEvent::Disconnected {
                        peer,
                        reason: reason.to_owned(),
                    });
                }
            }
            Active::Fallback(adapter) => adapter.disconnect(peer, reason),
            Active::Closed => {}
        }
    }

    fn security(&self) -> TransportSecurity {
        match &self.active {
            Active::Primary { adapter, .. } => adapter.security(),
            Active::Fallback(adapter) => adapter.security(),
            Active::Closed => TransportSecurity::Unencrypted {
                reason: "no transport connected".into(),
            },
        }
    }

    fn stats(&self) -> TransportStats {
        match &self.active {
            Active::Primary { adapter, .. } => adapter.stats(),
            Active::Fallback(adapter) => adapter.stats(),
            Active::Closed => TransportStats::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A scripted primary that never connects, or fails with a reason.
    #[derive(Default)]
    struct Primary {
        fail_with: Option<String>,
        connect: bool,
        polled: bool,
    }

    impl TransportAdapter for Primary {
        fn poll(&mut self, _now_ms: u64, out: &mut Vec<TransportEvent>) {
            if self.polled {
                return;
            }
            self.polled = true;
            if let Some(reason) = self.fail_with.clone() {
                out.push(TransportEvent::Disconnected {
                    peer: PeerId(1),
                    reason,
                });
            } else if self.connect {
                out.push(TransportEvent::Connected {
                    peer: PeerId(1),
                    remote_label: "primary".into(),
                });
            }
        }
        fn send(&mut self, _: PeerId, _: Lane, _: &[u8]) -> Result<(), NetError> {
            Ok(())
        }
        fn disconnect(&mut self, _: PeerId, _: &str) {}
        fn security(&self) -> TransportSecurity {
            TransportSecurity::EncryptedAuthenticated {
                protocol: "primary".into(),
                cipher_note: String::new(),
            }
        }
        fn stats(&self) -> TransportStats {
            TransportStats::default()
        }
    }

    fn fallback() -> Primary {
        Primary {
            connect: true,
            ..Primary::default()
        }
    }

    #[test]
    fn a_connected_primary_is_kept() {
        let mut client = FallbackClient::new(
            Ok(Primary {
                connect: true,
                ..Primary::default()
            }),
            fallback,
            100,
        );
        let mut events = Vec::new();
        client.poll(0, &mut events);
        client.poll(10_000, &mut events);
        assert!(!client.using_fallback());
        assert!(matches!(events[..], [TransportEvent::Connected { .. }]));
    }

    #[test]
    fn a_failed_primary_falls_back_without_reporting_the_failure() {
        let mut client = FallbackClient::new(
            Ok(Primary {
                fail_with: Some("ready failed".into()),
                ..Primary::default()
            }),
            fallback,
            100,
        );
        let mut events = Vec::new();
        client.poll(5, &mut events);
        assert!(client.using_fallback());
        assert_eq!(
            client.fallback_reason(),
            Some("primary transport failed: ready failed")
        );
        assert_eq!(client.fallback_after_ms(), Some(0));
        // Only the fallback's connection is reported, not the primary's failure.
        assert!(
            matches!(&events[..], [TransportEvent::Connected { remote_label, .. }] if remote_label == "primary"),
            "{events:?}"
        );
        assert!(matches!(
            client.security(),
            TransportSecurity::EncryptedAuthenticated { .. }
        ));
    }

    #[test]
    fn a_silent_primary_falls_back_at_the_deadline() {
        let mut client = FallbackClient::new(Ok(Primary::default()), fallback, 100);
        let mut events = Vec::new();
        client.poll(1_000, &mut events);
        client.poll(1_099, &mut events);
        assert!(!client.using_fallback());
        client.poll(1_100, &mut events);
        assert!(client.using_fallback());
        assert_eq!(client.fallback_after_ms(), Some(100));
        assert_eq!(
            client.fallback_reason(),
            Some("primary transport did not connect within 100 ms")
        );
    }

    #[test]
    fn a_primary_that_failed_to_construct_uses_the_fallback_at_once() {
        let client = FallbackClient::<Primary, _>::new(
            Err(NetError::Rejected {
                code: "quic_client_handshake",
                detail: "timed out".into(),
            }),
            fallback,
            100,
        );
        assert!(client.using_fallback());
        assert!(client.fallback_reason().unwrap().contains("timed out"));
    }

    #[test]
    fn disconnecting_before_the_primary_connects_skips_the_fallback() {
        let mut client = FallbackClient::new(Ok(Primary::default()), fallback, 100);
        let mut events = Vec::new();
        client.poll(0, &mut events);
        client.disconnect(PeerId(1), "player left");
        client.poll(500, &mut events);
        assert!(!client.using_fallback());
        assert!(client.send(PeerId(1), Lane::ControlReliable, b"x").is_err());
        // The caller hears its disconnect once, as from a connected transport.
        assert!(
            matches!(&events[..], [TransportEvent::Disconnected { reason, .. }] if reason == "player left"),
            "{events:?}"
        );
        client.poll(600, &mut events);
        assert_eq!(events.len(), 1);
    }
}
