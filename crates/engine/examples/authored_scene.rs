//! Generic player for Studio's exported, authored 2D sprite scenes (Web and desktop).
use engine::{
    assets::{Asset, AssetManifest},
    audio::{AudioPlugin, AudioSettings},
    glam::{UVec2, Vec2},
    physics2d::{Physics2dPlugin, TileCollider2d},
    prelude::*,
    render::{
        Camera2d, LookQuality, LookSettings, PointLight2d, RenderPlugin, Rig2dPlugin,
        SplineTerrain2dPlugin, particles::ParticlePlugin,
    },
    scene_sdk::{
        ComponentRegistry, PrefabRegistry, SceneDocument, sprite_source::COMPONENT, starter,
    },
    script::scene_play::{self, ScenePlay},
    sprite::{
        SpriteAnimationPlugin, drive_actor,
        starter_play::{spawn_starter_actors, speaker_name, step_starter_npcs},
        stop_actor,
    },
    text::{BmFont, FixedGridFont, Font, Fonts, Text2d, TextPlugin},
    tilemap::{self, TilemapPlugin},
};
#[cfg(not(target_family = "wasm"))]
use engine::{physics2d::ColliderParts2d, tilemap::Tilemap};
#[path = "common/pixel_glyphs.rs"]
mod pixel_glyphs;

#[derive(serde::Deserialize)]
struct Project {
    scene: SceneDocument,
    manifest: AssetManifest,
    /// `.pscript` sources by path, for the scene's `patina.behavior`s.
    #[serde(default)]
    scripts: std::collections::BTreeMap<String, String>,
}
impl Asset for Project {}
struct Loading(Handle<Project>);
struct Cast {
    actors: Vec<Entity>,
    active: usize,
    /// The player made from a starter scene's player spawn, which walks at its own speed.
    starter_player: Option<(Entity, f32)>,
    #[cfg(not(target_family = "wasm"))]
    ticks: u32,
}

fn asset_base_dir() -> String {
    #[cfg(not(target_family = "wasm"))]
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let beside = dir.join("assets");
        if beside.join("scene.json").is_file() {
            return beside.to_string_lossy().into_owned();
        }
        if let Some(contents) = dir.parent() {
            let bundle = contents.join("Resources").join("assets");
            if bundle.join("scene.json").is_file() {
                return bundle.to_string_lossy().into_owned();
            }
        }
    }
    "assets".into()
}

#[cfg(not(target_family = "wasm"))]
fn smoke_ticks_arg() -> Option<u32> {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--smoke-ticks" {
            return args.next().and_then(|v| v.parse::<u32>().ok());
        }
    }
    None
}

/// `--smoke-interact`: press the talk key once, as soon as a scripted entity is in reach.
#[cfg(not(target_family = "wasm"))]
struct SmokeInteract;

/// `--smoke-move X,Y`: hold this movement direction for the whole smoke run.
#[cfg(not(target_family = "wasm"))]
struct SmokeMove(Vec2);

#[cfg(not(target_family = "wasm"))]
fn smoke_move_arg() -> Option<Vec2> {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--smoke-move" {
            let value = args.next()?;
            let (x, y) = value.split_once(',')?;
            return Some(Vec2::new(x.parse().ok()?, y.parse().ok()?));
        }
    }
    None
}

