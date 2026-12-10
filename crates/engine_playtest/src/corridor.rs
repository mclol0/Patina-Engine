//! A reproducible, authored route through a sensor and around a solid wall. Game input drives
//! the stock Physics2dPlugin. Assertions observe the ECS transform and the engine's sensor events.
use crate::{BotError, BotGame, BotReport, BotScript};
use engine_core::{
    App, AppConfig, EventReader, Events, Resources, Stage, Time, Transform, World,
    profiling::{FrameProfiler, FrameReport},
};
use engine_ecs::{
    Entity,
    physics2d::{
        Aabb2d, Character2d, Collider2d, CollisionKind, Physics2dPlugin, SensorEvent2d, SensorPhase,
    },
};
use glam::Vec2;
use serde::Deserialize;
use serde_json::{Value, json};

pub const NAME: &str = "trigger-corridor";
pub const SCRIPT: &str = include_str!("../../../testdata/bots/trigger-corridor.json");

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    #[default]
    Stop,
    Right,
    Down,
    Left,
    Up,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Assertion {
    Position([i32; 2]),
    Entered(u32),
    Exited(u32),
}

#[derive(Default)]
struct Crossings {
    entered: u32,
    exited: u32,
}

fn drive(world: &mut World, resources: &mut Resources) {
    let axis = match resources.get::<Direction>().copied().unwrap_or_default() {
        Direction::Stop => Vec2::ZERO,
        Direction::Right => Vec2::X,
        Direction::Down => Vec2::Y,
        Direction::Left => Vec2::NEG_X,
        Direction::Up => Vec2::NEG_Y,
    };
    for body in world.query_mut::<&mut Character2d>() {
        body.velocity = axis * 20.;
    }
}

fn collider(width: f32, height: f32, kind: CollisionKind) -> Collider2d {
    Collider2d {
        bounds: Aabb2d::new(Vec2::ZERO, Vec2::new(width, height)).expect("positive fixture bounds"),
        kind,
    }
}

pub struct Corridor {
    app: App,
    player: Entity,
}

impl Corridor {
    pub fn new(profile: bool) -> Self {
        let mut app = App::new(AppConfig {
            fixed_hz: 20.,
            worker_threads: Some(1),
            ..Default::default()
        });
        if profile {
            app.insert_resource(FrameProfiler::default());
        }
        app.insert_resource(Direction::Stop)
            .insert_resource(Crossings::default());
        app.add_plugin(Physics2dPlugin).add_event::<Direction>();
        let mut controls = EventReader::<Direction>::default();
        app.add_named_system(
            Stage::FixedPreUpdate,
            "corridor.read_actions",
            move |_, resources| {
                let last = resources
                    .events::<Direction>()
                    .and_then(|e| controls.read(e).last().copied());
                if let Some(direction) = last {
                    resources.insert(direction);
                }
            },
        );
        app.add_named_system(Stage::FixedUpdate, "corridor.walk", drive);
        let mut reader = EventReader::<SensorEvent2d>::default();
        app.add_named_system(
            Stage::Last,
            "corridor.sensor_events",
            move |_, resources| {
                let mut entered = 0;
                let mut exited = 0;
                if let Some(events) = resources.get::<Events<SensorEvent2d>>() {
                    for event in reader.read(events) {
                        match event.phase {
                            SensorPhase::Enter => entered += 1,
                            SensorPhase::Exit => exited += 1,
                        }
                    }
                }
                let counts = resources
                    .get_mut::<Crossings>()
                    .expect("installed sensor counters");
                counts.entered += entered;
                counts.exited += exited;
            },
        );
        let player = app.world.spawn((
            Transform::default(),
            collider(2., 2., CollisionKind::Solid),
            Character2d::default(),
        ));
        app.world.spawn((
            Transform::from_xyz(4., 0., 0.),
            collider(2., 4., CollisionKind::Sensor),
        ));
        app.world.spawn((
            Transform::from_xyz(12., 0., 0.),
            collider(2., 4., CollisionKind::Solid),
        ));
        Self { app, player }
    }

