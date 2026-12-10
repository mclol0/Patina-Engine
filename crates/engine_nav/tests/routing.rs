use engine_nav::{
    Bounds, Cell, CostProfile, Link, NavGrid, NavQuery, NavSource, Path, Search, SearchStatus,
    Tile, Traversal,
};
fn c(x: i32, y: i32) -> Cell {
    Cell::new(x, y)
}
fn grid(min: Cell, max: Cell) -> NavGrid {
    NavGrid::new(Bounds::new(min, max).unwrap(), Tile::default())
}
fn query(start: Cell, goal: Cell) -> NavQuery {
    NavQuery {
        start,
        goal,
        traversal: Traversal::default(),
    }
}
fn finish(search: &mut Search, grid: &NavGrid, budget: u32) -> Option<Path> {
    loop {
        let result = search.advance(grid, budget);
        assert!(search.last_expansions() <= budget);
        match result {
            SearchStatus::Found(p) => return Some(p),
            SearchStatus::NoPath => return None,
            SearchStatus::Pending => {}
        }
    }
}

#[test]
fn known_route_prioritizes_roads_and_has_stable_replay_ties() {
    let mut g = grid(c(-3, -2), c(3, 2));
    for x in -1..=1 {
        g.set_tile(
            c(x, 0),
            Tile {
                terrain: 3,
                solid: false,
            },
        );
    }
    let q = NavQuery {
        traversal: Traversal {
            costs: CostProfile([(3, 10)].into()),
            ..Default::default()
        },
        ..query(c(-2, 0), c(2, 0))
    };
    let mut s = Search::new(&g, q.clone());
    assert_eq!(s.advance(&g, 0), SearchStatus::Pending);
    let path = finish(&mut s, &g, 1).unwrap();
    assert_eq!(path.cost, 60);
    let expected = [
        (-2, 0),
        (-2, -1),
        (-1, -1),
        (0, -1),
        (1, -1),
        (2, -1),
        (2, 0),
    ];
    assert_eq!(
        path.steps.iter().map(|step| step.cell).collect::<Vec<_>>(),
        expected.map(|(x, y)| c(x, y))
    );
    assert_eq!(
        finish(&mut Search::new(&g, q.clone()), &g, 100).unwrap(),
        path
    );
    let smooth = path.smoothed(&g, &q.traversal).unwrap();
    assert_eq!(
        smooth.iter().map(|s| s.cell).collect::<Vec<_>>(),
        [c(-2, 0), c(-2, -1), c(2, -1), c(2, 0)]
    );
}

#[test]
fn closing_a_door_during_a_search_replans_and_preserves_directed_ladders() {
    let mut g = grid(c(0, 0), c(8, 3));
    for y in 1..=2 {
        for x in 0..=8 {
            g.set_blocked(c(x, y), true);
        }
    }
    g.set_link(Link {
        id: "ladder".into(),
        from: c(1, 0),
        to: c(7, 3),
        cost: 4,
    })
    .unwrap();
    let q = query(c(0, 0), c(8, 3));
    let mut s = Search::new(&g, q.clone());
    assert_eq!(s.advance(&g, 1), SearchStatus::Pending);
    g.set_blocked(c(1, 0), true);
    assert!(finish(&mut s, &g, 3).is_none());
    g.set_blocked(c(1, 0), false);
    let path = finish(&mut s, &g, 3).unwrap();
    assert_eq!(path.cost, 24);
    assert_eq!(path.steps[2].link.as_deref(), Some("ladder"));
    assert_eq!(path.smoothed(&g, &q.traversal).unwrap(), path.steps);
    let mut back = Search::new(&g, query(q.goal, q.start));
    assert!(finish(&mut back, &g, 64).is_none());
    assert!(g.remove_link("ladder"));
    assert!(path.smoothed(&g, &q.traversal).is_none());
}

#[test]
fn diagonal_smoothing_obeys_corners_and_inflation_reacts_across_chunks() {
    let mut g = grid(c(-20, -20), c(28, 28));
    let profile = Traversal {
        radius: 1,
        diagonal: true,
        costs: CostProfile([(5, 0)].into()),
    };
    assert!(g.passable(c(-1, 4), &profile));
    g.set_tile(
        c(0, 5),
        Tile {
            terrain: 5,
            solid: false,
        },
    );
    assert!(!g.passable(c(-1, 4), &profile));
    assert!(g.passable(
        c(-1, 4),
        &Traversal {
            costs: CostProfile::default(),
            ..profile.clone()
        }
    ));
    g.set_tile(c(0, 5), Tile::default());
    assert!(g.passable(c(-1, 4), &profile));
    assert!(!g.passable(c(28, 28), &profile));
    let q = NavQuery {
        traversal: Traversal {
            diagonal: true,
            ..Default::default()
        },
        ..query(c(0, 0), c(3, 2))
    };
    let open = finish(&mut Search::new(&g, q.clone()), &g, 4).unwrap();
    assert_eq!(open.cost, 38);
    assert_eq!(open.smoothed(&g, &q.traversal).unwrap().len(), 2);
    g.set_blocked(c(1, 0), true);
    let closed = finish(&mut Search::new(&g, q.clone()), &g, 4).unwrap();
    assert!(closed.cost > 38);
    assert!(closed.smoothed(&g, &q.traversal).unwrap().len() > 2);
}

#[test]
fn rebuild_is_local_idempotent_and_coordinate_limits_do_not_wrap() {
    struct Border;
    impl NavSource for Border {
        fn tile(&self, p: Cell) -> Tile {
            Tile {
                solid: p.0[0] == -1,
                terrain: 2,
            }
        }
    }
    let mut g = grid(c(-20, -20), c(30, 30));
    assert!(g.rebuild_chunk(c(-1, 0), &Border));
    let stamp = g.revision();
    assert!(!g.rebuild_chunk(c(-1, 0), &Border));
    assert_eq!(g.revision(), stamp);
    assert_eq!(
        g.tile(c(-1, 2)).unwrap(),
        Tile {
            solid: true,
            terrain: 2
        }
    );
    assert_eq!(g.tile(c(0, 2)), Some(Tile::default()));

    let g = grid(c(i32::MIN, 0), c(i32::MAX, 0));
    let mut edges = Vec::new();
    g.edges(c(i32::MAX, 0), &Traversal::default(), |e| edges.push(e.to));
    assert_eq!(edges, [c(i32::MAX - 1, 0)]);
    assert!(!g.passable(
        c(i32::MAX, 0),
        &Traversal {
            radius: 255,
            ..Default::default()
        }
    ));
}