fn begin(_: &mut World, res: &mut Resources) {
    let scene = res
        .get_mut::<AssetServer>()
        .unwrap()
        .load_with_bounded_decoder("scene.json", None, [8 << 20, 0], |bytes, _, _| {
            serde_json::from_slice::<Project>(&bytes).map_err(|e| e.to_string())
        });
    res.insert(Loading(scene));
}
fn load(world: &mut World, res: &mut Resources) {
    let Some(loading) = res.get::<Loading>() else {
        return;
    };
    let Some(Project {
        scene: doc,
        manifest,
        scripts,
    }) = res.get::<AssetServer>().and_then(|s| s.get(&loading.0))
    else {
        return;
    };
    let mut registry = ComponentRegistry::with_engine_defaults();
    let mut prefabs = PrefabRegistry::default();
    starter::register_starter_pack(&mut registry, &mut prefabs);
    registry.register(engine::script::patina_behavior_descriptor());
    match doc.instantiate(world, &registry, &prefabs) {
        Ok(live) => {
            let mut actor_ids = doc
                .entities
                .iter()
                .filter(|(_, rec)| rec.components.contains_key(COMPONENT))
                .map(|(id, _)| live.scene_to_ecs[id])
                .collect::<Vec<_>>();
            let origin_id = actor_ids
                .first()
                .copied()
                .or_else(|| doc.entities.keys().next().map(|id| live.scene_to_ecs[id]));
            let center = origin_id
                .and_then(|id| {
                    world
                        .get::<&Transform>(id)
                        .ok()
                        .map(|t| t.position.truncate())
                })
                .unwrap_or_default();
            let painted = PaintedTiles::from_doc(doc);
            let scene_order: Vec<_> = doc
                .entities
                .keys()
                .map(|id| live.scene_to_ecs[id])
                .collect();
            let scene_ids: Vec<_> = doc
                .entities
                .keys()
                .map(|id| (id.0, live.scene_to_ecs[id]))
                .collect();
            let attachments = if scripts.is_empty() {
                Ok(Vec::new())
            } else {
                scene_play::attachments(doc, &registry, &prefabs)
            };
            let scripts = scripts.clone();
            let tile_size = doc.tile_size;
            let bounds = starter::painted_bounds_px(doc);
            let manifest = manifest.clone();
            let assets = res.get_mut::<AssetServer>().unwrap();
            let uses_starter_art = manifest.files.contains_key(starter::STARTER_ATLAS_ASSET);
            assets.set_manifest(manifest);
            let atlas = uses_starter_art.then(|| assets.load_image(starter::STARTER_ATLAS_ASSET));
            let mut starter_player = None;
            let mut center = center;
            if let Some(atlas) = &atlas {
                painted.spawn(world, atlas);
                let cast = spawn_starter_actors(world, scene_order, atlas, tile_size);
                if let Some(player) = cast.player {
                    actor_ids.insert(0, player);
                    starter_player = Some((player, cast.player_speed));
                    res.insert(StarterCamera { tile_size, bounds });
                    center = starter_camera_target(world, player, tile_size, bounds);
                }
            }
            world.spawn((Camera2d::new(center),));
            // Point lights glow through the additive PostLights pass, on WebGPU and WebGL2 alike.
            if world.query::<&PointLight2d>().iter().next().is_some() {
                let mut look = LookSettings {
                    quality: LookQuality::Medium,
                    gl_quality_cap: LookQuality::Medium,
                    ..LookSettings::default()
                };
                look.lights.enabled = true;
                res.insert(look);
            }
            res.insert(AudioListener2d::from_xy(center.x, center.y));
            match attachments {
                Ok(attachments) if !attachments.is_empty() => {
                    start_scripts(
                        world,
                        res,
                        &scripts,
                        &attachments,
                        &scene_ids,
                        starter_player,
                        tile_size,
                    );
                }
                Ok(_) => {}
                Err(e) => eprintln!("Could not read the scene's scripts: {e}"),
            }
            res.insert(Cast {
                actors: actor_ids,
                active: 0,
                starter_player,
                #[cfg(not(target_family = "wasm"))]
                ticks: 0,
            });
        }
        Err(e) => eprintln!("Could not instantiate authored scene: {e}"),
    }
    res.remove::<Loading>();
}
/// Painted tile layers drawn with the starter art, and the Collision layer's solid cells.
struct PaintedTiles {
    project: Option<tilemap::LdtkProject>,
    tile_size: u32,
    collision: Option<engine::physics2d::CollisionTiles>,
}

impl PaintedTiles {
    fn from_doc(doc: &SceneDocument) -> Self {
        let project = tilemap::starter::starter_project(doc).unwrap_or_else(|e| {
            eprintln!("Could not draw the painted tiles: {e}");
            None
        });
        let collision = doc.layer("Collision").and_then(|layer| {
            doc.collision_tiles("Collision", |v| starter::collision_kind(layer, v))
                .filter(|tiles| tiles.occupied_cells().next().is_some())
        });
        Self {
            project,
            tile_size: doc.tile_size,
            collision,
        }
    }

    fn spawn(self, world: &mut World, atlas: &Handle<engine::assets::ImageAsset>) {
        if let Some(project) = self.project {
            let map = tilemap::starter::starter_tilemap(project, atlas.clone(), self.tile_size);
            world.spawn((map, Transform::default()));
        }
        if let Some(tiles) = self.collision {
            world.spawn((TileCollider2d(std::sync::Arc::new(tiles)),));
        }
    }
}

