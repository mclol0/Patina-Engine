//! Paint an authored 47-tile wall or a corner-Wang path while the courier walks.
//! The display consumes resolved atlas IDs; physics and navigation use the edited scene.
use engine::{
    ecs::physics2d::{
        Aabb2d, Character2d, Collider2d, ColliderId, CollisionKind, CollisionWorld2d,
        Physics2dPlugin,
    },
    glam::{UVec2, Vec2},
    nav::Cell,
    prelude::*,
    render::{Camera2d, RenderPlugin, Sprite, ViewportLayout},
};
use std::collections::BTreeMap;
#[path = "terrain_painter/model.rs"]
mod model;
#[path = "common/pixel_canvas.rs"]
mod pixel_canvas;
#[path = "common/pixel_glyphs.rs"]
mod pixel_glyphs;
#[path = "terrain_painter/view.rs"]
mod view;
use model::{COLS, DEPOTS, GRAVEL, PLAYER, ROWS, TILE, WALL, Yard, space};
const SIZE: UVec2 = UVec2::new(view::WIDTH as u32, view::HEIGHT as u32);

struct Painter {
    yard: Yard,
    atlas: Handle<ImageAsset>,
    tiles: BTreeMap<[i32; 2], Entity>,
    player: Entity,
    courier: Entity,
    cursor: Entity,
    header: Handle<ImageAsset>,
    footer: Handle<ImageAsset>,
    overlay: Handle<ImageAsset>,
    brush: u16,
    previous: Option<([i32; 2], u16)>,
    pending: BTreeMap<[i32; 2], u16>,
    axis: Vec2,
    reset: bool,
    contact: bool,
    footer_dirty: bool,
    shown_route: Option<(u64, Cell, Cell)>,
}

fn viewport() -> ViewportConfig {
    ViewportConfig {
        internal_size: SIZE,
        scaling_mode: ScalingMode::Letterbox,
        ..Default::default()
    }
}

