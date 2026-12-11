//! A click-to-inspect town day. The window and the SDK preview replay the same town.
use engine::{
    ai::town::{GUARD, RESIDENT, TownDay},
    glam::{UVec2, Vec2},
    prelude::*,
    render::{Camera2d, RenderPlugin, Sprite, ViewportLayout},
};
#[path = "common/pixel_canvas.rs"]
mod pixel_canvas;
#[path = "common/pixel_glyphs.rs"]
mod pixel_glyphs;
#[path = "town_day/view.rs"]
mod view;

const WIDTH: i32 = 530;
const HEIGHT: i32 = 292;
const LEFT: i32 = 8;
const TOP: i32 = 43;
const PANEL_X: i32 = 320;
const SIZE: UVec2 = UVec2::new(WIDTH as u32, HEIGHT as u32);

struct Screen {
    town: TownDay,
    base: view::Sheet,
    image: Handle<ImageAsset>,
    selected: u64,
    paused: bool,
    single_step: bool,
    dirty: bool,
}
fn viewport() -> ViewportConfig {
    ViewportConfig {
        internal_size: SIZE,
        scaling_mode: ScalingMode::Letterbox,
        ..Default::default()
    }
}

fn setup(world: &mut World, res: &mut Resources) {
    let mut town = TownDay::new().expect("bundled town and brains");
    town.step().expect("initial fixed tick");
    let base = view::backdrop();
    let assets = res.get_mut::<AssetServer>().unwrap();
    let image = assets.insert(view::frame(&base, &town, RESIDENT, false));
    world.spawn((
        Sprite::new(image.clone()),
        Transform::from_xy(0., 0.),
        RenderLayer::GROUND,
    ));
    world.spawn((Camera2d::new(SIZE.as_vec2() * 0.5),));
    res.get_or_insert_default::<ActionMap>()
        .add_binding("inspect_npc", InputBinding::Mouse("Left".into()));
    res.insert(Screen {
        town,
        base,
        image,
        selected: RESIDENT,
        paused: false,
        single_step: false,
        dirty: false,
    });
}

/// Adjust cursor coordinates for the actual window aperture, including fractional downscaling.
fn pick(town: &TownDay, layout: ViewportLayout, physical: Vec2) -> Option<u64> {
    let uv = (physical - layout.dst_origin.as_vec2()) / layout.dst_size.as_vec2();
    if !uv.cmpge(Vec2::ZERO).all() || !uv.cmplt(Vec2::ONE).all() {
        return None;
    }
    let logical = uv * layout.logical_size.as_vec2() - Vec2::new(LEFT as f32, TOP as f32);
    [GUARD, RESIDENT]
        .into_iter()
        .filter_map(|id| {
            let point = town.pixel(id).unwrap().0;
            let offset = logical - Vec2::new(point[0] as f32, point[1] as f32 - 5.);
            (offset.x.abs() <= 9. && offset.y.abs() <= 10.).then_some((offset.length_squared(), id))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
        .map(|(_, id)| id)
}
fn input(_: &mut World, res: &mut Resources) {
    let state = res.get::<InputState>().unwrap();
    let tab = state.key_just_pressed(KeyCode::Tab);
    let pause = state.key_just_pressed(KeyCode::Space);
    let step = state.key_just_pressed(KeyCode::Period);
    let reset = state.key_just_pressed(KeyCode::KeyR);
    let click = state.action_just_pressed(res.get::<ActionMap>().unwrap(), "inspect_npc");
    let point = state.cursor_position();
    let layout = res
        .get::<WindowResource>()
        .map(|w| ViewportLayout::compute(&viewport(), w.physical_size));
    let screen = res.get_mut::<Screen>().unwrap();
    if reset {
        screen.town = TownDay::new().unwrap();
        screen.town.step().unwrap();
    }
    if tab {
        screen.selected = if screen.selected == GUARD {
            RESIDENT
        } else {
            GUARD
        };
    }
    if click && let Some(actor) = layout.and_then(|l| pick(&screen.town, l, point)) {
        screen.selected = actor;
    }
    if pause {
        screen.paused = !screen.paused;
    }
    if step {
        screen.paused = true;
        screen.single_step = true;
    }
    screen.dirty |= tab || click || pause || reset;
}
fn simulate(_: &mut World, res: &mut Resources) {
    let s = res.get_mut::<Screen>().unwrap();
    if s.single_step || !s.paused {
        s.town.step().expect("valid authored town actions");
        s.dirty |= s.single_step || s.town.tick().is_multiple_of(3);
        s.single_step = false;
    }
}
fn present(_: &mut World, res: &mut Resources) {
    let s = res.get_mut::<Screen>().unwrap();
    if !s.dirty {
        return;
    }
    s.dirty = false;
    let (handle, img) = (
        s.image.clone(),
        view::frame(&s.base, &s.town, s.selected, s.paused),
    );
    *res.get_mut::<AssetServer>()
        .unwrap()
        .get_mut(&handle)
        .unwrap() = img;
}

#[cfg(feature = "profiling")]
#[path = "common/frame_budget.rs"]
mod frame_budget;
fn main() {
    let mut app = App::new(AppConfig {
        title: "Bracken Square • Patina town AI".into(),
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
    .add_system(Stage::Startup, setup)
    .add_system(Stage::PreUpdate, input)
    .add_named_system(Stage::FixedUpdate, "town.decide_and_move", simulate)
    .add_system(Stage::Update, present);
    #[cfg(feature = "profiling")]
    frame_budget::install(&mut app, "town_day", &["town.decide_and_move"]);
    app.run();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn picking_selects_each_moving_npc_through_letterboxed_and_small_apertures() {
        let mut town = TownDay::new().unwrap();
        for _ in 0..225 {
            town.step().unwrap();
        }
        for size in [SIZE * 2, UVec2::new(1200, 750), UVec2::new(318, 241)] {
            let layout = ViewportLayout::compute(&viewport(), size);
            for id in [GUARD, RESIDENT] {
                let [x, y] = town.pixel(id).unwrap().0;
                let pos = Vec2::new((x + LEFT) as f32, (y + TOP - 5) as f32) / SIZE.as_vec2();
                let physical = layout.dst_origin.as_vec2() + pos * layout.dst_size.as_vec2();
                assert_eq!(pick(&town, layout, physical), Some(id));
            }
            assert_eq!(pick(&town, layout, Vec2::splat(-5.)), None);
        }
    }
}
