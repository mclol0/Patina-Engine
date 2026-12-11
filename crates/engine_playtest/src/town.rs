//! Drive the original Navigation Town map, ladder, gate and kinematic character headlessly.
use crate::{BotError, BotGame, BotReport, BotScript, FrameReport};
use engine_core::{
    App, AppConfig, Entity, Resources, Stage, Time, Transform, World, profiling::FrameProfiler,
};
use engine_ecs::physics2d::{Character2d, Collider2d};
use engine_nav::{
    Cell, NavGrid, NavQuery, Search, SearchStatus, Traversal,
    agent::{NavAgent, NavAgentPlugin, NavStatus},
};
use engine_scene::navigation::SceneNav;
use glam::Vec2;
use serde::Deserialize;
use serde_json::{Value, json};

#[path = "../../engine/examples/navigation_town/simulation.rs"]
mod simulation;
use simulation::{
    BUDGET, GATE, GOAL, Layout, START, at, authorize_ladder, set_gate, solid, space, spawn_walls,
};

pub const NAME: &str = "town-gate";
pub const CLOSED: &str = "town-gate-closed";
const SCRIPT: &str = include_str!("../../../testdata/bots/town-gate.json");

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Input {
    Destination([i32; 2]),
    GateClosed(bool),
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Assertion {
    At([i32; 2]),
    Climbed(bool),
    CrossedGate(bool),
}

struct Route {
    player: Entity,
    goal: Option<Cell>,
    traversal: Traversal,
    search: Option<Search>,
    climbed: bool,
    crossed: bool,
}

fn follow(world: &mut World, res: &mut Resources) {
    let mut route = res.remove::<Route>().expect("installed towpath route");
    if let Some(goal) = route.goal {
        let pos = world.get::<&Transform>(route.player).unwrap().xy();
        let mut agent = world.get::<&mut NavAgent>(route.player).unwrap();
        route.climbed |= authorize_ladder(&mut agent);
        if matches!(
            agent.status(),
            NavStatus::NeedsPath | NavStatus::Idle | NavStatus::Arrived
        ) && pos != space().center(goal)
        {
            let grid = res.get::<NavGrid>().unwrap();
            let search = route.search.get_or_insert_with(|| {
                Search::new(
                    grid,
                    NavQuery {
                        start: space().cell(pos).expect("bounded towpath"),
                        goal,
                        traversal: route.traversal.clone(),
                    },
                )
            });
            if let SearchStatus::Found(path) = search.advance(grid, BUDGET) {
                agent.follow(path);
                route.search = None;
            }
        }
    }
    res.insert(route);
}

struct TownGate {
    app: App,
    door: Entity,
    /// A broken gate controller ignores its normal open input. Routing and collision still
    /// query the same physical door as the windowed town.
    jammed: bool,
}

impl TownGate {
    fn new(profile: bool, jammed: bool) -> Result<Self, String> {
        let layout = Layout::new();
        let scene = SceneNav::from_document(&layout.scene())?;
        let mut grid = scene.build()?;
        let mut app = App::new(AppConfig {
            fixed_hz: 20.,
            worker_threads: Some(1),
            ..Default::default()
        });
        spawn_walls(&mut app.world, &layout);
        let door = app.world.spawn((at(GATE),));
        set_gate(&mut app.world, &mut grid, door, true);
        let player = app.world.spawn((
            at(START),
            NavAgent::new(44).unwrap(),
            Character2d::default(),
            solid(Vec2::splat(-2.), Vec2::splat(2.)),
        ));
        app.insert_resource(grid)
            .insert_resource(space())
            .insert_resource(Route {
                player,
                goal: None,
                traversal: scene.traversal().clone(),
                search: None,
                climbed: false,
                crossed: false,
            });
        if profile {
            app.insert_resource(FrameProfiler::default());
        }
        app.add_plugin(NavAgentPlugin).add_named_system(
            Stage::FixedPreUpdate,
            "towpath.route",
            follow,
        );
        Ok(Self { app, door, jammed })
    }

    fn position(&self) -> Vec2 {
        let route = self.app.resources.get::<Route>().unwrap();
        self.app.world.get::<&Transform>(route.player).unwrap().xy()
    }
}
impl BotGame for TownGate {
    type Input = Input;
    type Assertion = Assertion;

    fn input(&mut self, input: &Input) -> Result<(), String> {
        match input {
            Input::GateClosed(closed) => {
                if *closed || !self.jammed {
                    set_gate(
                        &mut self.app.world,
                        self.app.resources.get_mut::<NavGrid>().unwrap(),
                        self.door,
                        *closed,
                    );
                }
            }
            Input::Destination(cell) => {
                let route = self.app.resources.get_mut::<Route>().unwrap();
                route.goal = Some(Cell(*cell));
                route.search = None;
                self.app
                    .world
                    .get::<&mut NavAgent>(route.player)
                    .unwrap()
                    .stop();
            }
        }
        Ok(())
    }
    fn step(&mut self) -> Result<(), String> {
        let time = self.app.resources.get::<Time>().unwrap();
        let expected = time.fixed_tick_count() + 1;
        self.app.tick_frame_with_dt(time.fixed_delta());
        if self.app.resources.get::<Time>().unwrap().fixed_tick_count() != expected {
            return Err("town did not advance one fixed tick".into());
        }
        if space().cell(self.position()) == Some(GATE) {
            self.app.resources.get_mut::<Route>().unwrap().crossed = true;
        }
        Ok(())
    }
    fn check(&self, a: &Assertion) -> Result<(), String> {
        let route = self.app.resources.get::<Route>().unwrap();
        let valid = match a {
            Assertion::At(c) => self.position() == space().center(Cell(*c)),
            Assertion::Climbed(v) => route.climbed == *v,
            Assertion::CrossedGate(v) => route.crossed == *v,
        };
        valid.then_some(()).ok_or_else(|| format!(
            "Expected {a:?}. Observed {}. Inspect the gate controller and collider at [15,3] before replanning the crossing.",
            self.snapshot()
        ))
    }
    fn snapshot(&self) -> Value {
        let route = self.app.resources.get::<Route>().unwrap();
        let p = self.position();
        json!({
            "cell": space().cell(p).map(|c| c.0),
            "position_bits": p.to_array().map(f32::to_bits),
            "goal": route.goal.map(|c| c.0),
            "exit_cell": GOAL.0,
            "gate_cell": GATE.0,
            "gate_solid": self.app.world.get::<&Collider2d>(self.door).is_ok(),
            "gate_blocked": self.app.resources.get::<NavGrid>().unwrap().blocked(GATE),
            "climbed": route.climbed,
            "crossed_gate": route.crossed,
            "tick": self.app.resources.get::<Time>().unwrap().fixed_tick_count(),
        })
    }
}

pub fn play(profile: bool, jammed: bool) -> Result<(BotReport, Vec<FrameReport>), BotError> {
    let script: BotScript<Input, Assertion> = serde_json::from_str(SCRIPT)
        .map_err(|e| crate::failure("invalid_fixture", 0, e.to_string()))?;
    let mut game =
        TownGate::new(profile, jammed).map_err(|e| crate::failure("invalid_fixture", 0, e))?;
    let report = crate::run(&mut game, &script)?;
    let frames = game
        .app
        .resources
        .get::<FrameProfiler>()
        .map(|p| p.reports().iter().cloned().collect())
        .unwrap_or_default();
    Ok((report, frames))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn town_gate_climb_door_and_destination_have_a_stable_digest() {
        let (plain, _) = play(false, false).unwrap();
        let (profile, frames) = play(true, false).unwrap();
        assert_eq!(plain.digest, profile.digest);
        assert_eq!(plain.state["cell"], json!(GOAL.0));
        assert!(
            frames
                .iter()
                .any(|f| f.systems.iter().any(|s| s.name == "navigation.follow"))
        );
        assert_eq!(
            plain.digest,
            "d51ca8ef4c335bd0c0c427de4c9614c3305de767900cada5a3a06206d3d42d02"
        );
    }
    #[test]
    fn jammed_town_gate_identifies_the_first_failed_crossing() {
        let error = play(false, true).unwrap_err();
        assert_eq!((error.code, error.tick), ("assertion_failed", 278));
        assert!(error.message.contains("\"gate_solid\":true") && error.message.contains("[15,3]"));
    }
}
