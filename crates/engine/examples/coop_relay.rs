#![forbid(unsafe_code)]
//! Playable Co-op Authoritative Replication & Interest-Security Demo (`coop_relay`).
//!
//! Renders two side-by-side client viewports in one 320x180 window:
//! - **Left half (Client 1 / Player 1)** and **Right half (Client 2 / Player 2)** connected to an
//!   authoritative `ReplicationServer` over two seeded `SimulatedLink(NetProfile::WifiJitter)` pipes
//!   (real latency, jitter, reordering, and packet loss).
//! - **Cyan Hero 1** (owned by Player 1) and **Coral Hero 2** (owned by Player 2) replicate across
//!   both viewports via bitpacked acknowledged-baseline `SnapshotDelta` packets.
//! - **Gold Secret Treasure** uses `InterestScope::OwnerOnly { owner: PlayerId(1) }`: the server
//!   omits it BEFORE serialization for Client 2, so it renders on Client 1's viewport and never
//!   reaches Client 2's wire stream.
//! - Press **Space** (or hold **ArrowRight / D**) to send a 10-tick movement burst for Player 1
//!   across the jittery network link and watch Hero 1 replicate on both Client 1 and Client 2.
//! - Press **KeyM** to run the live deterministic Rollback + Lockstep + Rewind + MMO Shard check
//!   in-process (and probe `WebTransportAdapter::is_browser_supported()`), illuminating the top
//!   center status badge bright green on pass.
//!
//! Runs natively and on `wasm32-unknown-unknown` (WebGPU primary, WebGL2 fallback).

use engine::glam::{UVec2, Vec2};
use engine::net::{
    InterestScope, Lane, MoveInput2d, NetProfile, PeerId, PlayerId, ReplicatedId,
    ReplicatedState2d, ReplicationClient, ReplicationServer, SimulatedLink, SnapshotDelta,
    TransportAdapter, TransportEvent, WebTransportAdapter, run_modes_check,
};
use engine::prelude::*;
use engine::render::{Camera2d, RenderPlugin, Sprite};

const SIZE: UVec2 = UVec2::new(320, 180);
const LEFT_CENTER_X: f32 = 80.0;
const RIGHT_CENTER_X: f32 = 240.0;
const CENTER_Y: f32 = 90.0;

const HERO1_ID: ReplicatedId = ReplicatedId(1);
const HERO2_ID: ReplicatedId = ReplicatedId(2);
const SECRET_ID: ReplicatedId = ReplicatedId(3);

const WALL_X_MIN_Q64: i32 = -56 * 64;
const WALL_X_MAX_Q64: i32 = 40 * 64;

struct NetDemoState {
    server: ReplicationServer,
    client1: ReplicationClient,
    client2: ReplicationClient,
    link1: SimulatedLink,
    link2: SimulatedLink,
    tick: u64,
    now_ms: u64,
    burst_ticks_remaining: u32,
    recent_inputs: [Option<MoveInput2d>; 3],
    modes_badge_lit: bool,
    webtransport_api_present: bool,
    green_tex: ImageHandle,
    pending_burst: bool,
    pending_modes_check: bool,
}

struct ViewEntity {
    viewport: u8, // 1 = left (Client 1), 2 = right (Client 2)
    rep_id: ReplicatedId,
}

struct StatusBadge;

