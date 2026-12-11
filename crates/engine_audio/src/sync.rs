//! Automatic synchronization between authored `engine.audio_emitter_2d`
//! ([`AudioEmitterConfig2d`]) components and live [`Audio`] voices.

use crate::{Audio, AudioEmitter2d, Bus, SfxParams, VoiceId};
use engine_assets::AssetServer;
use engine_core::{
    AudioBusKind, AudioEmitterConfig2d, AudioListener2d, Entity, GlobalTransform, Resources,
    Transform, World,
};

impl From<AudioBusKind> for Bus {
    fn from(kind: AudioBusKind) -> Self {
        match kind {
            AudioBusKind::Master => Self::Master,
            AudioBusKind::Music => Self::Music,
            AudioBusKind::Sfx => Self::Sfx,
            AudioBusKind::Voice => Self::Voice,
        }
    }
}

struct SyncedAudioEmitter {
    last_config: AudioEmitterConfig2d,
    voice: Option<VoiceId>,
    last_emitter: AudioEmitter2d,
    last_listener: [f32; 3],
}

fn entity_xy(tf: Option<&Transform>, global: Option<&GlobalTransform>) -> [f32; 2] {
    if let Some(t) = tf {
        return [t.position.x, t.position.y];
    }
    if let Some(g) = global {
        let p = g.translation();
        return [p.x, p.y];
    }
    [0.0, 0.0]
}

/// Synchronizes authored [`AudioEmitterConfig2d`] components against the [`Audio`] resource,
/// starting autoplay voices, updating moving 2D spatial emitters against [`AudioListener2d`],
/// and stopping voices when emitters are disabled or removed.
pub fn sync_authored_audio_emitters(world: &mut World, res: &mut Resources) {
    let Some(mut audio) = res.remove::<Audio>() else {
        return;
    };
    let listener = res
        .get::<AudioListener2d>()
        .copied()
        .unwrap_or_default()
        .position;

    // 1. Clean up voices on entities where AudioEmitterConfig2d was removed.
    let mut orphaned = Vec::new();
    for (entity, synced) in world
        .query::<(Entity, &SyncedAudioEmitter)>()
        .without::<&AudioEmitterConfig2d>()
        .iter()
    {
        if let Some(id) = synced.voice {
            audio.stop_voice(id);
        }
        orphaned.push(entity);
    }
    for entity in orphaned {
        let _ = world.remove_one::<SyncedAudioEmitter>(entity);
    }

    // 2. Collect authored emitters in deterministic entity-bit order.
    let mut active: Vec<(Entity, AudioEmitterConfig2d, [f32; 2], bool)> = Vec::new();
    let mut to_stop = Vec::new();
    for (entity, cfg, tf, global, synced) in world
        .query::<(
            Entity,
            &AudioEmitterConfig2d,
            Option<&Transform>,
            Option<&GlobalTransform>,
            Option<&SyncedAudioEmitter>,
        )>()
        .iter()
    {
        if !cfg.enabled || cfg.sound.is_empty() || cfg.validate().is_err() {
            if let Some(s) = synced {
                if let Some(id) = s.voice {
                    audio.stop_voice(id);
                }
                to_stop.push(entity);
            }
            continue;
        }
        let changed = synced.is_none_or(|s| s.last_config != *cfg);
        active.push((entity, cfg.clone(), entity_xy(tf, global), changed));
    }
    for entity in to_stop {
        let _ = world.remove_one::<SyncedAudioEmitter>(entity);
    }

    active.sort_unstable_by_key(|(e, _, _, _)| e.to_bits().get());

    let mut inserts = Vec::new();
    for (entity, cfg, xy, changed) in active {
        let emitter = AudioEmitter2d {
            position: [xy[0], xy[1], cfg.height_offset],
            near_px: cfg.near_px,
            far_px: cfg.far_px,
        };
        if changed {
            if let Ok(prev) = world.get::<&SyncedAudioEmitter>(entity)
                && let Some(old_id) = prev.voice
            {
                audio.stop_voice(old_id);
            }
            let voice = if cfg.autoplay {
                res.get_mut::<AssetServer>().map(|assets| {
                    let handle = assets.load_audio(&cfg.sound);
                    let params = SfxParams {
                        volume: cfg.volume,
                        pitch: cfg.pitch,
                        pitch_variation: cfg.pitch_variation,
                        bus: cfg.bus.into(),
                        max_polyphony: cfg.max_polyphony,
                    };
                    if cfg.spatial {
                        audio.play_sfx_at(&handle, params, emitter, listener)
                    } else {
                        audio.play_sfx(&handle, params)
                    }
                })
            } else {
                None
            };
            inserts.push((
                entity,
                SyncedAudioEmitter {
                    last_config: cfg,
                    voice,
                    last_emitter: emitter,
                    last_listener: listener,
                },
            ));
        } else if let Ok(mut synced) = world.get::<&mut SyncedAudioEmitter>(entity)
            && cfg.spatial
            && (synced.last_emitter != emitter || synced.last_listener != listener)
        {
            if let Some(id) = synced.voice {
                audio.update_emitter(id, emitter, listener);
            }
            synced.last_emitter = emitter;
            synced.last_listener = listener;
        }
    }

    for (entity, synced) in inserts {
        let _ = world.insert_one(entity, synced);
    }

    res.insert(audio);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AudioSettings, encode_wav};

    #[test]
    fn authored_audio_emitter_starts_updates_and_stops_headlessly() {
        let dir = std::env::temp_dir().join(format!("patina-audio-sync-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let wav = encode_wav(&vec![0.25_f32; 4410], 1, 44_100);
        std::fs::write(dir.join("tone.wav"), &wav).unwrap();

        let mut world = World::new();
        let mut res = Resources::new();
        res.insert(AssetServer::new(dir.to_string_lossy().into_owned()));
        res.insert(Audio::new(AudioSettings {
            enabled: false,
            ..Default::default()
        }));
        res.insert(AudioListener2d::from_xy(0.0, 0.0));

        let e = world.spawn((
            Transform::from_xy(16.0, 0.0),
            AudioEmitterConfig2d {
                sound: "tone.wav".into(),
                near_px: 16.0,
                far_px: 128.0,
                ..Default::default()
            },
        ));

        sync_authored_audio_emitters(&mut world, &mut res);
        let voice = world.get::<&SyncedAudioEmitter>(e).unwrap().voice;
        assert!(voice.is_some());

        // Move listener; voice handle persists and updates position without restarting.
        res.insert(AudioListener2d::from_xy(64.0, 0.0));
        sync_authored_audio_emitters(&mut world, &mut res);
        assert_eq!(world.get::<&SyncedAudioEmitter>(e).unwrap().voice, voice);
        assert_eq!(
            world.get::<&SyncedAudioEmitter>(e).unwrap().last_listener,
            [64.0, 0.0, 0.0]
        );

        // Disable emitter; synced tracking is removed cleanly.
        world.get::<&mut AudioEmitterConfig2d>(e).unwrap().enabled = false;
        sync_authored_audio_emitters(&mut world, &mut res);
        assert!(world.get::<&SyncedAudioEmitter>(e).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
