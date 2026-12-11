//! ECS auto-replication bridge (`#![forbid(unsafe_code)]`, pointer-width clean).
//!
//! Enforces Matthew's Hard Rule #16: *single-player runs the exact same simulation and replication
//! code through an in-process transport rather than a separate offline fork.*
//!
//! Games attach [`Replicated`] alongside [`Transform`] on ECS entities and add
//! [`NetReplicationPlugin`] configured from any `Net::*()` preset (`Net::single()`, `Net::coop()`,
//! `Net::fps()`, `Net::mmo()`, etc.).
//!
//! The same plugin also plays against a real server: [`NetReplicationPlugin::remote_client`]
//! takes any client [`TransportAdapter`] (native QUIC, WebTransport, the WebSocket fallback or a
//! game's own) and a [`SessionClient`], joins through the session handshake, sends the queued
//! local input each fixed tick and mirrors the server's snapshots into the ECS world.
#![forbid(unsafe_code)]

use crate::presets::{HostingKind, NetPresetConfig};
use crate::replication::{
    InterestScope, MoveInput2d, ReplicatedId, ReplicatedState2d, ReplicationClient,
    ReplicationServer, SnapshotDelta,
};
use crate::session_client::{SessionClient, SessionEvent};
use crate::sim_transport::{NetProfile, SimulatedLink};
use crate::traits::{Lane, PeerId, PlayerId, TransportAdapter, TransportEvent};
use engine_core::{App, Entity, Plugin, Resources, Stage, Transform, World};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

/// ECS marker component declaring that an entity's 2D [`Transform`] & state participate in
/// authoritative server replication with server-enforced [`InterestScope`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Replicated {
    pub id: ReplicatedId,
    pub owner: Option<PlayerId>,
    pub scope: InterestScope,
    pub health: u16,
    pub flags: u16,
}

impl Replicated {
    #[must_use]
    pub const fn public(id: ReplicatedId) -> Self {
        Self {
            id,
            owner: None,
            scope: InterestScope::SpatialPublic,
            health: 100,
            flags: 0,
        }
    }

    #[must_use]
    pub const fn owned_public(id: ReplicatedId, owner: PlayerId) -> Self {
        Self {
            id,
            owner: Some(owner),
            scope: InterestScope::SpatialPublic,
            health: 100,
            flags: 0,
        }
    }

    #[must_use]
    pub const fn owner_only(id: ReplicatedId, owner: PlayerId) -> Self {
        Self {
            id,
            owner: Some(owner),
            scope: InterestScope::OwnerOnly { owner },
            health: 100,
            flags: 0,
        }
    }
}

/// Synchronizes all ECS entities carrying `(&Replicated, &Transform)` into an authoritative
/// [`ReplicationServer`], despawning server entries whose ECS entity was removed.
pub fn sync_ecs_to_server_replication(world: &World, server: &mut ReplicationServer) {
    let mut live_ids = BTreeSet::new();
    for (rep, tf) in world.query::<(&Replicated, &Transform)>().iter() {
        live_ids.insert(rep.id);
        let prev_vel = server.entity(rep.id).map_or([0.0, 0.0], |s| {
            [f32::from(s.vel_x_q16) / 16.0, f32::from(s.vel_y_q16) / 16.0]
        });
        server.upsert_entity(ReplicatedState2d::from_pixels(
            rep.id,
            [tf.position.x, tf.position.y],
            prev_vel,
            rep.health,
            rep.flags,
            rep.owner,
            rep.scope,
        ));
    }
    // Remove server replicas for ECS entities that no longer exist.
    let stale: Vec<ReplicatedId> = server
        .entity_ids()
        .filter(|id| !live_ids.contains(id))
        .collect();
    for id in stale {
        server.despawn_entity(id);
    }
}