fn spawn_tile(world: &mut World, atlas: &Handle<ImageAsset>, p: [i32; 2], id: i32) -> Entity {
    let at = view::tile_position(p);
    world.spawn((
        Sprite::new(atlas.clone()).with_source_rect(view::sprite_rect(id)),
        Transform::from_xy(at.x, at.y),
        RenderLayer::GROUND,
    ))
}
fn setup(world: &mut World, res: &mut Resources) {
    let yard = Yard::new(res.get_mut::<CollisionWorld2d>().unwrap());
    let assets = res.get_mut::<AssetServer>().unwrap();
    let atlas = assets.insert(
        ImageAsset::from_png_bytes(include_bytes!("../../../testdata/terrain/yard-atlas.png"))
            .unwrap(),
    );
    let mut tiles = BTreeMap::new();
    for y in 0..ROWS {
        for x in 0..COLS {
            let p = [x, y];
            let id = yard.live.tile_at(p);
            if id > 0 {
                tiles.insert(p, spawn_tile(world, &atlas, p, id));
            }
        }
    }
    let mut slice = |img, x, y, layer| {
        let handle = assets.insert(img);
        world.spawn((Sprite::new(handle.clone()), Transform::from_xy(x, y), layer));
        handle
    };
    slice(view::ground(), 0., 0., RenderLayer::PARALLAX_BG);
    let header = slice(
        view::header(WALL),
        0.,
        -(view::TOP as f32),
        RenderLayer::OVERHEAD,
    );
    let footer = slice(
        view::footer(&yard, false),
        0.,
        (ROWS * TILE) as f32,
        RenderLayer::OVERHEAD,
    );
    let overlay = slice(view::overlay(&yard), 0., 0., RenderLayer(-5));
    let cursor = world.spawn((
        Sprite::new(assets.insert(view::cursor())),
        Transform::from_xy(-100., -100.),
        RenderLayer::VFX,
    ));
    let mut actor = |cell, is_player| {
        let p = space().center(cell);
        world.spawn((
            Sprite::new(assets.insert(view::person(is_player))).with_pivot(Vec2::new(5., 9.)),
            Transform::from_xy(p.x, p.y),
            RenderLayer::ACTORS,
            Character2d::default(),
            Collider2d {
                kind: CollisionKind::Solid,
                bounds: Aabb2d::new(Vec2::splat(-3.), Vec2::splat(3.)).unwrap(),
            },
        ))
    };
    let player = actor(PLAYER, true);
    let courier = actor(DEPOTS[0], false);
    world.spawn((Camera2d::new(
        SIZE.as_vec2() * 0.5 - Vec2::new(0., view::TOP as f32),
    ),));
    let map = res.get_or_insert_default::<ActionMap>();
    map.add_binding("paint", InputBinding::Mouse("Left".into()));
    map.add_binding("erase", InputBinding::Mouse("Right".into()));
    res.insert(Painter {
        yard,
        atlas,
        tiles,
        player,
        courier,
        cursor,
        header,
        footer,
        overlay,
        brush: WALL,
        previous: None,
        pending: BTreeMap::new(),
        axis: Vec2::ZERO,
        reset: false,
        contact: false,
        footer_dirty: true,
        shown_route: None,
    });
}
fn pick(layout: ViewportLayout, physical: Vec2) -> Option<[i32; 2]> {
    let uv = (physical - layout.dst_origin.as_vec2()) / layout.dst_size.as_vec2();
    let local = uv * layout.logical_size.as_vec2() - Vec2::new(0., view::TOP as f32);
    let cell = (local / TILE as f32).floor().as_ivec2();
    (cell.x >= 0 && cell.x < COLS && cell.y >= 0 && cell.y < ROWS).then_some(cell.to_array())
}
fn input(world: &mut World, res: &mut Resources) {
    let state = res.get::<InputState>().unwrap();
    let map = res.get::<ActionMap>().unwrap();
    let paint = state.action_pressed(map, "paint") || state.action_just_pressed(map, "paint");
    let erase = state.action_pressed(map, "erase") || state.action_just_pressed(map, "erase");
    let axis = Vec2::new(
        i32::from(state.key_pressed(KeyCode::ArrowRight) || state.key_pressed(KeyCode::KeyD))
            as f32
            - i32::from(state.key_pressed(KeyCode::ArrowLeft) || state.key_pressed(KeyCode::KeyA))
                as f32,
        i32::from(state.key_pressed(KeyCode::ArrowDown) || state.key_pressed(KeyCode::KeyS)) as f32
            - i32::from(state.key_pressed(KeyCode::ArrowUp) || state.key_pressed(KeyCode::KeyW))
                as f32,
    )
    .clamp_length_max(1.);
    let reset = state.key_just_pressed(KeyCode::KeyR);
    let brush = [
        (KeyCode::Digit1, WALL),
        (KeyCode::Digit2, GRAVEL),
        (KeyCode::Digit3, 0),
    ]
    .into_iter()
    .find(|(k, _)| state.key_just_pressed(*k))
    .map(|(_, v)| v);
    let cursor = res.get::<WindowResource>().and_then(|w| {
        pick(
            ViewportLayout::compute(&viewport(), w.physical_size),
            state.cursor_position(),
        )
    });
    let mut game = res.remove::<Painter>().unwrap();
    game.reset |= reset;
    game.axis = axis;
    if let Some(brush) = brush {
        game.brush = brush;
        *res.get_mut::<AssetServer>()
            .unwrap()
            .get_mut(&game.header)
            .unwrap() = view::header(brush);
    }
    let at = cursor.map_or(Vec2::splat(-100.), view::tile_position);
    *world.get::<&mut Transform>(game.cursor).unwrap() = Transform::from_xy(at.x, at.y);
    let active = cursor
        .filter(|_| paint || erase)
        .map(|p| (p, if erase { 0 } else { game.brush }));
    if let Some((p, id)) = active {
        let start = game
            .previous
            .filter(|(_, last)| *last == id)
            .map_or(p, |(a, _)| a);
        for cell in model::stroke(start, p) {
            game.pending.insert(cell, id);
        }
    }
    game.previous = active;
    res.insert(game);
}
fn drive(world: &mut World, res: &mut Resources) {
    let mut game = res.remove::<Painter>().unwrap();
    let collision = res.get_mut::<CollisionWorld2d>().unwrap();
    if game.reset {
        for y in 0..ROWS {
            for x in 0..COLS {
                let p = [x, y];
                game.pending.insert(p, model::initial_terrain(p));
            }
        }
        for (id, cell) in [(game.player, PLAYER), (game.courier, DEPOTS[0])] {
            let p = space().center(cell);
            *world.get::<&mut Transform>(id).unwrap() = Transform::from_xy(p.x, p.y);
        }
        game.yard.chunks = 0;
        game.yard.cells = 0;
        game.yard.goal = DEPOTS[1];
        game.yard.deliveries = 0;
        game.yard.restart_route();
        game.reset = false;
        game.footer_dirty = true;
    }
    if !game.pending.is_empty() {
        let actors =
            [game.player, game.courier].map(|id| world.get::<&Transform>(id).unwrap().xy());
        let edits = std::mem::take(&mut game.pending)
            .into_iter()
            .filter(|(p, id)| model::safe_brush(*p, *id, &actors));
        let changes = game.yard.paint(collision, edits);
        if !changes.terrain.is_empty() {
            game.footer_dirty = true;
            engine::log::info!(
                "yard edited {:?}; nav revision {}",
                changes.terrain,
                game.yard.live.grid().revision()
            );
        }
        for (p, id) in changes.tiles {
            if let Some(&e) = game.tiles.get(&p) {
                if id == 0 {
                    world.despawn(e).unwrap();
                    game.tiles.remove(&p);
                } else {
                    world.get::<&mut Sprite>(e).unwrap().source_rect = Some(view::sprite_rect(id));
                }
            } else if id > 0 {
                game.tiles.insert(p, spawn_tile(world, &game.atlas, p, id));
            }
        }
    }
    world.get::<&mut Character2d>(game.player).unwrap().velocity = game.axis * 88.;
    let dt = res.get::<Time>().unwrap().fixed_delta_secs();
    let courier = *world.get::<&Transform>(game.courier).unwrap();
    world
        .get::<&mut Character2d>(game.courier)
        .unwrap()
        .velocity = game.yard.steer(&courier, dt);
    res.insert(game);
}
fn present(world: &mut World, res: &mut Resources) {
    let mut game = res.remove::<Painter>().unwrap();
    let contact = world
        .get::<&Character2d>(game.player)
        .unwrap()
        .movement
        .contacts
        .iter()
        .flatten()
        .any(|c| matches!(c,ColliderId::Tile{layer,..} if *layer==model::LAYER));
    if contact != game.contact {
        if contact {
            engine::log::info!("yard mason contacted painted terrain");
        }
        game.contact = contact;
        game.footer_dirty = true;
    }
    let route = game.yard.route.as_ref().map(|p| {
        (
            p.revision,
            p.steps.first().unwrap().cell,
            p.steps.last().unwrap().cell,
        )
    });
    let assets = res.get_mut::<AssetServer>().unwrap();
    if route != game.shown_route {
        *assets.get_mut(&game.overlay).unwrap() = view::overlay(&game.yard);
        game.shown_route = route;
        game.footer_dirty = true;
    }
    if game.footer_dirty {
        *assets.get_mut(&game.footer).unwrap() = view::footer(&game.yard, contact);
        game.footer_dirty = false;
    }
    res.insert(game);
}
fn main() {
    let mut app = App::new(AppConfig {
        title: "Mason's Yard • Patina terrain".into(),
        fixed_hz: 30.,
        viewport: viewport(),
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
    .add_plugin(Physics2dPlugin)
    .add_system(Stage::Startup, setup)
    .add_system(Stage::PreUpdate, input)
    .add_named_system(Stage::FixedUpdate, "yard.paint_and_steer", drive)
    .add_system(Stage::Update, present);
    app.run();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn painting_changes_the_atlas_neighbours_the_physical_sweep_and_the_walked_route() {
        let mut collision = CollisionWorld2d::default();
        let mut yard = Yard::new(&mut collision);
        let mut position = space().center(DEPOTS[0]);
        let at = |p: Vec2| Transform::from_xy(p.x, p.y);
        for _ in 0..16 {
            yard.steer(&at(position), 1. / 30.);
        }
        assert!(
            yard.route
                .as_ref()
                .unwrap()
                .steps
                .iter()
                .any(|s| s.cell == Cell::new(16, 5))
        );
        let changes = yard.paint(&mut collision, [([16, 5], WALL), ([16, 6], WALL)]);
        assert!(changes.tiles.len() > 2);
        assert_eq!(yard.chunks, 2);
        assert_eq!(yard.live.terrain_at([16, 5]), WALL);
        let mason = space().center(PLAYER);
        let body = |p: Vec2| Aabb2d::new(p - Vec2::splat(3.), p + Vec2::splat(3.)).unwrap();
        let movement = collision.move_and_slide(body(mason), Vec2::new(64., 0.), None);
        assert_eq!(mason.x as f64 + movement.applied.x, 253.);
        assert_eq!(
            movement.contacts[0],
            Some(ColliderId::Tile {
                layer: model::LAYER,
                x: 16,
                y: 6
            })
        );
        let mut detour = false;
        let mut delivered = false;
        for _ in 0..900 {
            let velocity = yard.steer(&at(position), 1. / 30.);
            position += collision
                .move_and_slide(body(position), velocity / 30., None)
                .applied
                .as_vec2();
            let cell = space().cell(position).unwrap();
            detour |= cell.0[0] == 16 && matches!(cell.0[1], 1 | 9..=10);
            assert!(!matches!(cell.0, [16, 5 | 6]));
            if yard.deliveries > 0 {
                delivered = true;
                break;
            }
        }
        assert!(detour && delivered);
        let changes = yard.paint(&mut collision, [([16, 5], 0), ([16, 6], 0)]);
        assert!(changes.tiles.len() > 2);
        assert_eq!(
            collision
                .move_and_slide(body(mason), Vec2::new(64., 0.), None)
                .applied
                .x,
            64.
        );
    }
    #[test]
    fn all_authored_variants_address_visible_atlas_cells_and_drag_has_no_gaps() {
        let atlas =
            ImageAsset::from_png_bytes(include_bytes!("../../../testdata/terrain/yard-atlas.png"))
                .unwrap();
        let set: engine::terrain::TerrainDef = serde_json::from_str(model::TERRAIN).unwrap();
        for variants in set.terrains.values().flat_map(|t| t.masks.values()) {
            for variant in variants {
                let r = view::sprite_rect(variant.tile);
                let start = (r.y * atlas.width + r.x) * 4;
                assert!(r.x + r.width <= atlas.width && r.y + r.height <= atlas.height);
                assert!((0..16).any(|row| (0..16).any(|col| atlas.rgba8
                    [(start + row * atlas.width * 4 + col * 4 + 3) as usize]
                    > 0)));
            }
        }
        let cells = model::stroke([13, 3], [18, 7]);
        assert_eq!(cells.first(), Some(&[13, 3]));
        assert_eq!(cells.last(), Some(&[18, 7]));
        assert!(
            cells
                .windows(2)
                .all(|p| (p[0][0] - p[1][0]).abs() <= 1 && (p[0][1] - p[1][1]).abs() <= 1)
        );
    }
}
