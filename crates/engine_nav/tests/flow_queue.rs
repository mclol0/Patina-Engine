use engine_nav::{
    Bounds, Cell, Edge, FlowField, FlowStatus, Link, NavGrid, NavQuery, RouteKind, RouteQueue,
    RouteStep, Tile, Traversal,
};

fn grid(width: i32, height: i32) -> NavGrid {
    NavGrid::new(
        Bounds::new(Cell::new(0, 0), Cell::new(width - 1, height - 1)).unwrap(),
        Tile::default(),
    )
}

#[test]
fn reverse_search_preserves_destination_cost_and_one_way_links_across_edits() {
    let mut grid = grid(5, 2);
    let goal = Cell::new(4, 0);
    let start = Cell::new(0, 0);
    let bridge = Cell::new(1, 0);
    for x in 0..5 {
        grid.set_blocked(Cell::new(x, 1), true);
    }
    grid.set_tile(
        bridge,
        Tile {
            terrain: 1,
            solid: false,
        },
    );
    let mut traversal = Traversal::default();
    traversal.costs.0.insert(1, 3);
    grid.set_link(Link {
        id: "ladder".into(),
        from: bridge,
        to: goal,
        cost: 7,
    })
    .unwrap();
    let mut field = FlowField::new(&grid, goal, traversal.clone());
    while field.advance(&grid, 2) == FlowStatus::Pending {
        assert!(field.last_expansions() <= 2);
    }
    assert_eq!(field.distance(start), Some(37));
    assert_eq!(
        field.next(start),
        Some(&Edge {
            to: bridge,
            cost: 30,
            link: None
        })
    );
    assert_eq!(field.next(bridge).unwrap().link.as_deref(), Some("ladder"));
    let mut reverse = FlowField::new(&grid, start, traversal);
    reverse.advance(&grid, 128);
    assert_eq!(reverse.distance(goal), Some(60));
    grid.set_blocked(bridge, true);
    assert_eq!(field.advance(&grid, 0), FlowStatus::Pending);
    assert_eq!(field.next(start), None);
    field.advance(&grid, 64);
    assert_eq!(field.distance(start), None);
    assert_eq!(field.distance(goal), Some(0));
}

#[test]
fn one_shared_field_routes_200_agents_with_a_fixed_expansion_budget() {
    let grid = grid(20, 10);
    let goal = Cell::new(19, 9);
    let mut queue = RouteQueue::default();
    let mut positions: Vec<_> = (0..200).map(|i| Cell::new(i % 20, i / 20)).collect();
    for (id, &start) in positions.iter().enumerate().rev() {
        queue.request(
            &grid,
            u64::try_from(id).unwrap(),
            NavQuery {
                start,
                goal,
                traversal: Default::default(),
            },
            RouteKind::SharedGoal,
        );
    }
    assert_eq!(queue.job_count(), 1);
    let mut total = 0;
    let mut digest = 0xcbf29ce484222325u64;
    let mut ticks = 0_u32;
    for tick in 1..=100 {
        let spent = queue.advance(&grid, 7);
        assert!(spent <= 7);
        total += spent;
        for (id, position) in positions.iter_mut().enumerate() {
            match queue
                .next(&grid, u64::try_from(id).unwrap(), *position)
                .unwrap()
            {
                RouteStep::Next(waypoint) => *position = waypoint.cell,
                RouteStep::Pending | RouteStep::Arrived => {}
                RouteStep::Unreachable => panic!("reachable town square"),
            };
            for coordinate in position.0 {
                for byte in coordinate.to_le_bytes() {
                    digest = (digest ^ u64::from(byte)).wrapping_mul(0x100000001b3);
                }
            }
        }
        if positions.iter().all(|p| *p == goal) {
            ticks = tick;
            break;
        }
    }
    assert_eq!(total, 200);
    assert_eq!((ticks, digest), (56, 6_097_459_908_736_255_784));
    for id in 0..200 {
        queue.cancel(id);
    }
    assert_eq!(queue.job_count(), 0);
}

#[test]
fn independent_jobs_take_turns_and_a_closed_door_invalidates_finished_routes() {
    let mut grid = grid(5, 1);
    let start = Cell::new(0, 0);
    let goal = Cell::new(4, 0);
    let query = NavQuery {
        start,
        goal,
        traversal: Default::default(),
    };
    let mut q = RouteQueue::default();
    q.request(&grid, 2, query.clone(), RouteKind::Individual);
    q.request(&grid, 1, query.clone(), RouteKind::Individual);
    q.request(&grid, 3, query, RouteKind::SharedGoal);
    assert_eq!(q.advance(&grid, 9), 9);
    assert_eq!(q.next(&grid, 1, start), Some(RouteStep::Pending));
    assert_eq!(q.next(&grid, 2, start), Some(RouteStep::Pending));
    q.advance(&grid, 32);
    for id in 1..=3 {
        assert!(matches!(q.next(&grid, id, start), Some(RouteStep::Next(_))));
    }
    grid.set_blocked(Cell::new(2, 0), true);
    for id in 1..=3 {
        assert_eq!(q.next(&grid, id, start), Some(RouteStep::Pending));
    }
    assert_eq!(q.advance(&grid, 0), 0);
    q.advance(&grid, 32);
    for id in 1..=3 {
        assert_eq!(q.next(&grid, id, start), Some(RouteStep::Unreachable));
    }
}
