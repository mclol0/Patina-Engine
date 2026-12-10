#![cfg(feature = "agents")]
use engine_core::{App, AppConfig, Stage, Transform, digest::sha256_hex};
use engine_ecs::{
    Entity,
    physics2d::{Aabb2d, Character2d, Collider2d, CollisionKind},
};
use engine_nav::{
    Bounds, Cell, FlowField, FlowStatus, Link, NavGrid, NavQuery, Path, Search, SearchStatus, Tile,
    Waypoint,
    agent::{NavAgent, NavAgentPlugin, NavSeparation, NavSpace, NavStatus},
};
use glam::Vec2;
use std::time::{Duration, Instant};

fn make_app(size: Cell) -> App {
    let mut app = App::new(AppConfig {
        fixed_hz: 20.,
        worker_threads: Some(1),
        ..Default::default()
    });
    app.insert_resource(NavGrid::new(
        Bounds::new(Cell::new(0, 0), size).unwrap(),
        Tile::default(),
    ));
    app.insert_resource(NavSpace::new(Vec2::ZERO, 10).unwrap());
    app.add_plugin(NavAgentPlugin);
    app
}
fn actor(app: &mut App, cell: Cell, speed: u16) -> Entity {
    let pos = app.resources.get::<NavSpace>().unwrap().center(cell);
    app.world.spawn((
        Transform::from_xy(pos.x, pos.y),
        NavAgent::new(speed).unwrap(),
        Character2d::default(),
        Collider2d {
            bounds: Aabb2d::new(Vec2::splat(-1.), Vec2::splat(1.)).unwrap(),
            kind: CollisionKind::Solid,
        },
    ))
}
fn tick(app: &mut App) {
    app.tick_frame_with_dt(Duration::from_millis(50));
}
fn state(app: &App, id: Entity) -> (Vec2, NavStatus) {
    (
        app.world.get::<&Transform>(id).unwrap().xy(),
        app.world.get::<&NavAgent>(id).unwrap().status(),
    )
}
fn route(app: &App, a: Cell, b: Cell) -> Path {
    let grid = app.resources.get::<NavGrid>().unwrap();
    let mut search = Search::new(
        grid,
        NavQuery {
            start: a,
            goal: b,
            traversal: Default::default(),
        },
    );
    loop {
        match search.advance(grid, 5) {
            SearchStatus::Pending => {}
            SearchStatus::Found(path) => return path,
            SearchStatus::NoPath => panic!("test route"),
        }
    }
}

#[test]
fn world_grid_round_trip_is_signed_and_rejects_invalid_coordinates() {
    let s = NavSpace::new(Vec2::new(1., -4.), 16).unwrap();
    assert_eq!(s.cell(s.center(Cell::new(-4, 3))), Some(Cell::new(-4, 3)));
    assert_eq!(s.cell(Vec2::new(0.99, -4.01)), Some(Cell::new(-1, -1)));
    assert_eq!(s.cell(Vec2::splat(f32::INFINITY)), None);
    assert_eq!(s.cell(Vec2::splat(f32::MAX)), None);
    assert!(NavSpace::new(Vec2::NAN, 1).is_none());
    assert!(NavSpace::new(Vec2::ZERO, 0).is_none());
}

#[test]
fn path_yields_to_physics_and_requests_a_new_route_on_a_blocker_edit() {
    let mut app = make_app(Cell::new(6, 2));
    let a = actor(&mut app, Cell::new(0, 0), 60);
    let path = route(&app, Cell::new(0, 0), Cell::new(5, 0));
    app.world.get::<&mut NavAgent>(a).unwrap().follow(path);
    // A live physical obstacle can appear between navigation bakes.
    app.world.spawn((
        Transform::from_xy(18., 0.),
        Collider2d {
            bounds: Aabb2d::new(Vec2::ZERO, Vec2::new(2., 10.)).unwrap(),
            kind: CollisionKind::Solid,
        },
    ));
    for _ in 0..20 {
        tick(&mut app);
    }
    assert_eq!(state(&app, a).0, Vec2::new(17., 5.));
    app.resources
        .get_mut::<NavGrid>()
        .unwrap()
        .set_blocked(Cell::new(2, 0), true);
    tick(&mut app);
    assert_eq!(state(&app, a), (Vec2::new(17., 5.), NavStatus::NeedsPath));
}