/// Applies the latest authoritative states from [`ReplicationClient`] back into an ECS [`World`],
/// updating matching `Replicated` entities, spawning newly-visible replicated proxies, and
/// despawning entities removed from this client's interest set.
pub fn apply_client_replication_to_ecs(world: &mut World, client: &ReplicationClient) {
    let mut existing: BTreeMap<ReplicatedId, Entity> = BTreeMap::new();
    for (entity, rep) in world.query::<(Entity, &Replicated)>().iter() {
        existing.insert(rep.id, entity);
    }

    // 1. Update existing or spawn newly-visible replicated entities.
    for (&rep_id, state) in &client.entities {
        let [px, py] = state.pos_px();
        if let Some(&entity) = existing.get(&rep_id) {
            if let Ok(mut tf) = world.get::<&mut Transform>(entity) {
                tf.position.x = px;
                tf.position.y = py;
            }
            if let Ok(mut rep) = world.get::<&mut Replicated>(entity) {
                rep.health = state.health;
                rep.flags = state.flags;
                rep.owner = state.owner;
            }
        } else {
            world.spawn((
                Replicated {
                    id: rep_id,
                    owner: state.owner,
                    scope: state.scope,
                    health: state.health,
                    flags: state.flags,
                },
                Transform::from_xy(px, py),
            ));
        }
    }

    // 2. Despawn proxies that left this client's interest boundary or despawned on the server.
    let mut to_despawn = Vec::new();
    for (rep_id, entity) in existing {
        if !client.entities.contains_key(&rep_id) {
            to_despawn.push(entity);
        }
    }
    for entity in to_despawn {
        let _ = world.despawn(entity);
    }
}

/// How a [`NetReplicationResource`] reaches its authoritative server.
#[allow(
    clippy::large_enum_variant,
    reason = "one per app, held in a resource; boxing the in-process server buys nothing"
)]
pub enum NetReplicationTransport {
    /// Offline (`Net::single()`) or simulated adverse-network play: the authoritative server runs
    /// in this process and talks to the client over a [`SimulatedLink`].
    InProcess {
        server: ReplicationServer,
        link: SimulatedLink,
    },
    /// A remote authoritative server (`patina-net-server` or a game's own host) reached over a
    /// real client transport.
    RemoteClient(RemoteSession),
}

/// A client's connection to a remote server: its transport, its session, and what happened last.
pub struct RemoteSession {
    transport: Box<dyn TransportAdapter>,
    session: SessionClient,
    events: Vec<SessionEvent>,
    /// The last refusal from the server or the handshake, as `code: detail`.
    pub last_reject: Option<String>,
    /// The reason the transport last gave for closing.
    pub last_disconnect: Option<String>,
    /// Snapshots received and applied.
    pub snapshots_applied: u64,
}

impl RemoteSession {
    /// Whether the server has welcomed this client and the session is live.
    #[must_use]
    pub fn is_active(&self) -> bool {
        self.session.is_active()
    }

    /// The session state machine, for its player, epoch and resume secret.
    #[must_use]
    pub fn session(&self) -> &SessionClient {
        &self.session
    }

    /// The transport, for its stats.
    #[must_use]
    pub fn transport(&self) -> &dyn TransportAdapter {
        self.transport.as_ref()
    }
}

/// Shared ECS networking resource. Offline single-player (`Net::single()`), in-process
/// adverse-network replication over `SimulatedLink`, and a client of a remote server all use the
/// same `ReplicationClient` and snapshot codec; see [`NetReplicationTransport`].
pub struct NetReplicationResource {
    pub config: NetPresetConfig,
    pub transport: NetReplicationTransport,
    pub client: ReplicationClient,
    pub local_peer: PeerId,
    pub controlled_entity: Option<ReplicatedId>,
    pub queued_local_input: Option<MoveInput2d>,
    pub tick: u64,
    pub now_ms: u64,
    pub packets_exchanged: u64,
}

impl NetReplicationResource {
    /// Builds a replication resource from any [`NetPresetConfig`]. Offline `Net::single()` uses
    /// `NetProfile::InProcess` (`0 ms` latency, `0%` loss) over the exact same wire codec!
    #[must_use]
    pub fn from_preset(
        config: NetPresetConfig,
        local_player: PlayerId,
        controlled_entity: Option<ReplicatedId>,
        link_profile: NetProfile,
        seed: u64,
    ) -> Self {
        let mut server =
            ReplicationServer::new(config.view_radius, config.max_visible_entities as usize);
        server.add_peer(PeerId(1), local_player, 1, [0.0, 0.0]);
        let client = ReplicationClient::new(local_player, controlled_entity);
        let effective_profile = if config.hosting == HostingKind::Offline {
            NetProfile::InProcess
        } else {
            link_profile
        };
        let link = SimulatedLink::pair(effective_profile, seed);
        Self {
            config,
            transport: NetReplicationTransport::InProcess { server, link },
            client,
            local_peer: PeerId(1),
            controlled_entity,
            queued_local_input: None,
            tick: 0,
            now_ms: 0,
            packets_exchanged: 0,
        }
    }