fn setup(world: &mut World, res: &mut Resources) {
    world.spawn((Camera2d::new(SIZE.as_vec2() * 0.5),));

    let assets = res.get_mut::<AssetServer>().unwrap();
    let left_bg = assets.insert(ImageAsset::solid(158, 180, [24, 30, 44, 255]));
    let right_bg = assets.insert(ImageAsset::solid(158, 180, [22, 36, 40, 255]));
    let divider = assets.insert(ImageAsset::solid(4, 180, [90, 100, 120, 255]));
    let hero1_tex = assets.insert(ImageAsset::solid(16, 16, [52, 188, 240, 255]));
    let hero2_tex = assets.insert(ImageAsset::solid(16, 16, [236, 96, 82, 255]));
    let secret_tex = assets.insert(ImageAsset::solid(16, 16, [248, 206, 54, 255]));
    let badge_idle_tex = assets.insert(ImageAsset::solid(24, 12, [74, 82, 98, 255]));
    let badge_green_tex = assets.insert(ImageAsset::solid(24, 12, [64, 224, 112, 255]));

    // Backdrop halves & center divider.
    world.spawn((
        Sprite::new(left_bg).with_pivot(Vec2::new(79.0, 90.0)),
        Transform::from_xy(79.0, 90.0),
        RenderLayer::PARALLAX_BG,
    ));
    world.spawn((
        Sprite::new(right_bg).with_pivot(Vec2::new(79.0, 90.0)),
        Transform::from_xy(241.0, 90.0),
        RenderLayer::PARALLAX_BG,
    ));
    world.spawn((
        Sprite::new(divider).with_pivot(Vec2::new(2.0, 90.0)),
        Transform::from_xy(160.0, 90.0),
        RenderLayer::GROUND,
    ));

    // Top-center modes/transport status badge.
    world.spawn((
        StatusBadge,
        Sprite::new(badge_idle_tex).with_pivot(Vec2::new(12.0, 6.0)),
        Transform::from_xy(160.0, 18.0),
        RenderLayer::OVERHEAD,
    ));

    // Spawn visual proxies for Client 1 & Client 2 viewports (driven purely from each client's
    // received ReplicationClient state — hidden entities stay offscreen!).
    for (viewport, base_x) in [(1u8, LEFT_CENTER_X), (2u8, RIGHT_CENTER_X)] {
        world.spawn((
            ViewEntity {
                viewport,
                rep_id: HERO1_ID,
            },
            Sprite::new(hero1_tex.clone()).with_pivot(Vec2::splat(8.0)),
            Transform::from_xy(base_x - 24.0, CENTER_Y),
            RenderLayer::ACTORS,
        ));
        world.spawn((
            ViewEntity {
                viewport,
                rep_id: HERO2_ID,
            },
            Sprite::new(hero2_tex.clone()).with_pivot(Vec2::splat(8.0)),
            Transform::from_xy(base_x + 24.0, CENTER_Y),
            RenderLayer::ACTORS,
        ));
        world.spawn((
            ViewEntity {
                viewport,
                rep_id: SECRET_ID,
            },
            Sprite::new(secret_tex.clone()).with_pivot(Vec2::splat(8.0)),
            Transform::from_xy(-200.0, -200.0),
            RenderLayer::ACTORS,
        ));
    }

    // Build authoritative ReplicationServer + two clients over WifiJitter simulated links.
    let mut server = ReplicationServer::new(0.0, 64);
    server.upsert_entity(ReplicatedState2d::from_pixels(
        HERO1_ID,
        [-24.0, 0.0],
        [0.0, 0.0],
        100,
        0,
        Some(PlayerId(1)),
        InterestScope::SpatialPublic,
    ));
    server.upsert_entity(ReplicatedState2d::from_pixels(
        HERO2_ID,
        [24.0, 0.0],
        [0.0, 0.0],
        100,
        0,
        Some(PlayerId(2)),
        InterestScope::SpatialPublic,
    ));
    server.upsert_entity(ReplicatedState2d::from_pixels(
        SECRET_ID,
        [0.0, -36.0],
        [0.0, 0.0],
        100,
        1,
        Some(PlayerId(1)),
        InterestScope::OwnerOnly { owner: PlayerId(1) },
    ));
    server.add_peer(PeerId(1), PlayerId(1), 1, [-24.0, 0.0]);
    server.add_peer(PeerId(2), PlayerId(2), 1, [24.0, 0.0]);

    let mut client1 = ReplicationClient::new(PlayerId(1), Some(HERO1_ID));
    client1.predicted_pos_q64 = [-24 * 64, 0];
    let client2 = ReplicationClient::new(PlayerId(2), Some(HERO2_ID));

    let link1 = SimulatedLink::pair(NetProfile::WifiJitter, 0xC00B_0001);
    let link2 = SimulatedLink::pair(NetProfile::WifiJitter, 0xC00B_0002);

    let mut demo = NetDemoState {
        server,
        client1,
        client2,
        link1,
        link2,
        tick: 0,
        now_ms: 0,
        burst_ticks_remaining: 0,
        recent_inputs: [None; 3],
        modes_badge_lit: false,
        webtransport_api_present: WebTransportAdapter::is_browser_supported(),
        green_tex: badge_green_tex,
        pending_burst: false,
        pending_modes_check: false,
    };

    // Prime initial baseline snapshot delivery across both links so frame 1 is populated cleanly.
    for _ in 0..12 {
        step_network(&mut demo, 0, 0);
    }

    res.insert(demo);
}

