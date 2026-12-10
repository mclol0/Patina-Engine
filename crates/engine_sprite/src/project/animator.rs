//! Silent fixed-tick preview for imported native or PNG scenes. Uses the same cook,
//! clip player, authored frame events and decision machine as the game's fixed update.
use super::{SpriteDocument, preview};
use crate::{
    AnimationEventKind, AnimationPlayer, AnimationSet,
    animator::{self, Controller, Definition, Instance, Snapshot, Value},
    native::{NativeSource, NativeSpriteLibrary},
};
use engine_assets::{AssetServer, Handle, ImageAsset};
use engine_core::digest::sha256_hex;
use engine_scene::sprite_source::{SpriteSource, native};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path, sync::Arc};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cue {
    pub tick: u32,
    pub parameter: String,
    pub value: Input,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Input {
    Bool(bool),
    Int(i32),
    Trigger(Edge),
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Edge {
    Fire,
    Clear,
}
#[derive(Debug, Serialize)]
pub struct Signal {
    pub tick: u32,
    pub kind: &'static str,
    pub clip: String,
    pub frame: Option<usize>,
    pub names: Vec<String>,
}
#[derive(Debug, Serialize)]
pub struct Sample {
    pub state: Snapshot,
    pub clip: String,
    pub frame: usize,
    pub signals: Vec<Signal>,
    pub rect: [u32; 4],
    pub pixels_sha256: String,
}
pub struct Playback {
    pub sample: Sample,
    pub image: ImageAsset,
}
impl SpriteDocument {
    fn player_set(
        &self,
        sheet: &str,
        assets: &mut AssetServer,
    ) -> Result<Handle<AnimationSet>, String> {
        let settings = self.definition().ok_or("missing sprite import settings")?;
        let read = |path: &str, n| self.read_source(path, n);
        if native(self.source()) {
            let file = preview::native_file(self.source(), read, &mut BTreeMap::new())?;
            let mut library = NativeSpriteLibrary::default();
            let input = assets.insert(NativeSource {
                file: Arc::new(file),
                settings: serde_json::from_value(settings).map_err(|e| e.to_string())?,
            });
            library.track(input.clone());
            library.sync(assets);
            return library.animation(&input, sheet).cloned().ok_or_else(|| {
                library
                    .error(&input)
                    .unwrap_or("unknown native sprite sheet")
                    .to_owned()
            });
        }
        if sheet != "merged" {
            return Err("a PNG animator requires the merged sheet".into());
        }
        let recipe = serde_json::from_value(settings).map_err(|e| e.to_string())?;
        let cooked = engine_sprite_import::cook(&recipe, |path| {
            read(path, engine_sprite_import::MAX_SOURCE_BYTES)
        })?;
        let set = crate::png_import::build_animation_set(cooked, assets);
        Ok(assets.insert(set))
    }
}
/// Drives one selected source and reports frame events at the same tick as live gameplay.
/// Inputs are applied before the decision at their tick. Equal-tick inputs retain list order.
pub fn sample(
    root: &Path,
    source: &SpriteSource,
    def: Definition,
    ticks: u32,
    hz: u16,
    inputs: &[Cue],
) -> Result<Playback, String> {
    if !(1..=3600).contains(&ticks) || !(1..=240).contains(&hz) || inputs.len() > 512 {
        return Err("expected 1..3600 ticks, 1..240 Hz and up to 512 inputs".into());
    }
    if inputs.iter().any(|i| i.tick == 0 || i.tick > ticks)
        || inputs.windows(2).any(|p| p[0].tick > p[1].tick)
    {
        return Err("inputs must be in ascending order in the sampled tick range".into());
    }
    let checks: usize = def.transitions.iter().map(|t| 1 + t.conditions.len()).sum();
    if checks.saturating_mul(ticks as usize) > 4_000_000 {
        return Err("animator replay exceeds the decision budget; choose fewer ticks".into());
    }
    let mut state = Instance::new(Controller::new(def)?);
    let mut assets = AssetServer::new("");
    let handle =
        SpriteDocument::open(root, &source.source)?.player_set(&source.sheet, &mut assets)?;
    let set = assets.get(&handle).ok_or("missing cooked animation set")?;
    for (id, s) in &state.controller().definition().states {
        if set.state_clip(&s.clip).is_none() {
            return Err(format!("states.{id} references missing clip {}", s.clip));
        }
    }
    let mut player = AnimationPlayer::new(handle.clone());
    let mut cues = inputs.iter().peekable();
    let mut signals = Vec::new();
    let mut event_bytes = 0;
    for tick in 1..=ticks {
        while let Some(cue) = cues.next_if(|i| i.tick == tick) {
            match &cue.value {
                Input::Bool(v) => state.set(&cue.parameter, Value::Bool(*v))?,
                Input::Int(v) => state.set(&cue.parameter, Value::Int(*v))?,
                Input::Trigger(Edge::Fire) => state.trigger(&cue.parameter)?,
                Input::Trigger(Edge::Clear) => state.clear_trigger(&cue.parameter)?,
            }
        }
        if state.step(player.is_finished()) {
            animator::enter(&mut player, set, state.state());
        }
        player.tick(set, f32::from(hz));
        for e in player.drain_events() {
            let (kind, frame, names) = match e.kind {
                AnimationEventKind::FrameEntered { frame, events, .. } => {
                    ("frame", Some(frame), events)
                }
                AnimationEventKind::Looped => ("loop", None, Vec::new()),
                AnimationEventKind::Finished => ("finished", None, Vec::new()),
            };
            event_bytes +=
                64 + e.clip.len() + names.iter().map(|name| name.len() + 4).sum::<usize>();
            if event_bytes > 192 * 1024 {
                return Err("animator event report exceeds 192 KiB; choose fewer ticks".into());
            }
            signals.push(Signal {
                tick,
                kind,
                frame,
                names,
                clip: e.clip.to_string(),
            });
        }
    }
    let frame = player.current_frame().ok_or("missing current frame")?;
    let r = set.frames()[frame].rect;
    let atlas = assets
        .get(set.frame_image(frame))
        .ok_or("missing sprite page")?;
    let mut rgba8 = Vec::with_capacity((r.width * r.height * 4) as usize);
    for y in r.y..r.y + r.height {
        let start = ((y * atlas.width + r.x) * 4) as usize;
        rgba8.extend_from_slice(&atlas.rgba8[start..start + r.width as usize * 4]);
    }
    let image = ImageAsset {
        width: r.width,
        height: r.height,
        rgba8,
    };
    Ok(Playback {
        sample: Sample {
            state: state.snapshot().clone(),
            clip: player.clip().unwrap_or_default().into(),
            frame,
            signals,
            rect: [r.x, r.y, r.width, r.height],
            pixels_sha256: sha256_hex(&image.rgba8),
        },
        image,
    })
}