    /// A client of a remote server over `transport`. `session` carries the handshake target and
    /// the game's ticket (or resume secret); the player and its controlled entity come from the
    /// server's `Welcome`.
    #[must_use]
    pub fn remote_client(
        config: NetPresetConfig,
        transport: Box<dyn TransportAdapter>,
        session: SessionClient,
    ) -> Self {
        Self {
            config,
            transport: NetReplicationTransport::RemoteClient(RemoteSession {
                transport,
                session,
                events: Vec::new(),
                last_reject: None,
                last_disconnect: None,
                snapshots_applied: 0,
            }),
            client: ReplicationClient::new(PlayerId(0), None),
            local_peer: PeerId(1),
            controlled_entity: None,
            queued_local_input: None,
            tick: 0,
            now_ms: 0,
            packets_exchanged: 0,
        }
    }

    /// The authoritative server, when it runs in this process.
    #[must_use]
    pub fn server(&self) -> Option<&ReplicationServer> {
        match &self.transport {
            NetReplicationTransport::InProcess { server, .. } => Some(server),
            NetReplicationTransport::RemoteClient(_) => None,
        }
    }

    /// The authoritative server, when it runs in this process.
    pub fn server_mut(&mut self) -> Option<&mut ReplicationServer> {
        match &mut self.transport {
            NetReplicationTransport::InProcess { server, .. } => Some(server),
            NetReplicationTransport::RemoteClient(_) => None,
        }
    }

    /// The remote connection, when this is a client of a remote server.
    #[must_use]
    pub fn remote(&self) -> Option<&RemoteSession> {
        match &self.transport {
            NetReplicationTransport::RemoteClient(remote) => Some(remote),
            NetReplicationTransport::InProcess { .. } => None,
        }
    }

    /// Whether inputs reach a server now: always in process, after the `Welcome` for a remote
    /// server.
    #[must_use]
    pub fn is_connected(&self) -> bool {
        match &self.transport {
            NetReplicationTransport::InProcess { .. } => true,
            NetReplicationTransport::RemoteClient(remote) => remote.is_active(),
        }
    }

    /// Queues the local player's intention input for the next fixed tick.
    pub fn set_local_input(&mut self, axis_x: i8, axis_y: i8, actions: u8) {
        self.queued_local_input = Some(MoveInput2d {
            tick: self.tick.saturating_add(1),
            axis_x,
            axis_y,
            actions,
        });
    }
}

/// Fixed-tick ECS plugin wiring [`NetReplicationResource`] into `Stage::FixedUpdate`.
pub struct NetReplicationPlugin {
    pub config: NetPresetConfig,
    pub local_player: PlayerId,
    pub controlled_entity: Option<ReplicatedId>,
    pub link_profile: NetProfile,
    pub seed: u64,
    /// A remote server's transport and session, taken when the plugin is added.
    remote: Mutex<Option<(Box<dyn TransportAdapter>, SessionClient)>>,
}

impl NetReplicationPlugin {
    #[must_use]
    pub fn from_preset(
        config: NetPresetConfig,
        local_player: PlayerId,
        controlled_entity: Option<ReplicatedId>,
    ) -> Self {
        Self {
            config,
            local_player,
            controlled_entity,
            link_profile: NetProfile::InProcess,
            seed: 0xE5_0001,
            remote: Mutex::new(None),
        }
    }

    /// Play against a remote server over any client `transport` (native QUIC, WebTransport, the
    /// WebSocket fallback or a game's own), joining through `session`.
    #[must_use]
    pub fn remote_client(
        config: NetPresetConfig,
        transport: Box<dyn TransportAdapter>,
        session: SessionClient,
    ) -> Self {
        let mut plugin = Self::from_preset(config, PlayerId(0), None);
        plugin.remote = Mutex::new(Some((transport, session)));
        plugin
    }

    #[must_use]
    pub const fn with_simulated_profile(mut self, profile: NetProfile, seed: u64) -> Self {
        self.link_profile = profile;
        self.seed = seed;
        self
    }
}

