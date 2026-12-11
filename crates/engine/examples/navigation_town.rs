//! A 2D town with a weighted road, mud, a switchable gate and a directed ladder crossing.
//! The orange walker's A* route is drawn in amber. Other walkers use the shared goal field.
//! D toggles the gate, F toggles flow arrows, P toggles the route, R restarts the walkers.
use engine::{
    ecs::{
        Entity,
        physics2d::{
            Aabb2d, Character2d, Collider2d, CollisionKind, CollisionTiles, TileCollider2d,
        },
    },
    glam::{IVec2, UVec2, Vec2},
    nav::{
        Cell, FlowField, FlowStatus, NavGrid, NavQuery, Path, Search, SearchStatus, Traversal,
        agent::{NavAgent, NavAgentPlugin, NavSeparation, NavSpace, NavStatus},
    },
    prelude::*,
    render::{Camera2d, RenderPlugin, Sprite},
    scene_sdk::{SceneDocument, navigation::SceneNav},
};
use std::sync::Arc;
#[path = "common/pixel_glyphs.rs"]
mod pixel_glyphs;
#[path = "navigation_town/view.rs"]
mod view;

const TILE: i32 = 16;
const HEADER: i32 = 28;
const CELLS: [i32; 2] = [24, 13];
const UI_SIZE: UVec2 = UVec2::new(384, 268);
const GATE: Cell = Cell::new(15, 3);
const START: Cell = Cell::new(2, 10);
const GOAL: Cell = Cell::new(21, 3);
const MAP: &str = include_str!("../../../testdata/navigation/town.txt");
const BUDGET: u32 = 32;

struct Layout {
    rows: Vec<&'static [u8]>,
}
impl Layout {
    fn new() -> Self {
        let rows: Vec<_> = MAP.lines().map(str::as_bytes).collect();
        assert_eq!(rows.len(), 13);
        assert!(rows.iter().all(|r| r.len() == 24));
        Self { rows }
    }
    fn tile(&self, c: Cell) -> u8 {
        self.rows[usize::try_from(c.0[1]).unwrap()][usize::try_from(c.0[0]).unwrap()]
    }
    fn scene(&self) -> SceneDocument {
        let mut doc = SceneDocument::new_template("Towpath crossing", 16);
        for y in 0..CELLS[1] {
            for x in 0..CELLS[0] {
                let tile = self.tile(Cell::new(x, y));
                let cell = IVec2::new(x, y);
                let terrain = match tile {
                    b'=' | b'L' | b'S' | b'E' | b'D' => 1,
                    b'm' => 3,
                    _ => 2,
                };
                doc.layer_mut("Ground").unwrap().set_tile(cell, terrain);
                if matches!(tile, b'#' | b'H') {
                    doc.layer_mut("Collision").unwrap().set_tile(cell, 1);
                }
            }
        }
        doc.properties.insert("navigation".into(),serde_json::json!({
            "min":[0,0],"max":[23,12],
            "layers":[{"name":"Collision","solid":[1]},{"name":"Ground","terrain":{"1":1,"2":2,"3":3}}],
            "links":[{"id":"ladder.up","from":[6,9],"to":[6,3],"cost":50},
                     {"id":"ladder.down","from":[6,3],"to":[6,9],"cost":50}],
            "traversal":{"costs":{"1":1,"2":3,"3":8}}
        }));
        doc
    }
}

#[derive(Clone, Copy)]
struct Options {
    closed: bool,
    flow: bool,
    path: bool,
}
struct Walker {
    origin: Cell,
}
struct Town {
    layout: Layout,
    options: Options,
    requested_closed: bool,
    reset: bool,
    dirty: bool,
    backdrop: Handle<ImageAsset>,
    leader: Entity,
    door: Entity,
    traversal: Traversal,
    search: Option<Search>,
    path: Option<Path>,
    flow: FlowField,
    flow_ready: bool,
}

fn space() -> NavSpace {
    NavSpace::new(Vec2::new(0., 28.), 16).unwrap()
}
fn solid(min: Vec2, max: Vec2) -> Collider2d {
    Collider2d {
        bounds: Aabb2d::new(min, max).unwrap(),
        kind: CollisionKind::Solid,
    }
}
fn at(cell: Cell) -> Transform {
    let p = space().center(cell);
    Transform::from_xy(p.x, p.y)
}