/// A starter scene's camera follows the player within the painted map, as in Play mode.
struct StarterCamera {
    tile_size: u32,
    bounds: Option<(Vec2, Vec2)>,
}

/// Where the camera looks for an actor: its feet, kept inside the painted map.
fn starter_camera_target(
    world: &World,
    actor: Entity,
    tile_size: u32,
    bounds: Option<(Vec2, Vec2)>,
) -> Vec2 {
    #[allow(clippy::cast_precision_loss, reason = "tile sizes are far below 2^24")]
    let foot = starter::foot_offset(tile_size.max(1) as f32);
    let target = world
        .get::<&Transform>(actor)
        .map(|t| t.position.truncate() + foot)
        .unwrap_or_default();
    // Half of the 320 x 180 view.
    bounds.map_or(target, |b| {
        starter::clamp_camera(target, b, Vec2::new(160.0, 90.0))
    })
}

fn follow_camera(world: &mut World, res: &mut Resources) {
    let (Some(camera), Some(cast)) = (res.get::<StarterCamera>(), res.get::<Cast>()) else {
        return;
    };
    let Some(&active) = cast.actors.get(cast.active) else {
        return;
    };
    let target = starter_camera_target(world, active, camera.tile_size, camera.bounds);
    let dt = res.get::<Time>().map_or(0.0, |t| t.delta_secs());
    let alpha = (dt * 8.0).clamp(0.0, 1.0);
    for cam in world.query::<&mut Camera2d>().iter() {
        cam.position = cam.position.lerp(target, alpha);
    }
}

fn patrol(world: &mut World, res: &mut Resources) {
    let (Some(camera), Some(time)) = (res.get::<StarterCamera>(), res.get::<Time>()) else {
        return;
    };
    step_starter_npcs(world, camera.tile_size, time.fixed_delta_secs());
}

/// The scene's running scripts and who can be talked to.
struct Scripts {
    play: ScenePlay,
    /// Nanoseconds of fixed time not yet spent on a 20 Hz script tick.
    pending_ns: u64,
    /// Scripted entities by scene ID.
    scripted: Vec<(u64, Entity)>,
    player: Entity,
    tile_size: f32,
}

/// The dialogue banner: the line on screen, until which script tick, and its entities.
struct Banner {
    line: Option<String>,
    until_tick: u64,
    hint: Option<String>,
    backing: Entity,
    text: Entity,
}

const BANNER_TICKS: u64 = 4 * scene_play::SCRIPT_HZ as u64;
const SCRIPT_TICK_NS: u64 = 1_000_000_000 / scene_play::SCRIPT_HZ as u64;

fn start_scripts(
    world: &mut World,
    res: &mut Resources,
    sources: &std::collections::BTreeMap<String, String>,
    attachments: &[scene_play::Attachment],
    scene_ids: &[(u64, Entity)],
    starter_player: Option<(Entity, f32)>,
    tile_size: u32,
) {
    // Only a starter scene has a player to talk to scripts.
    let Some((player, _)) = starter_player else {
        eprintln!("This scene's scripts need a player spawn to talk to");
        return;
    };
    let Some(&(player_id, _)) = scene_ids.iter().find(|(_, e)| *e == player) else {
        return;
    };
    let play = match ScenePlay::start(sources, attachments, player_id) {
        Ok(play) => play,
        Err(e) => {
            eprintln!("Scripts did not start: {e}");
            return;
        }
    };
    let scripted = scene_ids
        .iter()
        .copied()
        .filter(|(id, _)| play.is_scripted(*id))
        .collect();
    install_font(res);
    let assets = res.get_mut::<AssetServer>().unwrap();
    let backing = assets.insert(engine::assets::ImageAsset::solid(
        304,
        34,
        [20, 24, 36, 230],
    ));
    let hidden = Visibility { visible: false };
    let backing = world.spawn((
        engine::render::Sprite::new(backing),
        Transform::default(),
        RenderLayer::VFX,
        hidden,
    ));
    let mut text = Text2d::new("", "patina-ui");
    text.options.max_width = Some(292);
    let text = world.spawn((
        text,
        Transform::default(),
        RenderLayer(RenderLayer::VFX.0 + 1),
        hidden,
    ));
    #[allow(clippy::cast_precision_loss, reason = "tile sizes are far below 2^24")]
    let tile_size = tile_size.max(1) as f32;
    res.insert(Scripts {
        play,
        pending_ns: 0,
        scripted,
        player,
        tile_size,
    });
    res.insert(Banner {
        line: None,
        until_tick: 0,
        hint: None,
        backing,
        text,
    });
}