fn step_network(demo: &mut NetDemoState, p1_axis_x: i8, p1_axis_y: i8) {
    demo.tick = demo.tick.saturating_add(1);
    demo.now_ms = demo.now_ms.saturating_add(16);
    demo.server.tick = demo.tick;

    // 1. Client 1 submits local input (predicting locally) and sends redundant last-3 inputs
    // over link1 on Lane::InputUnreliable so single-packet Wi-Fi jitter drops recover seamlessly.
    let inp1 = MoveInput2d {
        tick: demo.tick,
        axis_x: p1_axis_x,
        axis_y: p1_axis_y,
        actions: 0,
    };
    demo.client1.predict_local_input(inp1);
    demo.recent_inputs[0] = demo.recent_inputs[1];
    demo.recent_inputs[1] = demo.recent_inputs[2];
    demo.recent_inputs[2] = Some(inp1);
    for redundant in demo.recent_inputs.into_iter().flatten() {
        if let Ok(bytes) = redundant.encode() {
            let _ = demo
                .link1
                .client
                .send(PeerId(1), Lane::InputUnreliable, &bytes);
        }
    }

    // Pump adverse network links to current deterministic clock.
    demo.link1.pump(demo.now_ms);
    demo.link2.pump(demo.now_ms);

    // 2. Server polls inbound client inputs from link1.
    let mut events = Vec::new();
    demo.link1.server.poll(demo.now_ms, &mut events);
    for ev in events.drain(..) {
        if let TransportEvent::Message { payload, .. } = ev
            && let Ok(inp) = MoveInput2d::decode(&payload)
        {
            let _ = demo.server.apply_client_input(PeerId(1), HERO1_ID, inp);
            // Enforce authoritative horizontal wall bounds server-side.
            if let Some(st) = demo.server.entity_mut(HERO1_ID) {
                st.pos_x_q64 = st.pos_x_q64.clamp(WALL_X_MIN_Q64, WALL_X_MAX_Q64);
            }
        }
    }

    // 3. Server builds per-peer interest-filtered bitpacked SnapshotDelta and sends over links.
    if let Ok(delta1) = demo.server.build_snapshot_for_peer(PeerId(1))
        && let Ok(wire1) = delta1.encode()
    {
        let _ = demo
            .link1
            .server
            .send(PeerId(1), Lane::StateUnreliable, &wire1);
    }
    if let Ok(delta2) = demo.server.build_snapshot_for_peer(PeerId(2))
        && let Ok(wire2) = delta2.encode()
    {
        let _ = demo
            .link2
            .server
            .send(PeerId(1), Lane::StateUnreliable, &wire2);
    }

    // 4. Clients poll jittery links and apply validated delta snapshots (with reconciliation).
    demo.link1.client.poll(demo.now_ms, &mut events);
    for ev in events.drain(..) {
        if let TransportEvent::Message { payload, .. } = ev
            && let Ok(delta) = SnapshotDelta::decode(&payload)
        {
            demo.server.ack_snapshot(PeerId(1), delta.tick);
            demo.client1.apply_snapshot(&delta);
        }
    }

    demo.link2.client.poll(demo.now_ms, &mut events);
    for ev in events.drain(..) {
        if let TransportEvent::Message { payload, .. } = ev
            && let Ok(delta) = SnapshotDelta::decode(&payload)
        {
            demo.server.ack_snapshot(PeerId(2), delta.tick);
            demo.client2.apply_snapshot(&delta);
        }
    }

    // Hard security invariant: OwnerOnly(PlayerId(1)) secret MUST NEVER reach Client 2!
    assert!(
        !demo.client2.entities.contains_key(&SECRET_ID),
        "interest security violation: Client 2 received OwnerOnly entity"
    );
}

