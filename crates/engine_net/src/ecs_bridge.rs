//! ECS auto-replication bridge (`#![forbid(unsafe_code)]`, pointer-width clean).
//!
//! Enforces Matthew's Hard Rule #16: *single-player runs the exact same simulation and replication
//! code through an in-process transport rather than a separate offline fork.*
//!
//! Games attach [`Replicated`] alongside [`Transform`] on ECS entities and add
//! [`NetReplicationPlugin`] configured from any `Net::*()` preset (`Net::single()`, `Net::coop()`,
//! `Net::fps()`, `Net::mmo()`, etc.).
#![forbid(unsafe_code)]

use crate::presets::{HostingKind, NetPresetConfig};
use crate::replication::{
    InterestScope, MoveInput2d, ReplicatedId, ReplicatedState2d, ReplicationClient,
    ReplicationServer, SnapshotDelta,
};
use crate::sim_transport::{NetProfile, SimulatedLink};
use crate::traits::{Lane, PeerId, PlayerId, TransportAdapter, TransportEvent};
use engine_core::{App, Entity, Plugin, Resources, Stage, Transform, World};
use std::collections::{BTreeMap, BTreeSet};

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

/// Shared ECS networking resource driving offline single-player (`Net::single()`) and in-process
/// adverse-network replication over `SimulatedLink`, through the same `ReplicationServer` +
/// `ReplicationClient` pipeline. Injecting a real-socket transport is not wired yet.
pub struct NetReplicationResource {
    pub config: NetPresetConfig,
    pub server: ReplicationServer,
    pub client: ReplicationClient,
    pub link: SimulatedLink,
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
            server,
            client,
            link,
            local_peer: PeerId(1),
            controlled_entity,
            queued_local_input: None,
            tick: 0,
            now_ms: 0,
            packets_exchanged: 0,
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
        }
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
        app.insert_resource(NetReplicationResource::from_preset(
            self.config.clone(),
            self.local_player,
            self.controlled_entity,
            self.link_profile,
            self.seed,
        ));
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
    net.server.tick = net.tick;

    // 1. Mirror any newly-spawned ECS replicated entities onto the authoritative server
    // (preserving server-authoritative positions for already-tracked entities).
    for (rep, tf) in world.query::<(&Replicated, &Transform)>().iter() {
        if net.server.entity(rep.id).is_none() {
            net.server.upsert_entity(ReplicatedState2d::from_pixels(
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
    if let Some(inp) = net.queued_local_input.take() {
        net.client.predict_local_input(inp);
        if let Ok(wire) = inp.encode()
            && net
                .link
                .client
                .send(net.local_peer, Lane::InputUnreliable, &wire)
                .is_ok()
        {
            net.packets_exchanged = net.packets_exchanged.saturating_add(1);
        }
    }

    net.link.pump(net.now_ms);

    // 3. Authoritative server polls inbound inputs and integrates owned entity.
    let mut events = Vec::new();
    net.link.server.poll(net.now_ms, &mut events);
    for ev in events.drain(..) {
        if let TransportEvent::Message {
            lane: Lane::InputUnreliable,
            payload,
            ..
        } = ev
            && let Ok(inp) = MoveInput2d::decode(&payload)
            && let Some(cid) = net.controlled_entity
        {
            let _ = net.server.apply_client_input(net.local_peer, cid, inp);
        }
    }

    // 4. Server sends interest-filtered bitpacked delta snapshot back over the transport.
    if let Ok(delta) = net.server.build_snapshot_for_peer(net.local_peer)
        && let Ok(wire) = delta.encode()
        && net
            .link
            .server
            .send(net.local_peer, Lane::StateUnreliable, &wire)
            .is_ok()
    {
        net.packets_exchanged = net.packets_exchanged.saturating_add(1);
    }

    net.link.pump(net.now_ms);

    // 5. Client polls deltas and applies them back onto ECS Transforms.
    net.link.client.poll(net.now_ms, &mut events);
    let mut updated = false;
    for ev in events.drain(..) {
        if let TransportEvent::Message {
            lane: Lane::StateUnreliable,
            payload,
            ..
        } = ev
            && let Ok(delta) = SnapshotDelta::decode(&payload)
        {
            net.server.ack_snapshot(net.local_peer, delta.tick);
            net.client.apply_snapshot(&delta);
            updated = true;
        }
    }

    if updated {
        apply_client_replication_to_ecs(world, &net.client);
    }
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
