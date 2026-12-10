//! A keyboard-, gamepad- and assistive-technology-operated retained menu with a real text field.
use engine::{
    audio::{Audio, AudioPlugin, SfxParams, encode_wav},
    glam::UVec2,
    prelude::*,
    render::{Camera2d, RenderPlugin},
    text::{BmFont, FixedGridFont, Font, Fonts, TextPlugin},
    ui::{
        UiEvent, UiPlugin, UiTheme, UiTree,
        accessibility::menu::{Item, MenuDef, MenuSession},
        accessibility::preferences::PlayerPreferences,
    },
};
#[path = "common/pixel_glyphs.rs"]
mod pixel_glyphs;

fn setup(world: &mut World, res: &mut Resources) {
    let size = UVec2::new(96, 60);
    let mut rgba8 = vec![0; 96 * 60 * 4];
    for (index, rows) in pixel_glyphs::GLYPHS.iter().enumerate() {
        let cell = index + 1;
        for (y, row) in rows.iter().enumerate() {
            for x in 0..5 {
                if row & (16 >> x) != 0 {
                    let p = 4 * ((cell / 16 * 10 + y) * 96 + cell % 16 * 6 + x);
                    rgba8[p..p + 4].fill(255);
                }
            }
        }
    }
    let assets = res.get_mut::<AssetServer>().unwrap();
    let image = assets.insert(ImageAsset {
        width: size.x,
        height: size.y,
        rgba8,
    });
    let samples: Vec<_> = (0..24_000)
        .map(|n| {
            let t = n as f32 / 24_000.;
            let u = if t > 0.5 { t - 0.5 } else { t };
            (u * 660. * std::f32::consts::TAU).sin() * (-u * 12.).exp() * 0.12
        })
        .collect();
    let bell = assets.insert(AudioAsset {
        path: "harbor/bell.wav".into(),
        bytes: encode_wav(&samples, 1, 24_000),
        format: AudioFormat::Wav,
        loop_meta: None,
    });
    res.insert(bell);
    let font = BmFont::fixed_grid(&FixedGridFont {
        page: "harbor".into(),
        cell_size: UVec2::new(6, 10),
        columns: 16,
        ..Default::default()
    })
    .unwrap();
    res.get_mut::<Fonts>()
        .unwrap()
        .insert("harbor", Font::new(font, vec![image]));
    let def: MenuDef =
        serde_json::from_str(include_str!("../../../testdata/accessibility/menu.json")).unwrap();
    let session = MenuSession::new(def, res.get_mut::<UiTree>().unwrap()).unwrap();
    let high_contrast = res
        .get::<PlayerPreferences>()
        .is_some_and(|p| p.high_contrast);
    let theme = res.get_mut::<UiTheme>().unwrap();
    theme
        .text_styles
        .entry("access_text".into())
        .or_default()
        .font = "harbor".into();
    session.apply_palette_for(theme, high_contrast);
    res.insert(session);
    world.spawn((Camera2d::new(UVec2::new(320, 180).as_vec2() * 0.5),));
}
fn main() {
    let mut app = App::new(AppConfig {
        title: "Harbor office".into(),
        viewport: ViewportConfig {
            internal_size: UVec2::new(320, 180),
            ..Default::default()
        },
        ..Default::default()
    });
    app.add_plugin(HierarchyPlugin)
        .add_plugin(PlatformPlugin::default())
        .add_plugin(AssetPlugin::default())
        .add_plugin(InputPlugin)
        .add_plugin(RenderPlugin::default())
        .add_plugin(TextPlugin)
        .add_plugin(UiPlugin)
        .add_plugin(AudioPlugin::default());
    let store = engine::core::LocalStorage::new("patina-harbor");
    let prefs = PlayerPreferences::load(&store)
        .expect("read game options")
        .unwrap_or_else(|| PlayerPreferences {
            text_scale: 2,
            reduced_motion: Some(true),
            effects: engine::core::EffectPreferences {
                flash: false,
                ..Default::default()
            },
            ..Default::default()
        });
    prefs.apply(&mut app.resources).expect("apply game options");
    app.add_system(Stage::Startup, setup);
    let mut events = EventReader::<UiEvent>::default();
    app.add_system(Stage::Update, move |_, res| {
        let incoming: Vec<_> = events
            .read(res.events::<UiEvent>().unwrap())
            .cloned()
            .collect();
        let Some(mut menu) = res.remove::<MenuSession>() else {
            return;
        };
        for e in incoming {
            if menu.activate(res.get_mut::<UiTree>().unwrap(), &e) {
                let bell = menu.definition().pages[menu.page()]
                    .items
                    .iter()
                    .any(|i| matches!(i,Item::Caption{cue:Some(c),..} if c=="bell"));
                if bell
                    && let Some(handle) = res.get::<Handle<AudioAsset>>().cloned()
                    && let Some(audio) = res.get_mut::<Audio>()
                {
                    audio.play_sfx(&handle, SfxParams::default());
                }
            }
        }
        res.insert(menu);
    });
    app.run();
}
