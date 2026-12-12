//! The client half of a Patina session over any [`TransportAdapter`].
//!
//! [`SessionClient`] wraps [`ClientSession`]: it sends `ClientHello` when the transport connects,
//! answers the server through the handshake, sends sequenced inputs once welcomed, and hands back
//! the state deltas whose epoch and sequence the session accepted. Native QUIC, WebTransport,
//! the WebSocket fallback and in-process links all use it the same way.
//!
//! When the transport connects again (a WebSocket with `auto_reconnect`, say), the client runs
//! the handshake again with its ticket, and the server admits it as a new join with a fresh
//! snapshot sequence. To keep the same player instead, make a [`SessionClient::resuming`] with
//! the secret from the last `Welcome` ([`ClientSession::resume_secret`]).
#![forbid(unsafe_code)]

use crate::replication::ReplicatedId;
use crate::session::{ClientSession, RejectCode, ServerPolicy, SessionMessage, SessionState};
use crate::traits::{Lane, NetError, PeerId, PlayerId, TransportAdapter, TransportEvent};

/// What a [`SessionClient`] learned from one poll.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionEvent {
    /// The server accepted this client.
    Welcomed {
        player: PlayerId,
        /// The entity this player controls, if the game gave it one.
        controlled_entity: Option<ReplicatedId>,
        replication_epoch: u32,
    },
    /// The server refused this client (`code` is set), or the server's hello broke the version
    /// floor or schema (`code` is `None`).
    Rejected {
        code: Option<RejectCode>,
        detail: String,
    },
    /// A state delta from the current epoch, in sequence.
    State { tick: u64, payload: Vec<u8> },
    /// The transport closed, with the reason it gave.
    Disconnected { reason: String },
}

/// The handshake target: what the server checks in `ClientHello`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionTarget {
    pub schema_hash: u64,
    pub content_hash: u64,
    pub mode_id: u8,
}

impl From<&ServerPolicy> for SessionTarget {
    fn from(policy: &ServerPolicy) -> Self {
        Self {
            schema_hash: policy.schema_hash,
            content_hash: policy.content_hash,
            mode_id: policy.mode_id,
        }
    }
}

/// Drives one [`ClientSession`] over a client-side [`TransportAdapter`].
pub struct SessionClient {
    session: ClientSession,
    client_nonce: [u8; 16],
    server: Option<PeerId>,
    scratch: Vec<TransportEvent>,
}

impl SessionClient {
    /// A client that will present `ticket` to the game's authenticator.
    #[must_use]
    pub fn new(target: SessionTarget, ticket: Vec<u8>, client_nonce: [u8; 16]) -> Self {
        Self {
            session: ClientSession::new(
                target.schema_hash,
                target.content_hash,
                target.mode_id,
                ticket,
            ),
            client_nonce,
            server: None,
            scratch: Vec::new(),
        }
    }

    /// A client that presents a resume secret from an earlier `Welcome` instead of a ticket.
    #[must_use]
    pub fn resuming(
        target: SessionTarget,
        resume_secret: [u8; 16],
        client_nonce: [u8; 16],
    ) -> Self {
        let mut client = Self::new(target, Vec::new(), client_nonce);
        client.session.prepare_resume(resume_secret);
        client
    }

    /// The underlying session state machine.
    #[must_use]
    pub fn session(&self) -> &ClientSession {
        &self.session
    }

    #[must_use]
    pub fn is_active(&self) -> bool {
        self.session.state == SessionState::Active
    }

    /// Poll `transport` and run the handshake, appending what happened to `out`.
    pub fn poll(
        &mut self,
        transport: &mut dyn TransportAdapter,
        now_ms: u64,
        out: &mut Vec<SessionEvent>,
    ) {
        self.scratch.clear();
        transport.poll(now_ms, &mut self.scratch);
        let events = std::mem::take(&mut self.scratch);
        for event in &events {
            match event {
                TransportEvent::Connected { peer, .. } => {
                    self.server = Some(*peer);
                    let hello = self.session.begin_handshake(self.client_nonce);
                    let _ = self.send(transport, Lane::ControlReliable, &hello);
                }
                TransportEvent::Message { lane, payload, .. } => {
                    self.on_message(transport, *lane, payload, now_ms, out);
                }
                TransportEvent::Disconnected { reason, .. } => {
                    self.refused_by_close(reason, out);
                    out.push(SessionEvent::Disconnected {
                        reason: reason.clone(),
                    });
                }
            }
        }
        self.scratch = events;
    }

