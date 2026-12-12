//! A brick wall that breaks: Space sets off a charge in its open left end, the bricks it breaks
//! loose are thrown clear by the engine's blast push (the wall's preset) and settle as rubble, and the rest of the wall stands around the
//! hole. Every brick is drawn from the wall's own art, at the solver's pose.
use engine::destruction::{StructureId, journal::DamageKind};
use engine::{
    destruction2d::{self, Destruction2d},
    dynamics::{BodyKind, Collider2d, DynamicsWorld, RigidBody2d, Shape},
    glam::{UVec2, Vec2},
    prelude::*,
    render::{Camera2d, RenderPlugin, Sprite},
    scene_sdk::{ComponentRegistry, EntityRecord, PrefabRegistry, SceneDocument},
};
use std::collections::BTreeMap;
#[path = "common/pixel_canvas.rs"]
#[allow(dead_code, reason = "shared canvas; this sample draws no text")]
mod pixel_canvas;
#[path = "common/pixel_glyphs.rs"]
#[allow(dead_code, reason = "shared glyphs; this sample draws no text")]
mod pixel_glyphs;
#[path = "breaking_wall/view.rs"]
mod view;

const SIZE: UVec2 = UVec2::new(320, 200);
/// Where the wall stands: the middle of its foot, on the ground.
const WALL_AT: [f32; 2] = [160.0, 160.0];
/// The charge: in the wall's left end, part way up.
const CHARGE_AT: [f32; 2] = [100.0, 130.0];
const CHARGE_J: f32 = 60_000.0;

struct Wall {
    id: StructureId,
    charge: bool,
    fired: bool,
}

fn scene() -> SceneDocument {
    let mut doc = SceneDocument::new_template("Breaking wall", 16);
    let id = doc.allocate_entity_id();
    let mut components = BTreeMap::new();
    components.insert(
        "engine.transform".to_owned(),
        serde_json::json!({"xy": WALL_AT}),
    );
    components.insert(
        "engine.destructible".to_owned(),
        serde_json::json!({"preset":"structural","material":"brick","structure":"",
            "recipe":{"shape":"brick_wall","size_m":[4.0,2.0,0.2],"brick_m":[0.5,0.25]}}),
    );
    doc.entities.insert(
        id,
        EntityRecord {
            extra: Default::default(),
            id,
            prefab: None,
            components,
        },
    );
    doc
}

fn setup(world: &mut World, res: &mut Resources) {
    let doc = scene();
    let wall_id = *doc.entities.keys().next().unwrap();
    let instance = doc
        .instantiate(
            world,
            &ComponentRegistry::with_engine_defaults(),
            &PrefabRegistry::default(),
        )
        .unwrap();
    let assets = res.get_mut::<AssetServer>().unwrap();
    world.spawn((
        Sprite::new(assets.insert(view::backdrop())),
        Transform::default(),
        RenderLayer::PARALLAX_BG,
    ));
    let wall = instance.scene_to_ecs[&wall_id];
    let art = assets.insert(view::wall());
    world
        .insert(
            wall,
            (
                Sprite::new(art).with_pivot(Vec2::new(64.0, 64.0)),
                RenderLayer::ACTORS,
            ),
        )
        .unwrap();
    // The ground the rubble lands on.
    let sim = res.get_mut::<DynamicsWorld>().unwrap();
    let ground = RigidBody2d {
        id: "ground".into(),
        kind: BodyKind::Fixed,
        collider: Collider2d {
            shape: Shape::Box {
                half: [400.0, 20.0],
            },
            ..Collider2d::default()
        },
        ..RigidBody2d::default()
    };
    sim.spawn(&ground, [160.0, 180.0], 0.0).unwrap();
    let ids: BTreeMap<u64, Entity> = instance
        .scene_to_ecs
        .iter()
        .map(|(id, e)| (id.0, *e))
        .collect();
    let skipped = destruction2d::start(world, res, &ids, None).unwrap();
    assert!(skipped.is_empty(), "{skipped:?}");
    world.spawn((Camera2d::new(SIZE.as_vec2() * 0.5),));
    res.insert(Wall {
        id: StructureId(wall_id.0),
        charge: false,
        fired: false,
    });
}

fn read_input(_: &mut World, res: &mut Resources) {
    let pressed = res
        .get::<InputState>()
        .is_some_and(|s| s.key_just_pressed(KeyCode::Space));
    if pressed && let Some(wall) = res.get_mut::<Wall>() {
        wall.charge = true;
    }
}