fn setup(world: &mut World, res: &mut Resources) {
    let layout = Layout::new();
    let source =
        SceneNav::from_document(&layout.scene()).expect("valid authored town layers and links");
    let grid = source.build().expect("bounded town grid");
    let traversal = source.traversal().clone();
    let flow = FlowField::new(&grid, GOAL, traversal.clone());
    let options = Options {
        closed: false,
        flow: true,
        path: true,
    };
    let assets = res.get_mut::<AssetServer>().expect("asset plugin");
    let backdrop = assets.insert(view::background(&layout, None, None, options));
    world.spawn((
        Sprite::new(backdrop.clone()),
        Transform::from_xy(0., 0.),
        RenderLayer::GROUND,
    ));
    world.spawn((Camera2d::new(UI_SIZE.as_vec2() * 0.5),));
    let mut field = CollisionTiles::new(Vec2::new(0., 28.), 16).unwrap();
    for y in 0..CELLS[1] {
        for x in 0..CELLS[0] {
            // H is the climbable shaft. It blocks ordinary search and permits the authored link.
            if layout.tile(Cell::new(x, y)) == b'#' {
                field.set(IVec2::new(x, y), Some(CollisionKind::Solid));
            }
        }
    }
    world.spawn((TileCollider2d(Arc::new(field)),));
    let door = world.spawn((at(GATE),));
    let spawn = |world: &mut World, assets: &mut AssetServer, cell, shirt, speed| {
        let image = assets.insert(view::walker(shirt));
        world.spawn((
            at(cell),
            Sprite::new(image).with_pivot(Vec2::new(4., 8.)),
            Walker { origin: cell },
            NavAgent::new(speed).unwrap(),
            NavSeparation(8),
            Character2d::default(),
            solid(Vec2::splat(-2.), Vec2::splat(2.)),
        ))
    };
    let leader = spawn(world, assets, START, [242, 137, 66], 44);
    for (pos, shirt) in [
        (Cell::new(1, 11), [111, 193, 186]),
        (Cell::new(3, 11), [163, 155, 204]),
        (Cell::new(3, 7), [158, 190, 123]),
    ] {
        spawn(world, assets, pos, shirt, 36);
    }
    // The opt-in measured scenario uses the same navigation and collision components as the leader.
    #[cfg(feature = "profiling")]
    {
        let mut walkers = 0;
        for (y, row) in layout.rows.iter().enumerate() {
            for (x, tile) in row.iter().enumerate() {
                if walkers < 196 && matches!(*tile, b'.' | b'=' | b'm' | b' ') {
                    spawn(
                        world,
                        assets,
                        Cell::new(x as i32, y as i32),
                        [112, 177, 160],
                        36,
                    );
                    walkers += 1;
                }
            }
        }
    }
    res.insert(grid);
    res.insert(space());
    res.insert(Town {
        layout,
        options,
        requested_closed: false,
        reset: false,
        dirty: false,
        backdrop,
        leader,
        door,
        path: None,
        search: None,
        flow,
        flow_ready: false,
        traversal,
    });
}

fn keyboard(_: &mut World, res: &mut Resources) {
    let input = res.get::<InputState>().expect("input plugin");
    let (door, flow, path, reset) = (
        input.key_just_pressed(KeyCode::KeyD),
        input.key_just_pressed(KeyCode::KeyF),
        input.key_just_pressed(KeyCode::KeyP),
        input.key_just_pressed(KeyCode::KeyR),
    );
    let town = res.get_mut::<Town>().expect("town startup");
    if door {
        town.requested_closed = !town.requested_closed;
    }
    if flow {
        town.options.flow = !town.options.flow;
        town.dirty = true;
    }
    if path {
        town.options.path = !town.options.path;
        town.dirty = true;
    }
    town.reset |= reset;
}