/// The pixel font the dialogue banner uses (printable ASCII, 6 x 10 cells).
fn install_font(res: &mut Resources) {
    const W: usize = 96;
    const H: usize = 60;
    let mut rgba8 = vec![0; W * H * 4];
    for (index, rows) in pixel_glyphs::GLYPHS.iter().enumerate() {
        let cell = index + 1;
        for (y, row) in rows.iter().enumerate() {
            for x in 0..5 {
                if row & (16 >> x) != 0 {
                    let p = 4 * ((cell / 16 * 10 + y) * W + cell % 16 * 6 + x);
                    rgba8[p..p + 4].fill(255);
                }
            }
        }
    }
    let image = res
        .get_mut::<AssetServer>()
        .unwrap()
        .insert(engine::assets::ImageAsset {
            width: 96,
            height: 60,
            rgba8,
        });
    // Glyphs are left-aligned in their cells; each is as wide as its rightmost lit column.
    let mut widths = vec![3]; // space
    widths.extend(pixel_glyphs::GLYPHS.iter().map(|rows| {
        let lit = rows.iter().fold(0u8, |acc, row| acc | row);
        (0..5u32)
            .rev()
            .find(|x| lit & (16 >> x) != 0)
            .map_or(1, |x| x + 1)
    }));
    let Ok(font) = BmFont::fixed_grid(&FixedGridFont {
        page: "patina-ui".into(),
        cell_size: UVec2::new(6, 10),
        columns: 16,
        glyph_widths: Some(widths),
        spacing: 1,
        ..Default::default()
    }) else {
        return;
    };
    if let Some(fonts) = res.get_mut::<Fonts>() {
        fonts.insert("patina-ui", Font::new(font, vec![image]));
    }
}

/// The scripted entity the player can talk to now, if any.
fn in_reach(world: &World, scripts: &Scripts) -> Option<(u64, Entity)> {
    let at = |e: Entity| {
        world
            .get::<&Transform>(e)
            .ok()
            .map(|t| t.position.truncate())
    };
    let player = at(scripts.player)?;
    let near = scene_play::nearest_interactable(
        player,
        scripts
            .scripted
            .iter()
            .filter_map(|&(id, e)| Some((id, at(e)?))),
        scripts.tile_size,
    )?;
    scripts.scripted.iter().copied().find(|(id, _)| *id == near)
}

/// E or Space talks to the nearest scripted entity in reach, on the next script tick.
fn talk(world: &mut World, res: &mut Resources) {
    let pressed = res
        .get::<InputState>()
        .is_some_and(|i| i.key_just_pressed(KeyCode::KeyE) || i.key_just_pressed(KeyCode::Space));
    #[cfg(not(target_family = "wasm"))]
    let smoke = res.get::<SmokeInteract>().is_some();
    #[cfg(target_family = "wasm")]
    let smoke = false;
    let Some(scripts) = res.get::<Scripts>() else {
        return;
    };
    let target = in_reach(world, scripts);
    let hint = target.map(|(id, e)| format!("E: talk to {}", speaker_name(world, e, id)));
    if let Some(banner) = res.get_mut::<Banner>() {
        banner.hint = hint;
    }
    if (pressed || smoke)
        && let Some((id, _)) = target
    {
        res.get_mut::<Scripts>().unwrap().play.interact(id);
        // The smoke run talks once, as soon as someone is in reach.
        #[cfg(not(target_family = "wasm"))]
        res.remove::<SmokeInteract>();
    }
}