/// Sets off the charge on the fixed tick after Space was pressed, once.
fn fire(_: &mut World, res: &mut Resources) {
    let Some(wall) = res.get_mut::<Wall>() else {
        return;
    };
    if !wall.charge || wall.fired {
        return;
    }
    wall.fired = true;
    let id = wall.id;
    if let Some(d) = res.get_mut::<Destruction2d>() {
        // The hit is journaled; a refused hit leaves the wall standing.
        let _ = d.hit(id, DamageKind::Explosive, CHARGE_J, CHARGE_AT, 1);
    }
}

fn main() {
    let mut app = App::new(AppConfig {
        title: "Breaking wall".into(),
        fixed_hz: 60.,
        viewport: ViewportConfig {
            internal_size: SIZE,
            scaling_mode: ScalingMode::Letterbox,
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
    .add_plugin(RenderPlugin::default());
    add_game(&mut app);
    app.run();
}

/// Everything but the window, input and renderer, so tests run it headless.
fn add_game(app: &mut App) {
    app.add_system(Stage::PreUpdate, read_input)
        .add_named_system(Stage::FixedUpdate, "wall.fire", fire)
        .add_plugin(engine::dynamics::DynamicsPlugin::default())
        .add_plugin(destruction2d::Destruction2dPlugin)
        .add_plugin(destruction2d::DestructionSpritesPlugin)
        .add_system(Stage::Startup, setup);
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::destruction2d::DestructionSprites;
    use engine::destruction2d::PieceState;

    fn game() -> App {
        let mut app = App::new(AppConfig {
            fixed_hz: 60.,
            ..Default::default()
        });
        app.add_plugin(AssetPlugin::default());
        add_game(&mut app);
        app.run_startup_if_needed();
        app
    }

    fn frames(app: &mut App, n: u32) {
        let frame = std::time::Duration::from_secs_f64(1. / 60.);
        for _ in 0..n {
            app.tick_frame_with_dt(frame);
        }
    }

    /// Where each piece sprite is drawn, by piece.
    fn drawn(app: &App) -> Vec<(u32, [i32; 2])> {
        let sprites = app.resources.get::<DestructionSprites>().unwrap();
        sprites
            .drawn()
            .iter()
            .map(|((_, p), e)| {
                let t = app.world.get::<&Transform>(*e).unwrap();
                #[allow(clippy::cast_possible_truncation, reason = "on-screen pixels")]
                (
                    p.0,
                    [t.position.x.round() as i32, t.position.y.round() as i32],
                )
            })
            .collect()
    }

    #[test]
    fn the_wall_is_drawn_brick_by_brick_from_its_own_art_and_the_blast_throws_rubble_clear() {
        let mut app = game();
        frames(&mut app, 30);
        let wall = app.resources.get::<Wall>().unwrap().id;
        let summary = app.resources.get::<Destruction2d>().unwrap().summary();
        let standing = summary[0].intact;
        assert!(standing > 60, "{summary:?}");
        // Every standing brick is one sprite, cropped from the wall art; the wall's own
        // sprite is gone.
        let before = drawn(&app);
        assert_eq!(u32::try_from(before.len()).unwrap(), standing);
        let sprites = app.resources.get::<DestructionSprites>().unwrap();
        assert!(sprites.issues.is_empty(), "{:?}", sprites.issues);
        for e in sprites.drawn().values() {
            let s = app.world.get::<&Sprite>(*e).unwrap();
            let r = s.source_rect.unwrap();
            assert!(r.x + r.width <= 128 && r.y + r.height <= 64, "{r:?}");
            assert!(
                r.height == 8 && matches!(r.width, 8 | 16),
                "whole bricks: {r:?}"
            );
        }
        // Fire the charge.
        app.resources.get_mut::<Wall>().unwrap().charge = true;
        frames(&mut app, 600);
        let d = app.resources.get::<Destruction2d>().unwrap();
        let summary = d.summary();
        assert!(summary[0].intact < standing, "{summary:?}");
        assert_eq!(summary[0].falling, 0, "everything settled: {summary:?}");
        assert!(summary[0].rubble > 0, "{summary:?}");
        let view = d.view(wall).unwrap();
        let after = drawn(&app);
        // Pieces still drawn are standing or rubble; rubble lies on the ground.
        let (mut rubble, mut thrown) = (0, 0);
        for (p, at) in &after {
            match view.state(engine::destruction::PieceId(*p)) {
                Some(PieceState::Rubble) => {
                    rubble += 1;
                    // At rest on screen: on the ground (its top is y 160) or on other bricks.
                    assert!((96..=160).contains(&at[1]), "brick {p} lies at {at:?}");
                    assert!((0..320).contains(&at[0]), "brick {p} lies at {at:?}");
                    thrown += i32::from(at[0] < 96);
                }
                Some(PieceState::Intact) => {
                    assert!(before.contains(&(*p, *at)), "standing bricks do not move");
                }
                s => panic!("brick {p} drawn while {s:?}"),
            }
        }
        assert!(rubble > 0);
        assert!(
            thrown >= 8,
            "the blast threw {thrown} bricks clear of the wall"
        );
    }

    #[test]
    fn a_game_saved_mid_blast_loads_into_a_fresh_game_and_lands_the_same_way() {
        let mut app = game();
        frames(&mut app, 30);
        app.resources.get_mut::<Wall>().unwrap().charge = true;
        frames(&mut app, 12);
        let falling = app.resources.get::<Destruction2d>().unwrap().summary()[0].falling;
        assert!(falling > 0, "bricks are in the air when saved");
        let text = destruction2d::save(&app.resources).unwrap().unwrap();
        let at_save = drawn(&app);

        // A fresh game, started on the same scene, loads the save before its first tick.
        let load = || {
            let mut app = game();
            destruction2d::load(&mut app.resources, &text).unwrap();
            destruction2d::sync_destruction_sprites(&mut app.world, &mut app.resources);
            app
        };
        let (mut a, mut b) = (load(), load());
        assert_eq!(drawn(&a), at_save, "every brick drawn where it was saved");
        frames(&mut a, 600);
        frames(&mut b, 600);
        frames(&mut app, 600);
        assert_eq!(drawn(&a), drawn(&b), "two loads land the same way");
        let summary = |app: &App| app.resources.get::<Destruction2d>().unwrap().summary();
        assert_eq!(
            summary(&a),
            summary(&app),
            "and match the game that was never saved"
        );
        // Loading twice, or into a game that has started playing, is refused.
        let err = destruction2d::load(&mut a.resources, &text).unwrap_err();
        assert_eq!(err.code, "destruction.bad_save");
    }
    /// Draw calls the renderer submits for the reference collapses, counted by the renderer
    /// itself (`RenderFrameStats`), in this game's own draw path: the same plugins, extract
    /// systems and `Renderer`, onto an offscreen target instead of a window. Needs a GPU
    /// adapter, so it is ignored by default: `cargo test --release -p engine --features
    /// destruction-2d,render,input --example breaking_wall -- --ignored --nocapture`.
    mod draws {
        use super::*;
        use engine::destruction::{StructureId, preset::gates};
        use engine::render::{
            ExternalTarget, GpuContext, RenderSettings, RenderTarget, Renderer, extract_lighting,
            extract_look, extract_sprites, extract_view_zoom, wgpu,
        };
        use engine::scene_sdk::{ComponentRegistry, EntityRecord, PrefabRegistry, SceneDocument};

        /// One frame's counts: all draw calls, sprite batches, sprites drawn.
        type Counts = (u32, u32, u32);

        fn viewport(size: UVec2) -> ViewportConfig {
            ViewportConfig {
                internal_size: size,
                scaling_mode: ScalingMode::Letterbox,
                ..Default::default()
            }
        }

        /// `RenderPlugin`'s extract systems, without its window.
        fn renders(app: &mut App) {
            app.add_extract_system(extract_look);
            app.add_extract_system(extract_lighting);
            app.add_extract_system(engine::render::oblique::extract_oblique_meshes);
            app.add_extract_system(extract_sprites);
            app.add_extract_system(extract_view_zoom);
        }

        struct Gpu {
            renderer: Renderer,
            target: RenderTarget,
            _texture: wgpu::Texture,
        }
        impl Gpu {
            fn new(size: UVec2) -> Self {
                let gpu = pollster::block_on(GpuContext::new_headless(&RenderSettings::default()))
                    .expect("a GPU adapter");
                let info = gpu.adapter.get_info();
                println!(
                    "DRAWS adapter {:?} {} ({} {})",
                    info.backend, info.name, info.driver, info.driver_info
                );
                let format = wgpu::TextureFormat::Rgba8UnormSrgb;
                let out = size * 2;
                let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("draw_count_output"),
                    size: wgpu::Extent3d {
                        width: out.x,
                        height: out.y,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                    view_formats: &[],
                });
                let target = RenderTarget::External(ExternalTarget {
                    view: texture.create_view(&wgpu::TextureViewDescriptor::default()),
                    size: out,
                    format,
                });
                Self {
                    renderer: Renderer::new(gpu, None, &viewport(size)),
                    target,
                    _texture: texture,
                }
            }
            /// Run one frame and draw it.
            fn frame(&mut self, app: &mut App) -> Counts {
                app.tick_frame_with_dt(std::time::Duration::from_secs_f64(1. / 60.));
                let s = self
                    .renderer
                    .render_frame(&app.render_world, &app.resources, &self.target);
                assert!(s.rendered);
                (s.draw_calls, s.sprites.batches, s.sprites.drawn)
            }
        }

        fn falling(app: &App, id: StructureId) -> usize {
            let d = app.resources.get::<Destruction2d>().unwrap();
            let sim = app.resources.get::<DynamicsWorld>().unwrap();
            d.bodies_of(id, sim)
                .iter()
                .filter(|b| b.state == PieceState::Falling)
                .count()
        }

        /// Count draws standing (the frame before the hit), through the collapse (the most of
        /// any frame while pieces fall) and settled (the last frame, nothing falling).
        fn collapse(
            name: &str,
            app: &mut App,
            gpu: &mut Gpu,
            id: StructureId,
            hit: impl FnOnce(&mut App),
            without: Counts,
        ) {
            let mut standing = (0, 0, 0);
            for _ in 0..30 {
                standing = gpu.frame(app);
            }
            hit(app);
            let (mut peak, mut peak_at, mut fell) = ((0, 0, 0), 0, false);
            let mut last = (0, 0, 0);
            for f in 1..=900 {
                last = gpu.frame(app);
                if falling(app, id) > 0 {
                    fell = true;
                    if last.0 > peak.0 {
                        (peak, peak_at) = (last, f);
                    }
                }
            }
            assert!(fell, "{name}: something must come loose");
            assert_eq!(falling(app, id), 0, "{name}: settled by the last frame");
            let added = peak.0.saturating_sub(standing.0);
            println!(
                "DRAWS {name} | without destruction {} draws, {} batches, {} sprites | standing {} draws, {} batches, {} sprites | collapse peak {} draws, {} batches, {} sprites (frame {peak_at}) | settled {} draws, {} batches, {} sprites | collapse adds {added} draws, gate {} (WebGL2 {})",
                without.0,
                without.1,
                without.2,
                standing.0,
                standing.1,
                standing.2,
                peak.0,
                peak.1,
                peak.2,
                last.0,
                last.1,
                last.2,
                gates::COLLAPSE_EXTRA_DRAWS,
                gates::COLLAPSE_EXTRA_DRAWS_WEBGL2,
            );
            assert!(added < gates::COLLAPSE_EXTRA_DRAWS_WEBGL2, "{name}");
        }

        #[test]
        #[ignore = "needs a GPU adapter; counts the renderer's draws"]
        fn the_wall_collapse_adds_draws_within_the_gate() {
            let mut gpu = Gpu::new(SIZE);
            let mut app = game();
            renders(&mut app);
            let id = app.resources.get::<Wall>().unwrap().id;
            // The same scene with the wall drawn as one authored sprite, no destruction.
            let without = {
                let mut plain = App::new(AppConfig {
                    fixed_hz: 60.,
                    ..Default::default()
                });
                plain.add_plugin(AssetPlugin::default());
                plain.add_system(Stage::Startup, |world: &mut World, res: &mut Resources| {
                    let assets = res.get_mut::<AssetServer>().unwrap();
                    world.spawn((
                        Sprite::new(assets.insert(view::backdrop())),
                        Transform::default(),
                        RenderLayer::PARALLAX_BG,
                    ));
                    let art = assets.insert(view::wall());
                    world.spawn((
                        Sprite::new(art).with_pivot(Vec2::new(64.0, 64.0)),
                        Transform::from_xy(WALL_AT[0], WALL_AT[1]),
                        RenderLayer::ACTORS,
                    ));
                    world.spawn((Camera2d::new(SIZE.as_vec2() * 0.5),));
                });
                renders(&mut plain);
                plain.run_startup_if_needed();
                gpu.frame(&mut plain)
            };
            collapse(
                "2D wall, 60 kJ charge",
                &mut app,
                &mut gpu,
                id,
                |app| app.resources.get_mut::<Wall>().unwrap().charge = true,
                without,
            );
        }

        /// The 2D A dollhouse fixture as a game destructible, wearing a plain 192 by 160 frame
        /// whose pivot (96, 152) sits at its foot, cut by a sledgehammer through the left
        /// ground-floor column 1 m up.
        #[test]
        #[ignore = "needs a GPU adapter; counts the renderer's draws"]
        fn the_dollhouse_collapse_adds_draws_within_the_gate() {
            const SCREEN: UVec2 = UVec2::new(640, 400);
            const AT: [f32; 2] = [320.0, 300.0];
            let mut gpu = Gpu::new(SCREEN);
            let start = |destructible: bool| {
                let mut app = App::new(AppConfig {
                    fixed_hz: 60.,
                    ..Default::default()
                });
                app.add_plugin(AssetPlugin::default());
                if destructible {
                    app.add_plugin(engine::dynamics::DynamicsPlugin::default())
                        .add_plugin(destruction2d::Destruction2dPlugin)
                        .add_plugin(destruction2d::DestructionSpritesPlugin);
                }
                app.add_system(
                    Stage::Startup,
                    move |world: &mut World, res: &mut Resources| {
                        let mut doc = SceneDocument::new_template("Dollhouse", 16);
                        let id = doc.allocate_entity_id();
                        let mut components = BTreeMap::new();
                        components
                            .insert("engine.transform".to_owned(), serde_json::json!({"xy": AT}));
                        if destructible {
                            components.insert(
                                "engine.destructible".to_owned(),
                                serde_json::json!({"preset":"structural","material":"concrete",
                                "structure":"dollhouse.structure.json","recipe":null}),
                            );
                        }
                        doc.entities.insert(
                            id,
                            EntityRecord {
                                extra: Default::default(),
                                id,
                                prefab: None,
                                components,
                            },
                        );
                        let instance = doc
                            .instantiate(
                                world,
                                &ComponentRegistry::with_engine_defaults(),
                                &PrefabRegistry::default(),
                            )
                            .unwrap();
                        let assets = res.get_mut::<AssetServer>().unwrap();
                        world.spawn((
                            Sprite::new(assets.insert(view::backdrop())),
                            Transform::default(),
                            RenderLayer::PARALLAX_BG,
                        ));
                        let art = assets.insert(ImageAsset::solid(192, 160, [150, 150, 160, 255]));
                        let house = instance.scene_to_ecs[&id];
                        world
                            .insert(
                                house,
                                (
                                    Sprite::new(art).with_pivot(Vec2::new(96.0, 152.0)),
                                    RenderLayer::ACTORS,
                                ),
                            )
                            .unwrap();
                        world.spawn((Camera2d::new(SCREEN.as_vec2() * 0.5),));
                        if destructible {
                            let ground = RigidBody2d {
                                id: "ground".into(),
                                kind: BodyKind::Fixed,
                                collider: Collider2d {
                                    shape: Shape::Box {
                                        half: [800.0, 16.0],
                                    },
                                    ..Collider2d::default()
                                },
                                ..RigidBody2d::default()
                            };
                            let sim = res.get_mut::<DynamicsWorld>().unwrap();
                            sim.spawn(&ground, [AT[0], AT[1] + 16.0], 0.0).unwrap();
                            let ids = BTreeMap::from([(id.0, house)]);
                            let root = std::path::Path::new(concat!(
                                env!("CARGO_MANIFEST_DIR"),
                                "/../../testdata/destruction"
                            ));
                            let skipped =
                                destruction2d::start(world, res, &ids, Some(root)).unwrap();
                            assert!(skipped.is_empty(), "{skipped:?}");
                            res.insert(StructureId(id.0));
                        }
                    },
                );
                renders(&mut app);
                app.run_startup_if_needed();
                app
            };
            let without = gpu.frame(&mut start(false));
            let mut app = start(true);
            let id = *app.resources.get::<StructureId>().unwrap();
            collapse(
                "2D dollhouse support cut",
                &mut app,
                &mut gpu,
                id,
                |app| {
                    let at = [AT[0] - 2.2 * 32.0, AT[1] - 32.0];
                    app.resources
                        .get_mut::<Destruction2d>()
                        .unwrap()
                        .hit(id, DamageKind::Melee, 400.0, at, 1)
                        .unwrap();
                },
                without,
            );
        }
    }
}