/// Latch per-frame edge presses once in `PreUpdate` (after `InputPlugin`) so fast 0-tick frames
/// never drop Space/KeyM and slow multi-tick software WebGPU frames only consume each press once.
fn latch_input(_: &mut World, res: &mut Resources) {
    let (burst, modes) = {
        let input = res.get::<InputState>().unwrap();
        (
            input.key_just_pressed(KeyCode::Space),
            input.key_just_pressed(KeyCode::KeyM),
        )
    };
    let demo = res.get_mut::<NetDemoState>().unwrap();
    demo.pending_burst |= burst;
    demo.pending_modes_check |= modes;
}

fn update_coop(world: &mut World, res: &mut Resources) {
    let (move_right, move_left) = {
        let input = res.get::<InputState>().unwrap();
        (
            input.key_pressed(KeyCode::ArrowRight) || input.key_pressed(KeyCode::KeyD),
            input.key_pressed(KeyCode::ArrowLeft) || input.key_pressed(KeyCode::KeyA),
        )
    };

    let mut light_badge = None;
    let (c1_entities, c2_entities) = {
        let demo = res.get_mut::<NetDemoState>().unwrap();
        let trigger_burst = std::mem::take(&mut demo.pending_burst);
        let run_modes = std::mem::take(&mut demo.pending_modes_check);
        if trigger_burst {
            demo.burst_ticks_remaining = 10;
        }
        let move_x = if demo.burst_ticks_remaining > 0 {
            demo.burst_ticks_remaining -= 1;
            127
        } else if move_right {
            127
        } else if move_left {
            -127
        } else {
            0
        };
        step_network(demo, move_x, 0);

        if run_modes && !demo.modes_badge_lit {
            let report = run_modes_check();
            // Probe WebTransport availability safely without panicking on any backend.
            let _wt = demo.webtransport_api_present;
            if report.passed {
                demo.modes_badge_lit = true;
                light_badge = Some(demo.green_tex.clone());
            }
        }
        (demo.client1.entities.clone(), demo.client2.entities.clone())
    };

    // Sync rendered sprite positions strictly from each client's replicated view.
    for (view, tf) in world.query::<(&ViewEntity, &mut Transform)>().iter() {
        let (table, origin_x) = if view.viewport == 1 {
            (&c1_entities, LEFT_CENTER_X)
        } else {
            (&c2_entities, RIGHT_CENTER_X)
        };
        if let Some(st) = table.get(&view.rep_id) {
            let [px, py] = st.pos_px();
            tf.position.x = origin_x + px;
            tf.position.y = CENTER_Y + py;
        } else {
            tf.position.x = -200.0;
            tf.position.y = -200.0;
        }
    }

    if let Some(green) = light_badge {
        for (_, sprite) in world.query::<(&StatusBadge, &mut Sprite)>().iter() {
            sprite.image = green.clone();
        }
    }
}

fn main() {
    let mut app = App::new(AppConfig {
        title: "Patina — Co-op Authoritative Relay".into(),
        viewport: ViewportConfig {
            internal_size: SIZE,
            clear_color: Color::from_rgba8(18, 22, 32, 255),
            ..Default::default()
        },
        ..Default::default()
    });
    app.add_plugin(PlatformPlugin {
        window: WindowConfig {
            initial_size: SIZE * 2,
            ..Default::default()
        },
    })
    .add_plugin(AssetPlugin::default())
    .add_plugin(InputPlugin)
    .add_plugin(RenderPlugin::default())
    .add_system(Stage::Startup, setup)
    .add_system(Stage::PreUpdate, latch_input)
    .add_system(Stage::FixedUpdate, update_coop);
    app.run();
}