    fn on_message(
        &mut self,
        transport: &mut dyn TransportAdapter,
        lane: Lane,
        payload: &[u8],
        now_ms: u64,
        out: &mut Vec<SessionEvent>,
    ) {
        let was_active = self.is_active();
        let was_failed = self.session.state == SessionState::Failed;
        match self.session.on_lane_message(lane, payload, now_ms) {
            Ok((reply, state)) => {
                if let Some((lane, message)) = reply {
                    let _ = self.send(transport, lane, &message);
                }
                if let Some((tick, payload)) = state {
                    out.push(SessionEvent::State { tick, payload });
                }
            }
            Err(error) => {
                if !was_failed && self.session.state == SessionState::Failed {
                    out.push(SessionEvent::Rejected {
                        code: None,
                        detail: error.to_string(),
                    });
                }
                // Anything else was a malformed packet; the session ignores it.
                return;
            }
        }
        if !was_active
            && self.is_active()
            && let Some(player) = self.session.player_id
        {
            out.push(SessionEvent::Welcomed {
                player,
                controlled_entity: self.session.controlled_entity,
                replication_epoch: self.session.replication_epoch,
            });
        }
        if !was_failed
            && self.session.state == SessionState::Failed
            && let Some((code, detail)) = self.session.last_reject.clone()
        {
            out.push(SessionEvent::Rejected {
                code: Some(code),
                detail,
            });
        }
    }

    /// A server refuses with `Reject` and closes at once, giving "rejected: <code>: <detail>"
    /// as the close reason. If the close overtook the `Reject`, report the refusal from the
    /// reason, so the caller can act on it (a refused resume falls back to a fresh join).
    fn refused_by_close(&mut self, reason: &str, out: &mut Vec<SessionEvent>) {
        if self.is_active() || self.session.state == SessionState::Failed {
            return;
        }
        let Some((_, refusal)) = reason.split_once("rejected: ") else {
            return;
        };
        let (name, detail) = refusal.split_once(": ").unwrap_or((refusal, ""));
        let Some(code) = RejectCode::from_name(name.trim()) else {
            return;
        };
        self.session.state = SessionState::Failed;
        self.session.last_reject = Some((code, detail.to_owned()));
        out.push(SessionEvent::Rejected {
            code: Some(code),
            detail: detail.to_owned(),
        });
    }

    /// Send one input frame for `tick` on the unreliable input lane.
    ///
    /// # Errors
    /// `Rejected` with code `session_not_active` before the server's `Welcome`; otherwise the
    /// transport's send error.
    pub fn send_input(
        &mut self,
        transport: &mut dyn TransportAdapter,
        tick: u64,
        payload: Vec<u8>,
    ) -> Result<(), NetError> {
        let Some(frame) = self.session.make_input_frame(tick, payload) else {
            return Err(NetError::Rejected {
                code: "session_not_active",
                detail: "inputs are sent only after the server's Welcome".into(),
            });
        };
        self.send(transport, Lane::InputUnreliable, &frame)
    }

    fn send(
        &self,
        transport: &mut dyn TransportAdapter,
        lane: Lane,
        message: &SessionMessage,
    ) -> Result<(), NetError> {
        let server = self.server.ok_or(NetError::Rejected {
            code: "transport_not_connected",
            detail: "the transport has not reported a connection yet".into(),
        })?;
        transport.send(server, lane, &message.encode()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory_transport::memory_pair;

    const TARGET: SessionTarget = SessionTarget {
        schema_hash: 1,
        content_hash: 2,
        mode_id: 0,
    };

    fn closed_with(reason: &str) -> Vec<SessionEvent> {
        let (mut server, mut player) = memory_pair("local");
        let mut client = SessionClient::resuming(TARGET, [7; 16], [1; 16]);
        let mut events = Vec::new();
        client.poll(&mut player, 0, &mut events);
        // The server's Reject was lost; only its close reason arrives.
        server.disconnect(PeerId(1), reason);
        client.poll(&mut player, 0, &mut events);
        events
    }

    #[test]
    fn a_refusal_carried_only_by_the_close_reason_is_reported() {
        let events = closed_with(
            "QUIC connection closed: rejected: resume_invalid: Invalid or expired resume token",
        );
        assert_eq!(
            events,
            [
                SessionEvent::Rejected {
                    code: Some(RejectCode::ResumeInvalid),
                    detail: "Invalid or expired resume token".into(),
                },
                SessionEvent::Disconnected {
                    reason: "QUIC connection closed: rejected: resume_invalid: Invalid or \
                             expired resume token"
                        .into(),
                },
            ]
        );
    }

    #[test]
    fn other_closes_are_only_disconnects() {
        for reason in [
            "QUIC connection closed",
            "rejected: no_such_code: x",
            "session handshake timed out",
        ] {
            let events = closed_with(reason);
            assert!(
                events
                    .iter()
                    .all(|e| matches!(e, SessionEvent::Disconnected { .. })),
                "{reason}: {events:?}"
            );
        }
    }
}
