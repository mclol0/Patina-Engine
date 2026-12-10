use engine::{
    assets::{AudioAsset, AudioFormat},
    audio::Audio,
    prelude::{AssetServer, Handle},
};
use std::collections::BTreeMap;
pub(super) struct Sounds(BTreeMap<String, Handle<AudioAsset>>);
impl Sounds {
    pub fn new(assets: &mut AssetServer) -> Self {
        let files: [(&str, &[u8]); 3] = [
            (
                "gate-bell",
                include_bytes!("../../../../testdata/timeline/audio/gate-bell.wav"),
            ),
            (
                "stone-step",
                include_bytes!("../../../../testdata/timeline/audio/stone-step.wav"),
            ),
            (
                "gate-latch",
                include_bytes!("../../../../testdata/timeline/audio/gate-latch.wav"),
            ),
        ];
        Self(
            files
                .into_iter()
                .map(|(name, bytes)| {
                    (
                        name.into(),
                        assets.insert(AudioAsset {
                            path: format!("audio/{name}.wav"),
                            format: AudioFormat::Wav,
                            bytes: bytes.to_vec(),
                            loop_meta: None,
                        }),
                    )
                })
                .collect(),
        )
    }
    pub fn play(&self, audio: &mut Audio, cue: &engine::timeline::Cue) {
        engine::cinematics::dispatch_audio(std::slice::from_ref(cue), audio, &self.0).unwrap();
    }
}