fn drive(world: &mut World, res: &mut Resources) {
    let mut town = res.remove::<Town>().expect("town startup");
    let grid = res.get_mut::<NavGrid>().expect("navigation grid");
    if town.requested_closed != town.options.closed {
        let center = space().center(GATE);
        let occupied = world
            .query::<(&Walker, &Transform)>()
            .iter()
            .any(|(_, t)| (t.xy() - center).abs().max_element() < 10.);
        if !town.requested_closed || !occupied {
            town.options.closed = town.requested_closed;
            if town.options.closed {
                world
                    .insert_one(town.door, solid(Vec2::splat(-8.), Vec2::splat(8.)))
                    .unwrap();
            } else {
                world.remove_one::<Collider2d>(town.door).unwrap();
            }
            grid.set_blocked(GATE, town.options.closed);
            town.flow_ready = false;
            town.path = None;
            town.search = None;
            town.dirty = true;
        }
    }
    let ready = matches!(town.flow.advance(grid, BUDGET), FlowStatus::Complete);
    if ready != town.flow_ready {
        town.flow_ready = ready;
        town.dirty = true;
    }
    for (id, walker, tf, agent) in
        world.query_mut::<(Entity, &Walker, &mut Transform, &mut NavAgent)>()
    {
        let cell = space().cell(tf.xy()).expect("town position");
        let finished = agent.status() == NavStatus::Arrived && cell == GOAL;
        if town.reset || finished {
            *tf = at(walker.origin);
            agent.stop();
            if id == town.leader {
                town.search = None;
                town.path = None;
                town.dirty = true;
            }
            continue;
        }
        if let Some((link, _)) = agent.pending_link()
            && matches!(link, "ladder.up" | "ladder.down")
        {
            let id = link.to_owned();
            agent.authorize_link(&id);
        }
        if !matches!(
            agent.status(),
            NavStatus::Arrived | NavStatus::Idle | NavStatus::NeedsPath
        ) {
            continue;
        }
        if id == town.leader {
            let search = town.search.get_or_insert_with(|| {
                Search::new(
                    grid,
                    NavQuery {
                        start: cell,
                        goal: GOAL,
                        traversal: town.traversal.clone(),
                    },
                )
            });
            if let SearchStatus::Found(path) = search.advance(grid, BUDGET) {
                agent.follow(path.clone());
                town.path = Some(path);
                town.search = None;
                town.dirty = true;
            }
        } else if ready && let Some(edge) = town.flow.next(cell) {
            agent.follow_edge(edge, grid.revision());
        }
    }
    town.reset = false;
    if town.dirty {
        let image = view::background(
            &town.layout,
            town.flow_ready.then_some(&town.flow),
            town.path.as_ref(),
            town.options,
        );
        *res.get_mut::<AssetServer>()
            .unwrap()
            .get_mut(&town.backdrop)
            .unwrap() = image;
        town.dirty = false;
    }
    res.insert(town);
}

#[cfg(feature = "profiling")]
#[path = "common/frame_budget.rs"]
mod frame_budget;
fn main() {
    let mut app = App::new(AppConfig {
        title: "Towpath crossing • Patina navigation".into(),
        fixed_hz: 30.,
        viewport: ViewportConfig {
            internal_size: UI_SIZE,
            scaling_mode: ScalingMode::Letterbox,
            ..Default::default()
        },
        ..Default::default()
    });
    app.add_plugin(PlatformPlugin {
        window: WindowConfig {
            initial_size: UI_SIZE * 3,
            ..Default::default()
        },
    })
    .add_plugin(AssetPlugin::default())
    .add_plugin(InputPlugin)
    .add_plugin(RenderPlugin::default())
    .add_plugin(NavAgentPlugin)
    .add_system(Stage::Startup, setup)
    .add_system(Stage::PreUpdate, keyboard)
    .add_named_system(Stage::FixedPreUpdate, "towpath.route", drive);
    #[cfg(feature = "profiling")]
    frame_budget::install(&mut app, "navigation_town", &["towpath.route"]);
    app.run();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn authored_route_climbs_the_ladder_prefers_the_road_and_detours_around_a_closed_gate() {
        let source = SceneNav::from_document(&Layout::new().scene()).unwrap();
        let mut grid = source.build().unwrap();
        let query = NavQuery {
            start: START,
            goal: GOAL,
            traversal: source.traversal().clone(),
        };
        let route = |grid: &NavGrid| {
            let mut search = Search::new(grid, query.clone());
            loop {
                match search.advance(grid, BUDGET) {
                    SearchStatus::Pending => {}
                    SearchStatus::Found(path) => break path,
                    SearchStatus::NoPath => panic!("town must connect"),
                }
            }
        };
        let open = route(&grid);
        assert!(
            open.steps
                .iter()
                .any(|s| s.link.as_deref() == Some("ladder.up"))
        );
        assert!(open.steps.iter().any(|s| s.cell == GATE));
        assert!(
            open.steps
                .iter()
                .all(|s| grid.tile(s.cell).unwrap().terrain != 3)
        );
        grid.set_blocked(GATE, true);
        let closed = route(&grid);
        assert!(closed.steps.iter().all(|s| s.cell != GATE));
        assert!(closed.cost > open.cost);
    }
}
