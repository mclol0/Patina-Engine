//! Replayable 2D sample shared by the town window and its headless inspector.
//! Coordinates use logical world pixels, the simulation runs at 30 Hz.
use crate::{
    ActionRegistry, AgentSenses, AiFrame, Brain, BrainState, InspectorFrame, Status, Target,
};
use engine_core::{
    Atmosphere, PrecipitationKind, WeatherFront, WeatherState, WorldClock, WorldTime,
};
use engine_ecs::physics2d::{Aabb2d, CollisionKind, CollisionTiles, CollisionWorld2d};
use engine_nav::{Bounds, Cell, FlowField, FlowStatus, NavGrid, Tile, Traversal};
use glam::{IVec2, Vec2};
use std::num::NonZeroU32;

pub const GUARD: u64 = 1;
pub const RESIDENT: u64 = 2;
pub const COURIER: u64 = 3;
pub const TILE_SIZE: i32 = 16;
pub const WIDTH: i32 = 19;
pub const HEIGHT: i32 = 12;
pub const MAP: &str = include_str!("../../../testdata/brains/town.txt");
const GUARD_BRAIN: &str = include_str!("../../../testdata/brains/guard.brain.json");
const RESIDENT_BRAIN: &str = include_str!("../../../testdata/brains/resident.brain.json");
const HOME: Cell = Cell::new(2, 4);
const MARKET: Cell = Cell::new(16, 4);
const SHELTER: Cell = Cell::new(4, 8);
const PATROL: [Cell; 2] = [Cell::new(4, 7), Cell::new(15, 7)];
const DELIVERY: [Cell; 4] = [
    Cell::new(15, 7),
    Cell::new(15, 4),
    Cell::new(9, 4),
    Cell::new(9, 7),
];

fn centre(cell: Cell) -> IVec2 {
    IVec2::from_array(cell.0) * TILE_SIZE + IVec2::splat(TILE_SIZE / 2)
}

struct Walker {
    pixel: IVec2,
    facing: [i8; 2],
    waypoint: IVec2,
    requested_goal: Option<Cell>,
    field: Option<(Cell, FlowField)>,
}
impl Walker {
    fn new(cell: Cell) -> Self {
        let pixel = centre(cell);
        Self {
            pixel,
            facing: [1, 0],
            waypoint: pixel,
            requested_goal: None,
            field: None,
        }
    }

    fn target(&self, id: u64) -> Target {
        Target {
            id,
            pixel: Cell(self.pixel.to_array()),
            owner: None,
        }
    }

    fn walk(&mut self, goal: Cell, grid: &NavGrid, collision: &CollisionWorld2d, speed: i32) {
        if self.pixel == self.waypoint {
            if self.field.as_ref().is_none_or(|(old, _)| *old != goal) {
                self.field = Some((goal, FlowField::new(grid, goal, Traversal::default())));
            }
            let field = &mut self.field.as_mut().expect("installed flow").1;
            if field.advance(grid, 64) == FlowStatus::Pending {
                return;
            }
            let at = Cell((self.pixel / TILE_SIZE).to_array());
            if let Some(edge) = field.next(at) {
                self.waypoint = centre(edge.to);
            }
        }
        let delta = self.waypoint - self.pixel;
        if delta == IVec2::ZERO {
            return;
        }
        let motion = delta.clamp(IVec2::splat(-speed), IVec2::splat(speed));
        let p = self.pixel.as_vec2();
        let area = Aabb2d::new(p - Vec2::splat(3.), p + Vec2::splat(3.)).unwrap();
        self.pixel += collision
            .move_and_slide(area, motion.as_vec2(), None)
            .applied
            .as_ivec2();
        self.facing = motion.signum().to_array().map(|v| v as i8);
    }
}

fn parse(text: &str) -> Result<Brain, String> {
    serde_json::from_str(text).map_err(|e| e.to_string())
}

fn compile(actor: u64, brain: Brain) -> Result<BrainState, String> {
    let names = match actor {
        GUARD => ["idle", "patrol", "chase", "search"],
        RESIDENT => ["idle", "home", "market", "shelter"],
        _ => return Err("unknown town NPC".into()),
    };
    let mut actions = ActionRegistry::default();
    for name in names {
        actions.register(name, |_| Status::Running)?;
    }
    Ok(BrainState::new(&brain.compile(&actions)?))
}

/// Town scene and fixed-step decisions. Input to this sample is the authored timeline.
/// Each NPC and the courier traverse the same collision field used by vision.
pub struct TownDay {
    tick: u64,
    clock: WorldClock,
    atmosphere: Atmosphere,
    collision: CollisionWorld2d,
    grid: NavGrid,
    guard: Walker,
    resident: Walker,
    courier: Walker,
    patrol_index: usize,
    delivery_index: usize,
    guard_state: BrainState,
    resident_state: BrainState,
}

