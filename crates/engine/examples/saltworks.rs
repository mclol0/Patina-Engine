//! Artist-authored WGSL materials over a World2d harbour scene. The browser embeds the
//! three shaders; desktop watches identical definition and shader files in its asset root.
use engine::{
    glam::{UVec2, Vec2},
    prelude::*,
    render::{
        Camera2d, PostEffects, RenderPlugin, Sprite,
        material::{MaterialLibrary, MaterialPlugin, Parameter},
    },
};
use std::collections::BTreeMap;
#[path = "common/pixel_canvas.rs"]
mod pixel_canvas;
#[path = "common/pixel_glyphs.rs"]
mod pixel_glyphs;
#[path = "saltworks/view.rs"]
mod view;

const WIDTH: i32 = 400;
const HEIGHT: i32 = 195;
const SIZE: UVec2 = UVec2::new(WIDTH as u32, HEIGHT as u32);
const IDS: [&str; 3] = ["water", "heat", "damage"];

#[cfg(any(target_family = "wasm", test))]
const SHADERS: [(&str, &str); 3] = [
    (
        include_str!("../../../testdata/materials/water.material.json"),
        include_str!("../../../testdata/materials/water.wgsl"),
    ),
    (
        include_str!("../../../testdata/materials/heat.material.json"),
        include_str!("../../../testdata/materials/heat.wgsl"),
    ),
    (
        include_str!("../../../testdata/materials/damage.material.json"),
        include_str!("../../../testdata/materials/damage.wgsl"),
    ),
];

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    Raw,
    #[default]
    Water,
    Heat,
    Damage,
}
impl Mode {
    fn id(self) -> Option<&'static str> {
        match self {
            Self::Raw => None,
            Self::Water => Some("water"),
            Self::Heat => Some("heat"),
            Self::Damage => Some("damage"),
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Raw => "Original",
            Self::Water => "Water",
            Self::Heat => "Heat",
            Self::Damage => "Damage",
        }
    }
    fn overrides(self, tick: u64) -> BTreeMap<String, Parameter> {
        match self {
            Self::Water | Self::Heat => BTreeMap::from([(
                "phase".into(),
                Parameter::Float((tick % 4096) as f32 * 0.06),
            )]),
            _ => BTreeMap::new(),
        }
    }
}
struct Harbor {
    mode: Mode,
    tick: u64,
    frozen: bool,
    axis: i8,
    walker: Entity,
    header: Handle<ImageAsset>,
    displayed: Option<(Mode, u64, bool, Option<String>)>,
}
fn setup(world: &mut World, res: &mut Resources) {
    let assets = res.get_mut::<AssetServer>().unwrap();
    let backdrop = assets.insert(view::landscape());
    let walker = assets.insert(view::actor());
    let header = assets.insert(view::header("Water", 0, false, None));
    world.spawn((
        Sprite::new(backdrop),
        Transform::from_xy(0., 0.),
        RenderLayer::GROUND,
    ));
    let walker = world.spawn((
        Sprite::new(walker).with_pivot(Vec2::new(5., 14.)),
        Transform::from_xy(179., 106.),
        RenderLayer::ACTORS,
    ));
    world.spawn((
        Sprite::new(header.clone()),
        Transform::from_xy(0., 0.),
        RenderLayer::OVERHEAD,
    ));
    world.spawn((Camera2d::new(SIZE.as_vec2() * 0.5),));
    let mut library = MaterialLibrary::default();
    #[cfg(not(target_family = "wasm"))]
    for id in IDS {
        library
            .load(assets, &format!("{id}.material.json"))
            .expect("valid material path");
    }
    #[cfg(target_family = "wasm")]
    for (json, wgsl) in SHADERS {
        let def = serde_json::from_str(json).expect("bundled material");
        library
            .queue(def, wgsl.into(), vec![])
            .expect("valid material definition");
    }
    res.insert(library);
    res.insert(Harbor {
        mode: Mode::Water,
        tick: 0,
        frozen: false,
        axis: 0,
        walker,
        header,
        displayed: None,
    });
}
fn input(_: &mut World, res: &mut Resources) {
    let input = res.get::<InputState>().unwrap();
    let mode = [
        (KeyCode::Digit0, Mode::Raw),
        (KeyCode::Digit1, Mode::Water),
        (KeyCode::Digit2, Mode::Heat),
        (KeyCode::Digit3, Mode::Damage),
    ]
    .into_iter()
    .find(|(k, _)| input.key_just_pressed(*k))
    .map(|(_, v)| v);
    let freeze = input.key_just_pressed(KeyCode::Space);
    let axis = i8::from(input.key_pressed(KeyCode::ArrowRight))
        - i8::from(input.key_pressed(KeyCode::ArrowLeft));
    let game = res.get_mut::<Harbor>().unwrap();
    if let Some(mode) = mode {
        game.mode = mode;
    }
    if freeze {
        game.frozen = !game.frozen;
    }
    game.axis = axis;
}
fn fixed(world: &mut World, res: &mut Resources) {
    let game = res.get_mut::<Harbor>().unwrap();
    if !game.frozen {
        game.tick = game.tick.wrapping_add(1);
    }
    let mut walker = world.get::<&mut Transform>(game.walker).unwrap();
    walker.position.x =
        (walker.position.x + f32::from(game.axis) * 2.).clamp(6., WIDTH as f32 - 6.);
}
fn apply_material(_: &mut World, res: &mut Resources) {
    let mut game = res.remove::<Harbor>().unwrap();
    let library = res.get::<MaterialLibrary>().unwrap();
    let all_ready = IDS.iter().all(|id| library.ready(id));
    let build_count = library.compile_count();
    let mut error = IDS.iter().find_map(|id| {
        library.error(id).or_else(|| {
            library
                .file_error(&format!("{id}.material.json"))
                .map(str::to_owned)
        })
    });
    let params = game.mode.overrides(game.tick);
    let pass = game
        .mode
        .id()
        .filter(|id| library.ready(id))
        .and_then(|id| {
            library
                .pass(id, &params)
                .map_err(|e| {
                    error = Some(e);
                })
                .ok()
        });
    let report = (game.mode, build_count, all_ready, error);
    if game.displayed.as_ref() != Some(&report) {
        if let Some(err) = &report.3 {
            engine::log::warn!("saltworks asset rejected: {err}");
        }
        engine::log::info!(
            "saltworks mode={} ready={} builds={}",
            game.mode.label(),
            all_ready,
            build_count
        );
        let image = view::header(
            game.mode.label(),
            build_count,
            all_ready,
            report.3.as_deref(),
        );
        *res.get_mut::<AssetServer>()
            .unwrap()
            .get_mut(&game.header)
            .unwrap() = image;
        game.displayed = Some(report);
    }
    let effects = res.get_or_insert_default::<PostEffects>();
    effects.passes.clear();
    if let Some((phase, pass)) = pass {
        effects.passes.insert(phase, pass);
    }
    res.insert(game);
}
fn main() {
    #[cfg(not(target_family = "wasm"))]
    let base = std::env::args()
        .nth(1)
        .unwrap_or_else(|| concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/materials").into());
    #[cfg(target_family = "wasm")]
    let base = "assets".into();
    let mut app = App::new(AppConfig {
        title: "Saltworks • Patina materials".into(),
        fixed_hz: 30.,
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
    .add_plugin(AssetPlugin { base_dir: base })
    .add_plugin(InputPlugin)
    .add_plugin(RenderPlugin::default())
    .add_plugin(MaterialPlugin)
    .add_system(Stage::Startup, setup)
    .add_system(Stage::PreUpdate, input)
    .add_system(Stage::FixedUpdate, fixed)
    .add_system(Stage::Update, apply_material);
    app.run();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_three_game_definitions_accept_the_controls_and_wrap_phase() {
        for ((text, _), mode) in SHADERS
            .into_iter()
            .zip([Mode::Water, Mode::Heat, Mode::Damage])
        {
            let def: engine::render::material::MaterialDef = serde_json::from_str(text).unwrap();
            assert_eq!(mode.id(), Some(def.id.as_str()));
            assert!(def.parameters(&mode.overrides(22)).is_ok());
            assert_eq!(mode.overrides(0), mode.overrides(4096));
        }
    }
}
