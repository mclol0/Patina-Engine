use engine_ai::*;
use engine_core::{
    App, AppConfig, PrecipitationKind, Transform, WeatherState, WorldClock, WorldTime,
    digest::canonical_digest,
};
use engine_ecs::physics2d::{CollisionKind, CollisionTiles, CollisionWorld2d};
use engine_nav::Cell;
use glam::{IVec2, Vec2};
use serde_json::{Value, json};
const GUARD: &str = include_str!("../../../testdata/brains/guard.brain.json");
const RESIDENT: &str = include_str!("../../../testdata/brains/resident.brain.json");

fn actor(id: u64, x: i32) -> Target {
    Target {
        id,
        pixel: Cell::new(x, 4),
        owner: None,
    }
}
fn observer(id: u64) -> AgentSenses {
    AgentSenses {
        body: actor(id, 0),
        facing: [1, 0],
    }
}
fn actions() -> ActionRegistry {
    let mut actions = ActionRegistry::default();
    for s in ["patrol", "search", "chase", "shelter", "market", "home"] {
        actions.register(s, |_| Status::Running).unwrap();
    }
    actions
}
fn compile(text: &str) -> CompiledBrain {
    serde_json::from_str::<Brain>(text)
        .unwrap()
        .compile(&actions())
        .unwrap()
}

#[test]
fn guard_loses_occluded_target_searches_last_sighting_and_forgets_on_exact_tick() {
    let mut state = BrainState::new(&compile(GUARD));
    let mut collision = CollisionWorld2d::default();
    let mut wall = CollisionTiles::new(Vec2::ZERO, 8).unwrap();
    wall.set(IVec2::new(1, 0), Some(CollisionKind::Solid));
    collision.tiles.insert(1, wall);
    let targets = [actor(9, 32), actor(1, -8), actor(12, 180)];
    let sound = [actor(6, 30), actor(3, 100)];
    let damage = [Damage {
        victim: 4,
        source: actor(7, -1),
    }];
    let clock = WorldClock::default();
    let mut replay = Vec::new();
    for tick in 1..=45 {
        if tick == 8 {
            collision
                .tiles
                .get_mut(&1)
                .unwrap()
                .set(IVec2::new(1, 0), Some(CollisionKind::Sensor));
        }
        if tick == 12 {
            collision
                .tiles
                .get_mut(&1)
                .unwrap()
                .set(IVec2::new(1, 0), Some(CollisionKind::Solid));
        }
        let frame = AiFrame {
            tick,
            seed: 0,
            clock: &clock,
            weather: &WeatherState::CLEAR,
            collision: &collision,
            targets: &targets,
            sounds: if tick == 13 { &sound } else { &[] },
            damage: if tick == 14 { &damage } else { &[] },
        };
        let action = state
            .tick(&frame, &observer(4))
            .unwrap()
            .last_action
            .as_deref()
            .unwrap();
        assert_eq!(
            action,
            match tick {
                1..=7 | 33.. => "patrol",
                8..=11 => "chase",
                _ => "search",
            },
            "tick {tick}"
        );
        let snapshot = state.inspect().unwrap();
        if (8..=32).contains(&tick) {
            assert_eq!(snapshot.perception.last_seen.as_ref().unwrap().source, 9);
            assert_eq!(
                snapshot.blackboard["last_seen"],
                Fact::Point(Cell::new(32, 4))
            );
        }
        assert_eq!(
            snapshot.blackboard["heard"],
            Fact::Flag((13..=37).contains(&tick))
        );
        assert_eq!(
            snapshot.blackboard["hurt"],
            Fact::Flag((14..=38).contains(&tick))
        );
        replay.push(serde_json::to_value(snapshot).unwrap());
    }
    let capture = state.inspect().unwrap();
    assert_eq!(capture.recent.len(), HISTORY);
    assert_eq!(capture.recent.first().unwrap().tick, 30);
    assert_eq!(
        canonical_digest(Value::Array(replay)).unwrap(),
        "8c8fc7209ee0731ad7f927e7ebd84e07517d1bb474b44fa40596de0a441a42ab"
    );
}