impl TownDay {
    pub fn new() -> Result<Self, String> {
        let mut tiles = CollisionTiles::new(Vec2::ZERO, TILE_SIZE as u32).unwrap();
        let mut grid = NavGrid::new(
            Bounds::new(Cell::new(0, 0), Cell::new(WIDTH - 1, HEIGHT - 1)).unwrap(),
            Tile::default(),
        );
        for (y, row) in MAP.lines().enumerate() {
            for (x, tile) in row.bytes().enumerate() {
                if matches!(tile, b'H' | b'W' | b'M' | b'S') {
                    let cell = IVec2::new(x as i32, y as i32);
                    tiles.set(cell, Some(CollisionKind::Solid));
                    grid.set_tile(
                        Cell(cell.to_array()),
                        Tile {
                            solid: true,
                            terrain: 0,
                        },
                    );
                }
            }
        }
        let mut collision = CollisionWorld2d::default();
        collision.tiles.insert(0, tiles);
        let mut rain = WeatherState::CLEAR;
        rain.precipitation = PrecipitationKind::Rain;
        rain.precipitation_rate = 0.8;
        rain.cloud_cover = 0.9;
        let front = |weather, ticks| WeatherFront {
            weather,
            hold_ticks: NonZeroU32::new(ticks).unwrap(),
            blend_ticks: 0,
        };
        Ok(Self {
            tick: 0,
            clock: WorldClock::new(WorldTime::from_hour(0, 15.)).with_day_length_secs(120.),
            atmosphere: Atmosphere::new(vec![
                front(WeatherState::CLEAR, 210),
                front(rain, 240),
                front(WeatherState::CLEAR, 450),
            ]),
            collision,
            grid,
            guard: Walker::new(PATROL[0]),
            resident: Walker::new(HOME),
            courier: Walker::new(Cell::new(9, 4)),
            patrol_index: 1,
            delivery_index: 3,
            guard_state: compile(GUARD, parse(GUARD_BRAIN)?)?,
            resident_state: compile(RESIDENT, parse(RESIDENT_BRAIN)?)?,
        })
    }

    /// Start at tick zero with the supplied authored definition for one of the two roles.
    /// Compiling against that role's actual movement handlers catches unsupported actions up front.
    pub fn with_brain(actor: u64, brain: Brain) -> Result<Self, String> {
        let state = compile(actor, brain)?;
        let mut town = Self::new()?;
        match actor {
            GUARD => town.guard_state = state,
            RESIDENT => town.resident_state = state,
            _ => unreachable!("compile validated role"),
        }
        Ok(town)
    }

    pub fn tick(&self) -> u64 {
        self.tick
    }
    pub fn minute(&self) -> u16 {
        (self.clock.seconds_of_day() / 60.) as u16
    }
    pub fn raining(&self) -> bool {
        self.atmosphere.weather().precipitation == PrecipitationKind::Rain
    }
    pub fn pixel(&self, id: u64) -> Option<Cell> {
        let walker = match id {
            GUARD => &self.guard,
            RESIDENT => &self.resident,
            COURIER => &self.courier,
            _ => return None,
        };
        Some(Cell(walker.pixel.to_array()))
    }
    /// Current requested destination in logical pixels. Idle actors have no destination.
    pub fn movement_destination(&self, id: u64) -> Option<Cell> {
        let walker = match id {
            GUARD => &self.guard,
            RESIDENT => &self.resident,
            _ => return None,
        };
        walker.requested_goal.map(|g| Cell(centre(g).to_array()))
    }
    pub fn brain_state(&self, id: u64) -> Option<&BrainState> {
        match id {
            GUARD => Some(&self.guard_state),
            RESIDENT => Some(&self.resident_state),
            _ => None,
        }
    }
    pub fn inspect(&self, id: u64) -> Option<InspectorFrame> {
        self.brain_state(id)?.inspect()
    }