impl Plugin for NetReplicationPlugin {
    fn build(&self, app: &mut App) {
        let remote = self
            .remote
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        app.insert_resource(match remote {
            Some((transport, session)) => {
                NetReplicationResource::remote_client(self.config.clone(), transport, session)
            }
            None => NetReplicationResource::from_preset(
                self.config.clone(),
                self.local_player,
                self.controlled_entity,
                self.link_profile,
                self.seed,
            ),
        });
        app.add_system(Stage::FixedUpdate, step_ecs_replication_system);
    }
}

/// Shared fixed-tick replication system: syncs ECS entities -> server -> transport -> client -> ECS.
pub fn step_ecs_replication_system(world: &mut World, res: &mut Resources) {
    let Some(net) = res.get_mut::<NetReplicationResource>() else {
        return;
    };
    net.tick = net.tick.saturating_add(1);
    net.now_ms = net.now_ms.saturating_add(16);
    let updated = match &mut net.transport {
        NetReplicationTransport::InProcess { server, link } => step_in_process(
            world,
            server,
            link,
            &mut net.client,
            InProcessStep {
                tick: net.tick,
                now_ms: net.now_ms,
                local_peer: net.local_peer,
                controlled_entity: net.controlled_entity,
                input: net.queued_local_input.take(),
            },
            &mut net.packets_exchanged,
        ),
        NetReplicationTransport::RemoteClient(remote) => step_remote(
            remote,
            &mut net.client,
            &mut net.controlled_entity,
            net.queued_local_input.take(),
            net.tick,
            net.now_ms,
            &mut net.packets_exchanged,
        ),
    };
    if updated {
        apply_client_replication_to_ecs(world, &net.client);
    }
}

/// One in-process tick's inputs.
struct InProcessStep {
    tick: u64,
    now_ms: u64,
    local_peer: PeerId,
    controlled_entity: Option<ReplicatedId>,
    input: Option<MoveInput2d>,
}

/// Run the in-process server and client for one tick; returns whether a snapshot arrived.
fn step_in_process(
    world: &World,
    server: &mut ReplicationServer,
    link: &mut SimulatedLink,
    client: &mut ReplicationClient,
    step: InProcessStep,
    packets_exchanged: &mut u64,
) -> bool {
    let InProcessStep {
        tick,
        now_ms,
        local_peer,
        controlled_entity,
        input,
    } = step;
    server.tick = tick;

    // 1. Mirror any newly-spawned ECS replicated entities onto the authoritative server
    // (preserving server-authoritative positions for already-tracked entities).
    for (rep, tf) in world.query::<(&Replicated, &Transform)>().iter() {
        if server.entity(rep.id).is_none() {
            server.upsert_entity(ReplicatedState2d::from_pixels(
                rep.id,
                [tf.position.x, tf.position.y],
                [0.0, 0.0],
                rep.health,
                rep.flags,
                rep.owner,
                rep.scope,
            ));
        }
    }

    // 2. Client predicts & sends local input intention over the transport adapter.
    if let Some(inp) = input {
        client.predict_local_input(inp);
        if let Ok(wire) = inp.encode()
            && link
                .client
                .send(local_peer, Lane::InputUnreliable, &wire)
                .is_ok()
        {
            *packets_exchanged = packets_exchanged.saturating_add(1);
        }
    }

    link.pump(now_ms);

    // 3. Authoritative server polls inbound inputs and integrates owned entity.
    let mut events = Vec::new();
    link.server.poll(now_ms, &mut events);
    for ev in events.drain(..) {
        if let TransportEvent::Message {
            lane: Lane::InputUnreliable,
            payload,
            ..
        } = ev
            && let Ok(inp) = MoveInput2d::decode(&payload)
            && let Some(cid) = controlled_entity
        {
            let _ = server.apply_client_input(local_peer, cid, inp);
        }
    }

    // 4. Server sends interest-filtered bitpacked delta snapshot back over the transport.
    if let Ok(delta) = server.build_snapshot_for_peer(local_peer)
        && let Ok(wire) = delta.encode()
        && link
            .server
            .send(local_peer, Lane::StateUnreliable, &wire)
            .is_ok()
    {
        *packets_exchanged = packets_exchanged.saturating_add(1);
    }

    link.pump(now_ms);

    // 5. Client polls deltas and applies them back onto ECS Transforms.
    link.client.poll(now_ms, &mut events);
    let mut updated = false;
    for ev in events.drain(..) {
        if let TransportEvent::Message {
            lane: Lane::StateUnreliable,
            payload,
            ..
        } = ev
            && let Ok(delta) = SnapshotDelta::decode(&payload)
        {
            server.ack_snapshot(local_peer, delta.tick);
            client.apply_snapshot(&delta);
            updated = true;
        }
    }

    updated
}

