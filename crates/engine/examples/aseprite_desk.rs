//! Browse authored animation, indexed colours, and editable tilemap cells in native Aseprite files.
use engine::{
    glam::UVec2,
    prelude::*,
    render::{Camera2d, RenderPlugin, Sprite},
    scene_sdk::sprite_source::TileSource,
    sprite::{
        AnimationPlayer, SpriteAnimationPlugin,
        native::{NativeSource, NativeSpriteLibrary},
    },
    tilemap::{TileImportState, Tilemap, TilemapPlugin},
};
#[path = "common/pixel_canvas.rs"]
mod pixel_canvas;
#[path = "common/pixel_glyphs.rs"]
mod pixel_glyphs;
use pixel_canvas::PixelCanvas;
const SIZE: UVec2 = UVec2::new(380, 220);
const SOURCES: [&str; 2] = ["layers_and_tags.aseprite", "indexed.aseprite"];
const MAP: &str = "tilemap_external.aseprite";
const TAGS: [&str; 3] = ["T1", "T3", "T2"];
struct Desk {
    files: [Handle<NativeSource>; 2],
    active: usize,
    tag: usize,
    paused: bool,
    swapped: bool,
    entity: Option<Entity>,
    hud: Handle<ImageAsset>,
    last: String,
    bound: Option<(u64, u64, String)>,
}
fn frame(title: &str, mode: &str) -> ImageAsset {
    let mut c = PixelCanvas::new(380, 220, [0; 4]);
    let ink = [223, 231, 212];
    let brass = [220, 180, 114];
    let muted = [149, 174, 160];
    c.rect(10, 8, 360, 1, [97, 123, 106]);
    c.text(14, 16, "Animation desk", 2, ink);
    c.text(14, 43, title, 1, brass);
    c.text(14, 151, mode, 1, muted);
    c.rect(10, 171, 360, 1, [97, 123, 106]);
    c.text(14, 182, "1 Tags   2 Indexed   3 Tiles   T Next tag", 1, ink);
    c.text(14, 198, "Space  Play / pause       P  Palette", 1, ink);
    c.0
}
fn backdrop() -> ImageAsset {
    let mut c = PixelCanvas::new(380, 220, [29, 47, 44, 255]);
    c.rect(10, 58, 360, 85, [19, 32, 30]);
    for y in 60..141 {
        for x in 12..368 {
            let p = if (x / 8 + y / 8) % 2 == 0 {
                [70, 80, 72]
            } else {
                [80, 90, 81]
            };
            c.dot(x, y, p);
        }
    }
    c.0
}
fn setup(world: &mut World, res: &mut Resources) {
    let mut library = res.remove::<NativeSpriteLibrary>().unwrap();
    let server = res.get_mut::<AssetServer>().unwrap();
    let mut manifest = server.manifest().clone();
    manifest
        .files
        .insert("tilemap.aseprite".into(), "tilemap.aseprite".into());
    server.set_manifest(manifest);
    let files = SOURCES.map(|p| library.load(server, p));
    let hud = server.insert(frame("Opening source", ""));
    world.spawn((
        Sprite::new(server.insert(backdrop())),
        Transform::from_xy(0., 0.),
        RenderLayer::PARALLAX_BG,
    ));
    world.spawn((
        Sprite::new(hud.clone()),
        Transform::from_xy(0., 0.),
        RenderLayer::OVERHEAD,
    ));
    world.spawn((Camera2d::new(SIZE.as_vec2() * 0.5),));
    res.insert(library);
    res.insert(Desk {
        files,
        active: 0,
        tag: 0,
        paused: true,
        swapped: false,
        entity: None,
        hud,
        last: String::new(),
        bound: None,
    });
}
fn update(world: &mut World, res: &mut Resources) {
    let mut desk = res.remove::<Desk>().unwrap();
    let key = res.get::<InputState>().unwrap();
    if key.key_just_pressed(KeyCode::Digit1) {
        desk.active = 0;
    }
    if key.key_just_pressed(KeyCode::Digit2) {
        desk.active = 1;
    }
    if key.key_just_pressed(KeyCode::Digit3) {
        desk.active = 2;
    }
    if key.key_just_pressed(KeyCode::KeyT) && desk.active == 0 {
        desk.tag = (desk.tag + 1) % TAGS.len();
    }
    if key.key_just_pressed(KeyCode::Space) {
        desk.paused = !desk.paused;
    }
    let recolor = key.key_just_pressed(KeyCode::KeyP) && desk.active == 1;
    let mut library = res.remove::<NativeSpriteLibrary>().unwrap();
    let assets = res.get_mut::<AssetServer>().unwrap();
    if desk.active == 2 {
        show_map(world, &mut desk, assets);
        res.insert(library);
        res.insert(desk);
        return;
    }
    let source = &desk.files[desk.active];
    if recolor && let Some(file) = assets.get(source) {
        desk.swapped = !desk.swapped;
        let palette = desk.swapped.then(|| {
            let mut p = file.file.frames[0].palette.as_ref().clone();
            for (i, col) in p.iter_mut().enumerate() {
                let t = i as u8;
                col.rgba = [230, 75 + t % 75, 130 + t % 80, col.rgba[3]];
            }
            p
        });
        library.set_palette(source, palette).unwrap();
        library.sync(assets);
    }
    if let Some(error) = library.error(source) {
        if desk.last != error {
            *assets.get_mut(&desk.hud).unwrap() =
                frame("Import failed", &error.chars().take(58).collect::<String>());
            desk.last = error.into();
        }
    } else if let Some(h) = library.animation(source, "merged")
        && let Some(set) = assets.get(h)
    {
        let requested = if desk.active == 0 {
            TAGS[desk.tag]
        } else {
            "default"
        };
        let clip = set.clip(requested).unwrap_or(&set.clips()[0]).name.as_ref();
        let binding = (
            h.id().raw(),
            assets.revision(h).unwrap_or_default(),
            clip.to_owned(),
        );
        if desk.bound.as_ref() != Some(&binding) {
            desk.bound = Some(binding);
            if let Some(old) = desk.entity.take() {
                let _ = world.despawn(old);
            }
            if let Some(sprite) = set.sprite_for_clip(clip) {
                let src = set.frames()[0].source_size;
                let factor = (80 / src.max_element()).clamp(1, 5) as f32;
                let x = (SIZE.x as f32 - src.x as f32 * factor) * 0.5;
                let y = 100. - src.y as f32 * factor * 0.5;
                let mut transform = Transform::from_xy(x, y);
                transform.scale.x = factor;
                transform.scale.y = factor;
                desk.entity = Some(world.spawn((
                    sprite,
                    transform,
                    RenderLayer::ACTORS,
                    AnimationPlayer::new(h.clone()).with_clip(clip),
                )));
            }
        }
        if let Some(id) = desk.entity {
            let mut p = world.get::<&mut AnimationPlayer>(id).unwrap();
            p.paused = desk.paused;
            let index = p
                .current_frame()
                .unwrap_or_else(|| set.clip(clip).unwrap().from);
            let duration = set.frame(index).unwrap().duration_ms;
            let state = format!(
                "{}  /  {} ms  /  Frame {}  /  {}",
                clip,
                duration,
                index + 1,
                if desk.paused { "Paused" } else { "Playing" }
            );
            let title = if desk.active == 0 {
                "layers_and_tags.aseprite"
            } else if desk.swapped {
                "indexed.aseprite  /  Rose palette"
            } else {
                "indexed.aseprite  /  Source palette"
            };
            let stamp = format!("{title} {state}");
            if desk.last != stamp {
                *assets.get_mut(&desk.hud).unwrap() = frame(title, &state);
                desk.last = stamp;
            }
        }
    }
    res.insert(library);
    res.insert(desk);
}
fn show_map(world: &mut World, desk: &mut Desk, assets: &mut AssetServer) {
    let id = if let Some(id) = desk.entity
        && world.get::<&TileSource>(id).is_ok()
    {
        id
    } else {
        if let Some(old) = desk.entity.take() {
            let _ = world.despawn(old);
        }
        let id = world.spawn((
            TileSource {
                source: MAP.into(),
                frame: 0,
                include_hidden: false,
            },
            Transform::from_xy(174., 84.),
        ));
        desk.entity = Some(id);
        desk.bound = None;
        id
    };
    let state = if let Ok(binding) = world.get::<&TileImportState>(id)
        && let Some(error) = &binding.error
    {
        error.chars().take(58).collect()
    } else if let Ok(map) = world.get::<&Tilemap>(id) {
        let cells: usize = map
            .layers()
            .iter()
            .flat_map(|l| &l.chunks)
            .map(|c| c.len())
            .sum();
        format!(
            "{} layers  /  {} cells  /  {} chunks",
            map.layers().len(),
            cells,
            map.chunk_count()
        )
    } else {
        String::from("Loading linked tilesets")
    };
    if desk.last != state {
        *assets.get_mut(&desk.hud).unwrap() = frame(MAP, &state);
        desk.last = state;
    }
}
fn main() {
    let mut app = App::new(AppConfig {
        title: "Animation desk".into(),
        viewport: ViewportConfig {
            internal_size: SIZE,
            ..Default::default()
        },
        ..Default::default()
    });
    #[cfg(not(target_arch = "wasm32"))]
    let root = std::env::var("PATINA_ASEPRITE_ROOT").unwrap_or_else(|_| "testdata/aseprite".into());
    #[cfg(target_arch = "wasm32")]
    let root = "assets".to_owned();
    app.add_plugin(PlatformPlugin {
        window: WindowConfig {
            initial_size: SIZE * 2,
            ..Default::default()
        },
    })
    .add_plugin(AssetPlugin { base_dir: root })
    .add_plugin(InputPlugin)
    .add_plugin(RenderPlugin::default())
    .add_plugin(TilemapPlugin)
    .add_plugin(SpriteAnimationPlugin)
    .add_system(Stage::Startup, setup)
    .add_system(Stage::PostUpdate, update);
    app.run();
}