    pub fn step(&mut self) -> Result<(), String> {
        self.tick += 1;
        self.clock.advance(1. / 30.);
        let weather = self.atmosphere.advance();
        let target = self.courier.target(COURIER);
        let frame = AiFrame {
            tick: self.tick,
            seed: 37,
            clock: &self.clock,
            weather: &weather,
            collision: &self.collision,
            targets: std::slice::from_ref(&target),
            sounds: &[],
            damage: &[],
        };
        let guard = self.guard_state.tick(
            &frame,
            &AgentSenses {
                body: self.guard.target(GUARD),
                facing: self.guard.facing,
            },
        )?;
        let guard_moving = !matches!(guard.last_action.as_deref(), None | Some("idle"));
        let guard_goal = match guard.last_action.as_deref() {
            Some("patrol") => {
                if self.guard.pixel == centre(PATROL[self.patrol_index]) {
                    self.patrol_index ^= 1;
                }
                PATROL[self.patrol_index]
            }
            Some("chase" | "search") => {
                let Some(crate::Fact::Point(pixel)) = self.guard_state.board().get("last_seen")
                else {
                    return Err("guard requires a last sighting".into());
                };
                Cell(pixel.0.map(|p| p / TILE_SIZE))
            }
            None | Some("idle") => Cell((self.guard.pixel / TILE_SIZE).to_array()),
            _ => return Err("unbound guard movement".into()),
        };
        let resident = self.resident_state.tick(
            &frame,
            &AgentSenses {
                body: self.resident.target(RESIDENT),
                facing: self.resident.facing,
            },
        )?;
        let resident_moving = !matches!(resident.last_action.as_deref(), None | Some("idle"));
        let resident_goal = match resident.last_action.as_deref() {
            Some("market") => MARKET,
            Some("home") => HOME,
            Some("shelter") => SHELTER,
            None | Some("idle") => Cell((self.resident.pixel / TILE_SIZE).to_array()),
            _ => return Err("unbound resident movement".into()),
        };
        if self.courier.pixel == centre(DELIVERY[self.delivery_index]) {
            self.delivery_index = (self.delivery_index + 1) % DELIVERY.len();
        }
        self.guard.requested_goal = guard_moving.then_some(guard_goal);
        self.resident.requested_goal = resident_moving.then_some(resident_goal);
        if guard_moving {
            self.guard.walk(guard_goal, &self.grid, &self.collision, 1);
        }
        if resident_moving {
            self.resident
                .walk(resident_goal, &self.grid, &self.collision, 2);
        }
        self.courier.walk(
            DELIVERY[self.delivery_index],
            &self.grid,
            &self.collision,
            2,
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn a_day_crosses_guard_states_and_resident_destinations_with_solid_buildings() {
        let mut town = TownDay::new().unwrap();
        let mut previous = [String::new(), String::new()];
        let mut reached = BTreeSet::new();
        let mut events = Vec::new();
        let mut snapshots = Vec::new();
        assert_eq!(MAP.lines().count(), HEIGHT as usize);
        assert!(MAP.lines().all(|s| s.len() == WIDTH as usize));
        for tick in 1..=1500 {
            town.step().unwrap();
            for (i, actor) in [GUARD, RESIDENT].into_iter().enumerate() {
                let frame = town.inspect(actor).unwrap();
                let action = frame.recent.last().unwrap().last_action.as_ref().unwrap();
                if previous[i] != *action {
                    events.push((tick, actor, action.clone()));
                    previous[i] = action.clone();
                }
                let pos = IVec2::from_array(town.pixel(actor).unwrap().0).as_vec2();
                let bounds = Aabb2d::new(pos - Vec2::splat(3.), pos + Vec2::splat(3.)).unwrap();
                assert!(
                    town.collision
                        .overlap(bounds, Some(CollisionKind::Solid))
                        .is_empty()
                );
            }
            if tick % 30 == 0 || [26, 90, 111, 210, 450].contains(&tick) {
                snapshots.push(serde_json::json!({
                    "tick": tick, "minute": town.minute(), "raining": town.raining(),
                    "positions": [town.pixel(GUARD),town.pixel(RESIDENT),town.pixel(COURIER)],
                    "guard": town.inspect(GUARD), "resident":town.inspect(RESIDENT),
                }));
            }
            for (goal, name) in [(HOME, "home"), (MARKET, "market"), (SHELTER, "shelter")] {
                if town.resident.pixel == centre(goal) && previous[1] == name {
                    reached.insert(name);
                }
            }
        }
        assert_eq!(reached, BTreeSet::from(["market", "shelter", "home"]));
        for action in ["patrol", "chase", "search"] {
            assert!(
                events
                    .iter()
                    .any(|(_, id, name)| *id == GUARD && name == action)
            );
        }
        assert_eq!(
            &events[..5],
            &[
                (1, GUARD, "patrol".into()),
                (1, RESIDENT, "market".into()),
                (26, GUARD, "chase".into()),
                (90, GUARD, "search".into()),
                (111, GUARD, "patrol".into()),
            ]
        );
        let digest = engine_core::digest::canonical_digest(serde_json::json!(snapshots)).unwrap();
        assert_eq!(
            digest,
            "6aa957574080207cb6d6fc901719f3a0e7db34f7f41ff34d4355018b0da2de03"
        );
        println!(
            "1500 town ticks, {} decisions changed, replay {digest}",
            events.len()
        );
    }

    #[test]
    fn authored_role_uses_existing_game_bindings() {
        let mut brain = parse(RESIDENT_BRAIN).unwrap();
        brain.nodes.clear();
        brain.root = "stay".into();
        brain.nodes.insert(
            "stay".into(),
            crate::Node::Action {
                action: "home".into(),
            },
        );
        assert!(TownDay::with_brain(GUARD, brain.clone()).is_err());
        let mut town = TownDay::with_brain(RESIDENT, brain).unwrap();
        for _ in 0..60 {
            town.step().unwrap();
        }
        assert_eq!(town.pixel(RESIDENT), Some(Cell(centre(HOME).to_array())));
        let frame = town.inspect(RESIDENT).unwrap();
        assert_eq!(frame.recent.last().unwrap().node, "stay");
        assert_eq!(
            frame.recent.last().unwrap().last_action.as_deref(),
            Some("home")
        );
    }
}