/// Run the scripts' 20 Hz ticks for this fixed step and show what was said.
fn run_scripts(world: &mut World, res: &mut Resources) {
    let step_ns = res.get::<Time>().map_or(0, |t| {
        u64::try_from(t.fixed_delta().as_nanos()).unwrap_or(u64::MAX)
    });
    let Some(scripts) = res.get_mut::<Scripts>() else {
        return;
    };
    scripts.pending_ns = scripts.pending_ns.saturating_add(step_ns);
    let mut said = Vec::new();
    while scripts.pending_ns >= SCRIPT_TICK_NS {
        scripts.pending_ns -= SCRIPT_TICK_NS;
        let out = scripts.play.step();
        let tick = scripts.play.ticks();
        said.extend(
            out.dialogue
                .into_iter()
                .map(|cue| (cue.from, cue.text, tick)),
        );
    }
    let mut latest = None;
    for (from, text, tick) in said {
        let speaker = scripts
            .scripted
            .iter()
            .find(|(id, _)| *id == from)
            .map_or_else(
                || format!("Entity #{from}"),
                |&(id, e)| speaker_name(world, e, id),
            );
        let line = format!("{speaker}: {text}");
        #[cfg(not(target_family = "wasm"))]
        println!("PATINA_DIALOGUE {line}");
        #[cfg(target_family = "wasm")]
        engine::log::info!("PATINA_DIALOGUE {line}");
        latest = Some((line, tick));
    }
    let Some((line, tick)) = latest else {
        return;
    };
    if let Some(banner) = res.get_mut::<Banner>() {
        banner.line = Some(line);
        banner.until_tick = tick + BANNER_TICKS;
    }
}

/// Keep the banner at the bottom of the view, showing the latest line or the talk hint.
fn draw_banner(world: &mut World, res: &mut Resources) {
    let (Some(banner), Some(scripts)) = (res.get::<Banner>(), res.get::<Scripts>()) else {
        return;
    };
    let line = banner
        .line
        .as_ref()
        .filter(|_| scripts.play.ticks() < banner.until_tick)
        .or(banner.hint.as_ref());
    let camera = world.query::<&Camera2d>().iter().next().map(|c| c.position);
    let Some(camera) = camera else {
        return;
    };
    // The 320 x 180 view's bottom edge is 90 px below the camera; the banner sits 4 px above it.
    let origin = (camera + Vec2::new(-152.0, 52.0)).round();
    for (entity, offset) in [
        (banner.backing, Vec2::ZERO),
        (banner.text, Vec2::new(6.0, 4.0)),
    ] {
        if let Ok(mut t) = world.get::<&mut Transform>(entity) {
            t.position = (origin + offset).extend(0.0);
        }
        if let Ok(mut v) = world.get::<&mut Visibility>(entity) {
            v.visible = line.is_some();
        }
    }
    if let (Some(line), Ok(mut text)) = (line, world.get::<&mut Text2d>(banner.text))
        && text.text != *line
    {
        text.text.clone_from(line);
    }
}

fn interact(world: &mut World, res: &mut Resources) {
    let input = res.get::<InputState>().unwrap();
    let axis = |positive, negative| {
        f32::from(input.key_pressed(positive)) - f32::from(input.key_pressed(negative))
    };
    let movement = Vec2::new(
        axis(KeyCode::ArrowRight, KeyCode::ArrowLeft) + axis(KeyCode::KeyD, KeyCode::KeyA),
        axis(KeyCode::ArrowDown, KeyCode::ArrowUp) + axis(KeyCode::KeyS, KeyCode::KeyW),
    )
    .normalize_or_zero();
    #[cfg(not(target_family = "wasm"))]
    let movement = res
        .get::<SmokeMove>()
        .map_or(movement, |m| m.0.normalize_or_zero());
    let dt = res.get::<Time>().unwrap().fixed_delta_secs();
    let Some(cast) = res.get_mut::<Cast>() else {
        return;
    };
    #[cfg(not(target_family = "wasm"))]
    {
        cast.ticks = cast.ticks.saturating_add(1);
    }
    if cast.actors.is_empty() {
        return;
    }
    let active_actor = cast.actors[cast.active];
    // Actors with solid hitboxes or colliders move through physics, so walls stop them.
    for (i, &actor) in cast.actors.iter().enumerate() {
        if i != cast.active {
            stop_actor(world, actor);
        }
    }
    let speed = match cast.starter_player {
        Some((player, speed)) if player == active_actor => speed,
        _ => 96.,
    };
    drive_actor(world, active_actor, movement * speed, dt);
    let listener_pos = world
        .get::<&Transform>(active_actor)
        .ok()
        .map(|t| (t.position.x, t.position.y));
    if let Some((lx, ly)) = listener_pos {
        res.insert(AudioListener2d::from_xy(lx, ly));
    }
}