    fn position(&self) -> Vec2 {
        self.app
            .world
            .get::<&Transform>(self.player)
            .expect("fixture player")
            .xy()
    }

    pub fn frames(&self) -> impl Iterator<Item = &FrameReport> {
        self.app
            .resources
            .get::<FrameProfiler>()
            .into_iter()
            .flat_map(|p| p.reports())
    }
}

impl BotGame for Corridor {
    type Input = Direction;
    type Assertion = Assertion;
    fn input(&mut self, input: &Direction) -> Result<(), String> {
        self.app.resources.send_event(*input);
        Ok(())
    }

    fn step(&mut self) -> Result<(), String> {
        let time = self.app.resources.get::<Time>().expect("app clock");
        let expected = time.fixed_tick_count() + 1;
        self.app.tick_frame_with_dt(time.fixed_delta());
        (self
            .app
            .resources
            .get::<Time>()
            .expect("app clock")
            .fixed_tick_count()
            == expected)
            .then_some(())
            .ok_or_else(|| "fixture did not advance by exactly one tick".to_owned())
    }

    fn check(&self, assertion: &Assertion) -> Result<(), String> {
        let counts = self
            .app
            .resources
            .get::<Crossings>()
            .expect("installed sensor counters");
        let valid = match assertion {
            Assertion::Position(pos) => {
                self.position().as_dvec2() == glam::IVec2::from_array(*pos).as_dvec2()
            }
            Assertion::Entered(n) => *n == counts.entered,
            Assertion::Exited(n) => *n == counts.exited,
        };
        valid
            .then_some(())
            .ok_or_else(|| format!("expected {assertion:?}, observed {}", self.snapshot()))
    }

    fn snapshot(&self) -> Value {
        let counts = self
            .app
            .resources
            .get::<Crossings>()
            .expect("installed sensor counters");
        json!({"tick":self.app.resources.get::<Time>().expect("app clock").fixed_tick_count(),
            "position_bits":self.position().to_array().map(f32::to_bits), "entered":counts.entered,"exited":counts.exited})
    }
}

/// Create a fresh world for every run. Returned timings are separate from the deterministic report.
pub fn play(profile: bool) -> Result<(BotReport, Vec<FrameReport>), BotError> {
    let script: BotScript<Direction, Assertion> = serde_json::from_str(SCRIPT)
        .map_err(|e| super::failure("invalid_fixture", 0, e.to_string()))?;
    let mut game = Corridor::new(profile);
    let report = crate::run(&mut game, &script)?;
    Ok((report, game.frames().cloned().collect()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn route_simulates_real_movement_crossings_and_timings_do_not_change_digest() {
        let (plain, empty) = play(false).unwrap();
        let (timed, frames) = play(true).unwrap();
        assert!(empty.is_empty());
        assert_eq!(plain.digest, timed.digest);
        assert_eq!(plain.assertions, 5);
        assert_eq!(frames.len(), 22);
        assert!(
            frames
                .iter()
                .all(|f| f.fixed_steps == 1 && f.systems.iter().any(|s| s.name == "corridor.walk"))
        );
        // SHA-256 of the canonical JSON state, pinned identically in native and WASI CI.
        assert_eq!(
            plain.digest,
            "49bf81df42bcc4ba5ff86836634524308e11be45215eb20d65d584abcadb12ae"
        );
    }
    #[test]
    fn identifies_first_broken_tick_and_rejects_invalid_script_before_stepping() {
        let mut script: BotScript<Direction, Assertion> = serde_json::from_str(SCRIPT).unwrap();
        script.inputs[0].value = Direction::Stop;
        let e = crate::run(&mut Corridor::new(false), &script).unwrap_err();
        assert_eq!((e.code, e.tick), ("assertion_failed", 3));
        script.inputs[1].tick = 0;
        let mut game = Corridor::new(false);
        let e = crate::run(&mut game, &script).unwrap_err();
        assert_eq!(e.code, "invalid_tick");
        assert_eq!(game.snapshot()["tick"], 0);
    }
}