/// Send this tick's input to a remote server and take what it sent; returns whether a snapshot
/// arrived.
fn step_remote(
    remote: &mut RemoteSession,
    client: &mut ReplicationClient,
    controlled_entity: &mut Option<ReplicatedId>,
    input: Option<MoveInput2d>,
    tick: u64,
    now_ms: u64,
    packets_exchanged: &mut u64,
) -> bool {
    // Inputs before the Welcome have no player to move; they are dropped, not queued.
    if let Some(inp) = input
        && remote.session.is_active()
        && let Ok(wire) = inp.encode()
    {
        client.predict_local_input(inp);
        if remote
            .session
            .send_input(remote.transport.as_mut(), tick, wire)
            .is_ok()
        {
            *packets_exchanged = packets_exchanged.saturating_add(1);
        }
    }
    let mut events = std::mem::take(&mut remote.events);
    remote
        .session
        .poll(remote.transport.as_mut(), now_ms, &mut events);
    let mut updated = false;
    for event in events.drain(..) {
        match event {
            SessionEvent::Welcomed {
                player,
                controlled_entity: entity,
                ..
            } => {
                // A new session starts from the server's next snapshot.
                *client = ReplicationClient::new(player, entity);
                *controlled_entity = entity;
                remote.last_reject = None;
            }
            SessionEvent::State { payload, .. } => {
                if let Ok(delta) = SnapshotDelta::decode(&payload) {
                    client.apply_snapshot(&delta);
                    remote.snapshots_applied = remote.snapshots_applied.saturating_add(1);
                    *packets_exchanged = packets_exchanged.saturating_add(1);
                    updated = true;
                }
            }
            SessionEvent::Rejected { code, detail } => {
                remote.last_reject = Some(match code {
                    Some(code) => format!("{code:?}: {detail}"),
                    None => detail,
                });
            }
            SessionEvent::Disconnected { reason } => remote.last_disconnect = Some(reason),
        }
    }
    remote.events = events;
    updated
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets::Net;

    fn run_same_game_loop(config: NetPresetConfig, profile: NetProfile) -> ([f32; 2], bool) {
        let mut world = World::new();
        let mut res = Resources::new();
        let hero_id = ReplicatedId(1);
        let other_secret_id = ReplicatedId(2);
        world.spawn((
            Replicated::owned_public(hero_id, PlayerId(1)),
            Transform::from_xy(0.0, 0.0),
        ));
        world.spawn((
            Replicated::owner_only(other_secret_id, PlayerId(99)),
            Transform::from_xy(40.0, 40.0),
        ));
        res.insert(NetReplicationResource::from_preset(
            config,
            PlayerId(1),
            Some(hero_id),
            profile,
            0x00BE_EF42,
        ));

        // 5 ticks of full right input (+3 px/tick = +15 px), then let transport drain cleanly.
        for t in 0..25 {
            if t < 5 {
                res.get_mut::<NetReplicationResource>()
                    .unwrap()
                    .set_local_input(127, 0, 0);
            }
            step_ecs_replication_system(&mut world, &mut res);
        }

        let mut hero_pos = [0.0, 0.0];
        let mut secret_present = false;
        for (rep, tf) in world.query::<(&Replicated, &Transform)>().iter() {
            if rep.id == hero_id {
                hero_pos = [tf.position.x, tf.position.y];
            }
            if rep.id == other_secret_id {
                secret_present = true;
            }
        }
        (hero_pos, secret_present)
    }

    #[test]
    fn single_player_offline_and_coop_lan_share_identical_ecs_replication_pipeline() {
        let (pos_single, secret_single) = run_same_game_loop(Net::single(), NetProfile::InProcess);
        let (pos_coop, secret_coop) = run_same_game_loop(Net::coop(), NetProfile::Lan);

        assert_eq!(pos_single, [15.0, 0.0]);
        assert_eq!(pos_coop, pos_single);
        // OwnerOnly(Player 99) entity is stripped from Player 1's ECS world in BOTH modes!
        assert!(!secret_single);
        assert!(!secret_coop);
    }
}