fn select_actor(world: &mut World, res: &mut Resources) {
    if !res
        .get::<InputState>()
        .is_some_and(|i| i.key_just_pressed(KeyCode::Tab))
    {
        return;
    }
    let Some(cast) = res.get_mut::<Cast>() else {
        return;
    };
    if cast.actors.is_empty() {
        return;
    }
    cast.active = (cast.active + 1) % cast.actors.len();
    let position = world
        .get::<&Transform>(cast.actors[cast.active])
        .ok()
        .map(|t| t.position.truncate());
    if let Some(position) = position {
        for cam in world.query::<&mut Camera2d>().iter() {
            cam.position = position;
        }
    }
}
fn main() {
    const SIZE: UVec2 = UVec2::new(320, 180);
    let mut app = App::new(AppConfig {
        title: "Patina 2D scene".into(),
        viewport: ViewportConfig {
            internal_size: SIZE,
            ..Default::default()
        },
        ..Default::default()
    });
    #[cfg(not(target_family = "wasm"))]
    let smoke_ticks = smoke_ticks_arg();
    #[cfg(target_family = "wasm")]
    let smoke_ticks: Option<u32> = None;

    if smoke_ticks.is_none() {
        app.add_plugin(PlatformPlugin {
            window: WindowConfig {
                initial_size: SIZE * 3,
                ..Default::default()
            },
        });
    }
    app.add_plugin(AssetPlugin {
        base_dir: asset_base_dir(),
    })
    .add_plugin(InputPlugin);
    if smoke_ticks.is_none() {
        app.add_plugin(RenderPlugin::default());
    }
    app.add_plugin(ParticlePlugin)
        .add_plugin(Rig2dPlugin)
        .add_plugin(SplineTerrain2dPlugin)
        .add_plugin(AudioPlugin {
            settings: AudioSettings {
                enabled: smoke_ticks.is_none(),
                ..AudioSettings::default()
            },
        })
        .add_plugin(TilemapPlugin)
        .add_plugin(TextPlugin)
        .add_plugin(engine::render::material::MaterialPlugin)
        .add_plugin(SpriteAnimationPlugin)
        .add_plugin(Physics2dPlugin)
        .add_system(Stage::Startup, begin)
        .add_system(Stage::Update, load)
        .add_system(Stage::Update, select_actor)
        .add_system(Stage::Update, follow_camera)
        .add_system(Stage::Update, talk)
        .add_system(Stage::Update, draw_banner)
        .add_system(Stage::FixedUpdate, run_scripts)
        .add_system(Stage::FixedUpdate, interact)
        .add_system(Stage::FixedUpdate, patrol);
    #[cfg(not(target_family = "wasm"))]
    if let Some(limit) = smoke_ticks {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        if let Some(direction) = smoke_move_arg() {
            app.resources.insert(SmokeMove(direction));
        }
        if std::env::args().any(|a| a == "--smoke-interact") {
            app.resources.insert(SmokeInteract);
        }
        app.run_startup_if_needed();
        loop {
            app.tick_frame_with_dt(std::time::Duration::from_millis(17));
            let ready = app
                .resources
                .get::<Cast>()
                .is_some_and(|c| c.ticks >= limit);
            if ready {
                let hitboxes: usize = app
                    .world
                    .query::<&ColliderParts2d>()
                    .iter()
                    .map(|p| p.0.len())
                    .sum();
                let tilemaps = app.world.query::<&Tilemap>().iter().count();
                let tile_colliders = app.world.query::<&TileCollider2d>().iter().count();
                let actors = app.resources.get::<Cast>().map_or(0, |c| c.actors.len());
                let player = app
                    .resources
                    .get::<Cast>()
                    .and_then(|c| c.starter_player)
                    .and_then(|(p, _)| app.world.get::<&Transform>(p).ok().map(|t| t.position))
                    .map_or_else(|| "none".to_owned(), |p| format!("{},{}", p.x, p.y));
                let sprites = app.world.query::<&engine::render::Sprite>().iter().count();
                let particles = app
                    .resources
                    .get::<engine::render::particles::ParticleSystem>()
                    .map_or(0, |s| s.live_count());
                if (hitboxes > 0 && tilemaps > 0)
                    || app
                        .resources
                        .get::<Cast>()
                        .is_some_and(|c| c.ticks >= limit + 120)
                {
                    println!(
                        "PATINA_AUTHORED_SCENE_READY actors={actors} hitboxes={hitboxes} tilemaps={tilemaps} tile_colliders={tile_colliders} particles={particles} sprites={sprites} player={player}"
                    );
                    return;
                }
            }
            if std::time::Instant::now() >= deadline {
                eprintln!("Timed out waiting for authored scene assets and hitboxes to load");
                std::process::exit(1);
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
    app.run();
}