#[test]
fn explicit_link_authorization_and_unrelated_revision_change_finish_the_crossing() {
    let mut app = make_app(Cell::new(4, 1));
    let from = Cell::new(0, 0);
    let to = Cell::new(2, 0);
    let grid = app.resources.get_mut::<NavGrid>().unwrap();
    grid.set_link(Link {
        id: "ladder".into(),
        from,
        to,
        cost: 1,
    })
    .unwrap();
    let path = Path {
        revision: grid.revision(),
        cost: 11,
        steps: vec![
            Waypoint {
                cell: from,
                link: None,
            },
            Waypoint {
                cell: to,
                link: Some("ladder".into()),
            },
            Waypoint {
                cell: Cell::new(3, 0),
                link: None,
            },
        ],
    };
    let a = actor(&mut app, from, 40);
    app.world.get::<&mut NavAgent>(a).unwrap().follow(path);
    tick(&mut app);
    assert_eq!(state(&app, a).1, NavStatus::WaitingForLink);
    {
        let mut agent = app.world.get::<&mut NavAgent>(a).unwrap();
        assert_eq!(agent.pending_link(), Some(("ladder", to)));
        assert!(!agent.authorize_link("door"));
        assert!(agent.authorize_link("ladder"));
    }
    tick(&mut app);
    app.resources
        .get_mut::<NavGrid>()
        .unwrap()
        .set_blocked(Cell::new(4, 1), true);
    for _ in 0..20 {
        tick(&mut app);
    }
    assert_eq!(state(&app, a), (Vec2::new(25., 5.), NavStatus::NeedsPath));
}

#[test]
fn follower_preserves_personal_space_in_a_single_lane() {
    let mut app = make_app(Cell::new(4, 0));
    let a = actor(&mut app, Cell::new(0, 0), 60);
    actor(&mut app, Cell::new(1, 0), 60);
    app.world.insert_one(a, NavSeparation(7)).unwrap();
    let path = route(&app, Cell::new(0, 0), Cell::new(4, 0));
    app.world.get::<&mut NavAgent>(a).unwrap().follow(path);
    for _ in 0..12 {
        tick(&mut app);
    }
    assert_eq!(state(&app, a).0, Vec2::new(8., 5.));
}

#[test]
fn two_hundred_kinematic_walkers_share_one_budgeted_field() {
    let mut app = make_app(Cell::new(33, 20));
    let grid = app.resources.get::<NavGrid>().unwrap();
    let mut field = FlowField::new(grid, Cell::new(30, 16), Default::default());
    let mut total = 0;
    loop {
        let status = field.advance(grid, 32);
        assert!(field.last_expansions() <= 32);
        total += field.last_expansions();
        if status == FlowStatus::Complete {
            break;
        }
    }
    assert!(total < 1000);
    app.insert_resource(field);
    let mut walkers = Vec::new();
    for y in 0..10 {
        for x in 0..20 {
            let id = actor(&mut app, Cell::new(x + 1, y + 1), 40);
            app.world.insert_one(id, NavSeparation(4)).unwrap();
            walkers.push(id);
        }
    }
    app.add_system(Stage::FixedPreUpdate, |world, res| {
        let field = res.get::<FlowField>().unwrap();
        let space = *res.get::<NavSpace>().unwrap();
        let grid = res.get::<NavGrid>().unwrap();
        for (tf, agent) in world.query_mut::<(&Transform, &mut NavAgent)>() {
            if matches!(agent.status(), NavStatus::Idle | NavStatus::Arrived)
                && let Some(edge) = space.cell(tf.xy()).and_then(|c| field.next(c))
            {
                agent.follow_edge(edge, grid.revision());
            }
        }
    });
    let mut samples = Vec::new();
    for _ in 0..40 {
        let start = Instant::now();
        tick(&mut app);
        samples.push(start.elapsed().as_micros());
    }
    samples.sort_unstable();
    let mut bytes = Vec::new();
    for id in walkers {
        for v in state(&app, id).0.to_array() {
            bytes.extend_from_slice(&v.to_bits().to_le_bytes());
        }
    }
    let digest = sha256_hex(&bytes);
    println!(
        "200 agents, 40 fixed steps, {total} field expansions; fixed-step p95 {} us, max {} us; {digest}",
        samples[37], samples[39]
    );
    // Fixed-width ECS position bits, ordered by the fixture's authored spawn order.
    assert_eq!(
        digest,
        "c05e24206ae905496da208bf48ff706bde81abfa0e208f808f332aaa08fa07ae"
    );
}