#[test]
fn resident_utility_schedule_wraps_midnight_and_rain_overrides_work() {
    let mut state = BrainState::new(&compile(RESIDENT));
    let collision = CollisionWorld2d::default();
    let mut rain = WeatherState::CLEAR;
    rain.precipitation = PrecipitationKind::Rain;
    rain.precipitation_rate = 0.8;
    for (tick, hour, weather, action, scores) in [
        (1, 5.0, WeatherState::CLEAR, "home", [0, 1, 21]),
        (2, 6., WeatherState::CLEAR, "market", [0, 21, 1]),
        (3, 12., rain, "shelter", [100, 21, 1]),
        (4, 18., WeatherState::CLEAR, "home", [0, 1, 21]),
    ] {
        let frame = AiFrame {
            tick,
            seed: 5,
            clock: &WorldClock::new(WorldTime::from_hour(3, hour)),
            weather: &weather,
            collision: &collision,
            targets: &[],
            sounds: &[],
            damage: &[],
        };
        let result = state.tick(&frame, &observer(2)).unwrap();
        assert_eq!(result.last_action.as_deref(), Some(action));
        assert_eq!(
            result.scores.iter().map(|s| s.score).collect::<Vec<_>>(),
            scores
        );
        assert!(state.tick(&frame, &observer(2)).is_err());
    }
}
#[test]
fn reactive_sequence_resumes_only_when_authored_and_preserves_typed_game_state() {
    let mut actions = ActionRegistry::default();
    actions
        .register("count", |ctx| {
            let Fact::Number(n) = ctx.board()["visits"] else {
                unreachable!()
            };
            assert!(ctx.set("visits", Fact::Flag(false)).is_err());
            assert!(ctx.set("rain", Fact::Flag(true)).is_err());
            ctx.set("visits", Fact::Number(n + 1)).unwrap();
            Status::Success
        })
        .unwrap();
    actions.register("work", |_| Status::Running).unwrap();
    let collision = CollisionWorld2d::default();
    for resume in [false, true] {
        let data = json!({"root":"s","blackboard":{"visits":0},"nodes":{"s":{"type":"sequence","children":["a","b"],"resume":resume},"a":{"type":"action","action":"count"},"b":{"type":"action","action":"work"}}});
        let brain: Brain = serde_json::from_value(data).unwrap();
        let mut state = BrainState::new(&brain.compile(&actions).unwrap());
        for tick in 1..=2 {
            let f = AiFrame {
                tick,
                seed: 0,
                clock: &WorldClock::default(),
                weather: &WeatherState::CLEAR,
                collision: &collision,
                targets: &[],
                sounds: &[],
                damage: &[],
            };
            state.tick(&f, &observer(1)).unwrap();
        }
        assert_eq!(
            state.board()["visits"],
            Fact::Number(if resume { 1 } else { 2 })
        );
    }
}
#[test]
fn one_hundred_ecs_brains_share_a_fixed_node_and_sensing_budget() {
    let mut app = App::new(AppConfig::default());
    app.add_plugin(AiPlugin);
    let guard = compile(GUARD);
    app.world
        .spawn((SightTarget(101), Transform::from_xy(40., 4.)));
    let ids: Vec<_> = (1..=100)
        .rev()
        .map(|id| {
            app.world.spawn((
                Observer { id, facing: [1, 0] },
                Transform::from_xy(0., 4.),
                BrainState::new(&guard),
            ))
        })
        .collect();
    for _ in 0..12 {
        app.tick_frame_with_dt(std::time::Duration::from_nanos(16_666_667));
        let report = app.resources.get::<BrainDiagnostic>().unwrap();
        assert_eq!(report.decisions, 100);
        assert!(report.nodes <= 800 && report.errors.is_empty());
        let rays: u32 = ids
            .iter()
            .map(|e| {
                u32::from(
                    app.world
                        .get::<&BrainState>(*e)
                        .unwrap()
                        .inspect()
                        .unwrap()
                        .perception
                        .rays,
                )
            })
            .sum();
        assert_eq!(rays, 25, "one staggered vision phase");
    }
}
#[test]
fn invalid_graphs_schedules_and_bindings_fail_before_spawning() {
    let base: Value = serde_json::from_str(GUARD).unwrap();
    for (pointer, val) in [
        ("/nodes/watch/children/0", json!("watch")),
        ("/nodes/visible/when/value", json!("bad type")),
        ("/senses/period", json!(0)),
        ("/nodes/search/action", json!("missing")),
    ] {
        let mut value = base.clone();
        *value.pointer_mut(pointer).unwrap() = val;
        assert!(
            serde_json::from_value::<Brain>(value)
                .unwrap()
                .compile(&actions())
                .is_err()
        );
    }
    let mut b: Brain = serde_json::from_str(RESIDENT).unwrap();
    b.schedule[0].at_minute = 2000;
    assert!(b.validate().is_err());
}
