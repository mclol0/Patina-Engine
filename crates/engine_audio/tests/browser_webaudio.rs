//! Browser driver for tools/audio_verify/webaudio.mjs. Runs the public plugins and
//! application loop with two separately loaded handles for the same mono Vorbis fixture.
#![cfg(target_family = "wasm")]

use engine_assets::{AssetPlugin, AssetServer};
use engine_audio::{
    Audio, AudioEmitter2d, AudioPlugin, AudioSettings, AudioStatus, Fade, SfxParams,
};
use engine_core::{App, AppConfig, Stage};
use engine_platform::PlatformPlugin;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_name = nextAudioAction)]
    fn next_action() -> String;
    #[wasm_bindgen(js_name = reportAudio)]
    fn report(
        action: &str,
        status: &str,
        bytes: usize,
        cap: usize,
        streamed: bool,
        first_resident: bool,
        second_resident: bool,
        voices: u32,
    );
}

fn emitter(x: f32) -> AudioEmitter2d {
    AudioEmitter2d {
        position: [x, 0., 0.],
        near_px: 0.,
        far_px: 100.,
    }
}

#[wasm_bindgen]
pub fn start() {
    let mut app = App::new(AppConfig::default());
    app.add_plugin(PlatformPlugin::default());
    app.add_plugin(AssetPlugin::default());
    app.add_plugin(AudioPlugin {
        settings: AudioSettings {
            // The fixture contains 50,715 mono frames. One decoded f32 clip fits.
            max_decoded_bytes: 210_000,
            ..Default::default()
        },
    });
    let assets = app.resources.get_mut::<AssetServer>().unwrap();
    let first = assets.load_audio("first.ogg");
    let second = assets.load_audio("second.ogg");
    let mut voice = None;
    app.resources
        .get_mut::<Audio>()
        .unwrap()
        .set_music(&first, Fade::NONE);
    app.add_system(Stage::Update, move |_, res| {
        let action = next_action();
        if action == "unload" {
            assert!(res.get_mut::<AssetServer>().unwrap().unload(first.id()));
        }
        let audio = res.get_mut::<Audio>().unwrap();
        let listener = [0.; 3];
        match action.as_str() {
            "left" => {
                audio.stop_all();
                voice =
                    Some(audio.play_sfx_at(&first, SfxParams::default(), emitter(-25.), listener));
            }
            "right" => audio.update_emitter(voice.unwrap(), emitter(25.), listener),
            "distant" => audio.update_emitter(voice.unwrap(), emitter(75.), listener),
            "play_second" => {
                audio.play_sfx(&second, SfxParams::default());
            }
            "stop" => audio.stop_all(),
            "unload" | "" => {}
            _ => panic!("unknown browser action {action}"),
        }
        report(
            &action,
            match audio.status() {
                AudioStatus::Locked => "locked",
                AudioStatus::Running { channels: 2, .. } => "stereo",
                _ => "unavailable",
            },
            audio.resident_decoded_bytes(),
            audio.settings().max_decoded_bytes,
            audio.is_music_ready(&first),
            audio.is_ready(&first),
            audio.is_ready(&second),
            audio.active_voices(),
        );
    });
    app.run();
}
