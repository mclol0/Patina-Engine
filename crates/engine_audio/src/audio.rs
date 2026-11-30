//! The [`Audio`] resource: the game-facing API. It tracks decoded sounds, queues plays until
//! their sound is decoded, resolves music states, and forwards [`MixerCommand`]s to the
//! output backend.

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use engine_assets::{
    AssetEvent, AssetLoadState, AssetServer, AudioAsset, AudioFormat, AudioLoopMeta, Handle,
};
use engine_core::{EventReader, Resources, Time};

use crate::AudioSettings;
use crate::mixer::MixerCommand;
use crate::output::OutputLink;
use crate::sound::{AudioError, Sound, decode_audio};
use crate::types::{
    AudioStatus, Bus, BusVolumes, Fade, MusicCue, SfxParams, StingerParams, VoiceId,
};

/// SFX requested before their sound was decoded are dropped after this long.
const SFX_QUEUE_SECS: f64 = 0.25;
/// Stingers requested before their sound was decoded are dropped after this long.
const STINGER_QUEUE_SECS: f64 = 1.0;

enum SoundSlot {
    Decoding,
    Ready(Arc<Sound>),
    Failed,
}

#[derive(Debug, Clone, Copy)]
enum PendingKind {
    Sfx {
        id: VoiceId,
        gain: f32,
        pitch: f32,
        bus: Bus,
        max_polyphony: u32,
    },
    Music {
        fade_secs: f32,
    },
    Stinger {
        gain: f32,
        duck_to: f32,
        bus: Bus,
    },
}

impl PendingKind {
    fn command(self, sound: Arc<Sound>, key: u64) -> MixerCommand {
        match self {
            Self::Sfx {
                id,
                gain,
                pitch,
                bus,
                max_polyphony,
            } => MixerCommand::PlaySfx {
                id,
                sound,
                key,
                gain,
                pitch,
                bus,
                max_polyphony,
            },
            Self::Music { fade_secs } => MixerCommand::PlayMusic {
                sound,
                fade_secs,
                gain: 1.0,
            },
            Self::Stinger { gain, duck_to, bus } => MixerCommand::PlayStinger {
                sound,
                gain,
                duck_to,
                bus,
            },
        }
    }

    fn expired(self, age_secs: f64) -> bool {
        match self {
            Self::Sfx { .. } => age_secs > SFX_QUEUE_SECS,
            Self::Stinger { .. } => age_secs > STINGER_QUEUE_SECS,
            Self::Music { .. } => false,
        }
    }
}

struct PendingPlay {
    handle: Handle<AudioAsset>,
    kind: PendingKind,
    requested_at: f64,
}

struct DecodeJob {
    key: u64,
    bytes: Vec<u8>,
    format: AudioFormat,
    meta: Option<AudioLoopMeta>,
}

struct DecodeDone {
    key: u64,
    result: Result<Sound, AudioError>,
}

impl DecodeJob {
    fn run(self) -> DecodeDone {
        DecodeDone {
            key: self.key,
            result: decode_audio(&self.bytes, self.format, self.meta.as_ref()),
        }
    }
}

/// Decodes off the audio thread: on a background worker natively, inline on the web
/// (wasm has no threads; stream-decoding music on the web, ENGINE_REQUESTS #22, is deferred).
#[derive(Default)]
struct Decoder {
    #[cfg(not(target_arch = "wasm32"))]
    worker: Option<(
        std::sync::mpsc::Sender<DecodeJob>,
        std::sync::Mutex<std::sync::mpsc::Receiver<DecodeDone>>,
    )>,
    done: Vec<DecodeDone>,
}

impl Decoder {
    #[cfg(not(target_arch = "wasm32"))]
    fn submit(&mut self, job: DecodeJob) {
        if self.worker.is_none() {
            let (job_tx, job_rx) = std::sync::mpsc::channel::<DecodeJob>();
            let (done_tx, done_rx) = std::sync::mpsc::channel::<DecodeDone>();
            let spawned = std::thread::Builder::new()
                .name("engine-audio-decode".to_owned())
                .spawn(move || {
                    for job in job_rx {
                        if done_tx.send(job.run()).is_err() {
                            break;
                        }
                    }
                });
            match spawned {
                Ok(_) => self.worker = Some((job_tx, std::sync::Mutex::new(done_rx))),
                Err(error) => {
                    log::warn!(
                        "engine_audio: decode thread unavailable ({error}); decoding inline"
                    );
                }
            }
        }
        let job = match &self.worker {
            Some((tx, _)) => match tx.send(job) {
                Ok(()) => return,
                Err(std::sync::mpsc::SendError(job)) => {
                    self.worker = None;
                    job
                }
            },
            None => job,
        };
        self.done.push(job.run());
    }

    #[cfg(target_arch = "wasm32")]
    fn submit(&mut self, job: DecodeJob) {
        self.done.push(job.run());
    }

    fn drain(&mut self) -> Vec<DecodeDone> {
        #[cfg_attr(target_arch = "wasm32", allow(unused_mut))]
        let mut out = std::mem::take(&mut self.done);
        #[cfg(not(target_arch = "wasm32"))]
        if let Some((_, rx)) = &self.worker
            && let Ok(rx) = rx.lock()
        {
            out.extend(rx.try_iter());
        }
        out
    }
}

/// The game-facing audio API, inserted as a resource by [`AudioPlugin`](crate::AudioPlugin).
///
/// Sounds are `Handle<AudioAsset>`s from the `AssetServer`. They are decoded as soon as they
/// load (off the audio thread), so playing them later has no decode cost. Calls made before a
/// sound is decoded are queued: SFX are dropped if the sound is not ready within ~250 ms
/// (stingers ~1 s), music always starts once ready.
///
/// ```ignore
/// audio.play_sfx(&blip, SfxParams { pitch_variation: 0.5, ..SfxParams::default() });
/// audio.define_music_state("calm", calm_track);
/// audio.set_music("calm", Fade::DEFAULT);
/// ```
pub struct Audio {
    settings: AudioSettings,
    volumes: BusVolumes,
    out: OutputLink,
    decoder: Decoder,
    sounds: HashMap<u64, SoundSlot>,
    pending: Vec<PendingPlay>,
    music_states: HashMap<String, Handle<AudioAsset>>,
    current_music: Option<MusicCue>,
    next_voice: u64,
    rng: u32,
    clock: f64,
}

impl fmt::Debug for Audio {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Audio")
            .field("status", &self.status())
            .field("volumes", &self.volumes)
            .field("sounds", &self.sounds.len())
            .field("pending", &self.pending.len())
            .field("current_music", &self.current_music)
            .finish_non_exhaustive()
    }
}

impl Audio {
    /// Creates the front-end and opens the default output (unless `settings.enabled` is
    /// `false`). Never panics: without a device it runs silently ([`AudioStatus::Silent`]).
    pub fn new(settings: AudioSettings) -> Self {
        let out = if settings.enabled {
            OutputLink::open(settings.max_voices.max(1))
        } else {
            OutputLink::silent()
        };
        Self::with_output(settings, out)
    }

    pub(crate) fn with_output(settings: AudioSettings, out: OutputLink) -> Self {
        let volumes = settings.bus_volumes;
        let audio = Self {
            settings,
            volumes,
            out,
            decoder: Decoder::default(),
            sounds: HashMap::new(),
            pending: Vec::new(),
            music_states: HashMap::new(),
            current_music: None,
            next_voice: 1,
            rng: 0x9E37_79B9,
            clock: 0.0,
        };
        for bus in Bus::ALL {
            audio
                .out
                .send(MixerCommand::SetBusGain(bus, sanitize(volumes.get(bus))));
        }
        audio
    }

    /// Plays a one-shot sound effect and returns its voice id. Pitch variation draws a random
    /// offset in `±params.pitch_variation` semitones.
    pub fn play_sfx(&mut self, sound: &Handle<AudioAsset>, params: SfxParams) -> VoiceId {
        let id = VoiceId(self.next_voice);
        self.next_voice += 1;
        let variation = params.pitch_variation.abs();
        let semitones = if variation > 0.0 && variation.is_finite() {
            (self.random_unit() * 2.0 - 1.0) * variation
        } else {
            0.0
        };
        let pitch = sanitize_or(params.pitch, 1.0) * 2f32.powf(semitones / 12.0);
        self.start_or_queue(
            sound,
            PendingKind::Sfx {
                id,
                gain: sanitize(params.volume),
                pitch,
                bus: params.bus,
                max_polyphony: params.max_polyphony.max(1),
            },
        );
        id
    }

    /// Stops a voice started with [`play_sfx`](Self::play_sfx) (or cancels it if still queued).
    pub fn stop_voice(&mut self, id: VoiceId) {
        self.pending
            .retain(|p| !matches!(p.kind, PendingKind::Sfx { id: pid, .. } if pid == id));
        self.out.send(MixerCommand::StopVoice(id));
    }

    /// Changes the music: a named state, a track, or [`MusicCue::Silence`], crossfading with an
    /// equal-power curve over `fade`. Asking for the cue that is already current does nothing;
    /// an unknown state name is ignored with a warning.
    pub fn set_music(&mut self, cue: impl Into<MusicCue>, fade: Fade) {
        let cue = cue.into();
        if self.current_music.as_ref() == Some(&cue) {
            return;
        }
        let fade_secs = sanitize(fade.secs);
        let track = match &cue {
            MusicCue::Silence => None,
            MusicCue::Track(track) => Some(track.clone()),
            MusicCue::State(name) => match self.music_states.get(name) {
                Some(track) => Some(track.clone()),
                None => {
                    log::warn!("engine_audio: unknown music state {name:?}");
                    return;
                }
            },
        };
        self.pending
            .retain(|p| !matches!(p.kind, PendingKind::Music { .. }));
        match track {
            Some(track) => self.start_or_queue(&track, PendingKind::Music { fade_secs }),
            None => self.out.send(MixerCommand::StopMusic { fade_secs }),
        }
        self.current_music = Some(cue);
    }

    /// Registers (or replaces) a named music state for [`set_music`](Self::set_music).
    pub fn define_music_state(&mut self, name: impl Into<String>, track: Handle<AudioAsset>) {
        self.music_states.insert(name.into(), track);
    }

    /// Plays a stinger: a one-shot that ducks the music to `params.duck_to` while it plays.
    pub fn play_stinger(&mut self, sound: &Handle<AudioAsset>, params: StingerParams) {
        self.start_or_queue(
            sound,
            PendingKind::Stinger {
                gain: sanitize(params.volume),
                duck_to: sanitize_or(params.duck_to, 1.0).min(1.0),
                bus: params.bus,
            },
        );
    }

    /// Sets a bus volume (linear gain, clamped to `>= 0`).
    pub fn set_bus_volume(&mut self, bus: Bus, volume: f32) {
        let volume = sanitize(volume);
        self.volumes.set(bus, volume);
        self.out.send(MixerCommand::SetBusGain(bus, volume));
    }

    /// Current volume of `bus`.
    pub fn bus_volume(&self, bus: Bus) -> f32 {
        self.volumes.get(bus)
    }

    /// Stops every voice and the music, and drops queued plays.
    pub fn stop_all(&mut self) {
        self.pending.clear();
        self.current_music = None;
        self.out.send(MixerCommand::StopAll);
    }

    /// State of the output device.
    pub fn status(&self) -> AudioStatus {
        self.out.status()
    }

    /// The last music cue passed to [`set_music`](Self::set_music), if any.
    pub fn current_music(&self) -> Option<&MusicCue> {
        self.current_music.as_ref()
    }

    /// Voices the mixer is playing (updated by the audio thread; `0` when silent).
    pub fn active_voices(&self) -> u32 {
        self.out.active_voices()
    }

    /// The settings this front-end was created with.
    pub fn settings(&self) -> &AudioSettings {
        &self.settings
    }

    /// The configured default music fade (`AudioSettings::default_fade`).
    pub fn default_fade(&self) -> Fade {
        self.settings.default_fade
    }

    /// Whether `sound` is decoded and ready to play without queueing.
    pub fn is_ready(&self, sound: &Handle<AudioAsset>) -> bool {
        matches!(
            self.sounds.get(&sound.id().raw()),
            Some(SoundSlot::Ready(_))
        )
    }

    /// Per-frame work (run by `AudioPlugin` in `Stage::Update`): decodes newly loaded or
    /// modified sounds, collects finished decodes and starts queued plays.
    pub fn update(&mut self, res: &Resources, reader: &mut EventReader<AssetEvent<AudioAsset>>) {
        if let Some(time) = res.get::<Time>() {
            self.clock += f64::from(time.delta_secs());
        }
        let assets = res.get::<AssetServer>();
        if let Some(events) = res.events::<AssetEvent<AudioAsset>>() {
            for event in reader.read(events) {
                match event {
                    AssetEvent::Loaded(handle) | AssetEvent::Modified(handle) => {
                        if let Some(assets) = assets {
                            self.request_decode(handle, assets, true);
                        }
                    }
                    AssetEvent::Unloaded(id) => {
                        self.sounds.remove(&id.raw());
                    }
                    AssetEvent::Failed { handle, error } => {
                        log::warn!("engine_audio: audio asset failed to load: {error}");
                        self.sounds.insert(handle.id().raw(), SoundSlot::Failed);
                    }
                }
            }
        }
        if let Some(assets) = assets {
            let unrequested: Vec<Handle<AudioAsset>> = self
                .pending
                .iter()
                .filter(|p| !self.sounds.contains_key(&p.handle.id().raw()))
                .map(|p| p.handle.clone())
                .collect();
            for handle in unrequested {
                self.request_decode(&handle, assets, false);
            }
        }
        self.collect_decodes();
        self.flush_pending();
    }

    fn request_decode(&mut self, handle: &Handle<AudioAsset>, assets: &AssetServer, force: bool) {
        let key = handle.id().raw();
        if !force && self.sounds.contains_key(&key) {
            return;
        }
        match assets.get(handle) {
            Some(asset) => {
                self.sounds.insert(key, SoundSlot::Decoding);
                self.decoder.submit(DecodeJob {
                    key,
                    bytes: asset.bytes.clone(),
                    format: asset.format,
                    meta: asset.loop_meta.clone(),
                });
            }
            None => {
                if let AssetLoadState::Failed(error) = assets.state(handle) {
                    log::warn!("engine_audio: audio asset failed to load: {error}");
                    self.sounds.insert(key, SoundSlot::Failed);
                }
            }
        }
    }

    fn collect_decodes(&mut self) {
        for done in self.decoder.drain() {
            let slot = match done.result {
                Ok(sound) => SoundSlot::Ready(Arc::new(sound)),
                Err(error) => {
                    log::warn!("engine_audio: cannot decode sound: {error}");
                    SoundSlot::Failed
                }
            };
            self.sounds.insert(done.key, slot);
        }
    }

    fn start_or_queue(&mut self, handle: &Handle<AudioAsset>, kind: PendingKind) {
        let key = handle.id().raw();
        match self.sounds.get(&key) {
            Some(SoundSlot::Ready(sound)) => {
                let cmd = kind.command(Arc::clone(sound), key);
                self.out.send(cmd);
            }
            Some(SoundSlot::Failed) => {}
            Some(SoundSlot::Decoding) | None => self.pending.push(PendingPlay {
                handle: handle.clone(),
                kind,
                requested_at: self.clock,
            }),
        }
    }

    fn flush_pending(&mut self) {
        if self.pending.is_empty() {
            return;
        }
        let pending = std::mem::take(&mut self.pending);
        for play in pending {
            let key = play.handle.id().raw();
            match self.sounds.get(&key) {
                Some(SoundSlot::Ready(sound)) => {
                    let cmd = play.kind.command(Arc::clone(sound), key);
                    self.out.send(cmd);
                }
                Some(SoundSlot::Failed) => {}
                _ if play.kind.expired(self.clock - play.requested_at) => {}
                _ => self.pending.push(play),
            }
        }
    }

    /// xorshift32 in `[0, 1)`; deterministic per front-end.
    fn random_unit(&mut self) -> f32 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng = x;
        (x >> 8) as f32 / (1u32 << 24) as f32
    }

    #[cfg(test)]
    pub(crate) fn pending_len(&self) -> usize {
        self.pending.len()
    }

    #[cfg(test)]
    pub(crate) fn advance_clock(&mut self, secs: f64) {
        self.clock += secs;
    }
}

fn sanitize(v: f32) -> f32 {
    if v.is_finite() { v.max(0.0) } else { 0.0 }
}

fn sanitize_or(v: f32, fallback: f32) -> f32 {
    if v.is_finite() && v > 0.0 {
        v
    } else if v == 0.0 {
        0.0
    } else {
        fallback
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{self, Receiver};
    use std::time::{Duration, Instant};

    use super::*;
    use crate::mixer::Mixer;
    use crate::sound::encode_wav;

    fn wav_asset(value: f32, frames: usize, rate: u32) -> AudioAsset {
        AudioAsset {
            path: "proc/test.wav".to_owned(),
            format: AudioFormat::Wav,
            bytes: encode_wav(&vec![value; frames], 1, rate),
            loop_meta: None,
        }
    }

    /// Front-end wired to a test channel, plus resources holding an `AssetServer`.
    fn setup() -> (Audio, Receiver<MixerCommand>, Resources, AssetServer) {
        let (tx, rx) = mpsc::channel();
        let audio = Audio::with_output(AudioSettings::default(), OutputLink::with_sender(tx));
        // Initial bus volumes are sent first.
        let initial: Vec<_> = rx.try_iter().collect();
        assert_eq!(initial.len(), 4);
        (audio, rx, Resources::new(), AssetServer::new(""))
    }

    /// Pumps asset events and runs `update` until `done` or a timeout (the native decoder
    /// runs on a worker thread).
    fn run_until(
        audio: &mut Audio,
        res: &mut Resources,
        server: &mut AssetServer,
        reader: &mut EventReader<AssetEvent<AudioAsset>>,
        mut done: impl FnMut(&Audio) -> bool,
    ) {
        let start = Instant::now();
        loop {
            server.pump(res);
            let owned = std::mem::replace(server, AssetServer::new(""));
            res.insert(owned);
            audio.update(res, reader);
            *server = res.remove::<AssetServer>().unwrap();
            if done(audio) {
                return;
            }
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "timed out waiting for the decoder"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn queued_sfx_plays_once_decoded_and_reaches_the_mixer() {
        let (mut audio, rx, mut res, mut server) = setup();
        let mut reader = EventReader::default();
        let blip = server.insert(wav_asset(0.5, 100, 1_000));
        let id = audio.play_sfx(&blip, SfxParams::default());
        assert_eq!(audio.pending_len(), 1);
        assert!(!audio.is_ready(&blip));
        run_until(&mut audio, &mut res, &mut server, &mut reader, |a| {
            a.pending_len() == 0
        });
        assert!(audio.is_ready(&blip));
        let cmds: Vec<_> = rx.try_iter().collect();
        assert_eq!(cmds.len(), 1);
        let MixerCommand::PlaySfx {
            id: cmd_id,
            ref sound,
            key,
            bus,
            ..
        } = cmds[0]
        else {
            panic!("expected PlaySfx, got {:?}", cmds[0]);
        };
        assert_eq!((cmd_id, key, bus), (id, blip.id().raw(), Bus::Sfx));
        assert_eq!(sound.frames(), 100);

        // The command drives a real mixer.
        let mut mixer = Mixer::new(1_000, 2, 8);
        for cmd in cmds {
            mixer.apply(cmd);
        }
        let mut out = vec![0.0; 20];
        mixer.render(&mut out);
        assert!(out.iter().all(|&s| (s - 0.5).abs() < 1e-4));

        // Ready sounds play immediately, with pitch variation inside the range.
        audio.play_sfx(
            &blip,
            SfxParams {
                pitch_variation: 2.0,
                volume: 0.25,
                ..SfxParams::default()
            },
        );
        match rx.try_recv().unwrap() {
            MixerCommand::PlaySfx { pitch, gain, .. } => {
                assert!(pitch >= 2f32.powf(-2.0 / 12.0) - 1e-6);
                assert!(pitch <= 2f32.powf(2.0 / 12.0) + 1e-6);
                assert_eq!(gain, 0.25);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn music_states_crossfade_and_repeat_cues_are_ignored() {
        let (mut audio, rx, mut res, mut server) = setup();
        let mut reader = EventReader::default();
        let calm = server.insert(wav_asset(0.1, 50, 1_000));
        let battle = server.insert(wav_asset(0.2, 50, 1_000));
        audio.define_music_state("calm", calm.clone());
        audio.define_music_state("battle", battle.clone());
        run_until(&mut audio, &mut res, &mut server, &mut reader, |a| {
            a.is_ready(&calm) && a.is_ready(&battle)
        });

        audio.set_music("calm", Fade::NONE);
        audio.set_music("calm", Fade::DEFAULT); // already current: no command
        audio.set_music("nope", Fade::DEFAULT); // unknown: ignored
        assert_eq!(audio.current_music(), Some(&MusicCue::from("calm")));
        audio.set_music(MusicCue::State("battle".into()), Fade::millis(250));
        audio.set_music(MusicCue::Silence, Fade::DEFAULT);
        let cmds: Vec<_> = rx.try_iter().collect();
        assert_eq!(cmds.len(), 3, "{cmds:?}");
        assert!(matches!(cmds[0], MixerCommand::PlayMusic { fade_secs, .. } if fade_secs == 0.0));
        assert!(matches!(cmds[1], MixerCommand::PlayMusic { fade_secs, .. } if fade_secs == 0.25));
        assert!(matches!(cmds[2], MixerCommand::StopMusic { fade_secs } if fade_secs == 0.6));

        audio.play_stinger(&calm, StingerParams::default());
        assert!(matches!(
            rx.try_recv().unwrap(),
            MixerCommand::PlayStinger { duck_to, bus: Bus::Music, .. } if duck_to == 0.3
        ));
        audio.set_bus_volume(Bus::Music, -2.0);
        assert_eq!(audio.bus_volume(Bus::Music), 0.0);
        assert!(matches!(
            rx.try_recv().unwrap(),
            MixerCommand::SetBusGain(Bus::Music, g) if g == 0.0
        ));
        audio.stop_all();
        assert_eq!(audio.current_music(), None);
        assert!(matches!(rx.try_recv().unwrap(), MixerCommand::StopAll));
    }

    #[test]
    fn stale_sfx_are_dropped_but_music_waits_for_its_track() {
        let (mut audio, rx, mut res, mut server) = setup();
        let mut reader = EventReader::default();
        // A handle whose asset is never available (inserted into another server).
        let mut other = AssetServer::new("");
        let missing = other.insert(wav_asset(0.1, 10, 1_000));
        audio.play_sfx(&missing, SfxParams::default());
        audio.set_music(&missing, Fade::DEFAULT);
        assert_eq!(audio.pending_len(), 2);
        audio.advance_clock(1.0);
        server.pump(&mut res);
        res.insert(AssetServer::new(""));
        audio.update(&res, &mut reader);
        assert_eq!(audio.pending_len(), 1, "only the music stays queued");
        assert_eq!(rx.try_iter().count(), 0);

        // Stopping a queued voice cancels it.
        let id = audio.play_sfx(&missing, SfxParams::default());
        audio.stop_voice(id);
        assert_eq!(audio.pending_len(), 1);
    }

    #[test]
    fn disabled_audio_is_silent_and_never_panics() {
        let mut audio = Audio::new(AudioSettings {
            enabled: false,
            ..AudioSettings::default()
        });
        assert_eq!(audio.status(), AudioStatus::Silent);
        assert_eq!(audio.active_voices(), 0);
        let mut server = AssetServer::new("");
        let mut res = Resources::new();
        let mut reader = EventReader::default();
        let blip = server.insert(wav_asset(0.3, 64, 8_000));
        let garbage = server.insert(AudioAsset {
            path: "bad.ogg".into(),
            format: AudioFormat::OggVorbis,
            bytes: vec![1, 2, 3],
            loop_meta: None,
        });
        audio.play_sfx(&blip, SfxParams::default());
        audio.play_sfx(&garbage, SfxParams::default());
        audio.set_music(&blip, Fade::DEFAULT);
        audio.play_stinger(&blip, StingerParams::default());
        run_until(&mut audio, &mut res, &mut server, &mut reader, |a| {
            a.pending_len() == 0
        });
        assert!(audio.is_ready(&blip));
        assert!(!audio.is_ready(&garbage));
        // Failed sounds are not queued again.
        audio.play_sfx(&garbage, SfxParams::default());
        assert_eq!(audio.pending_len(), 0);
        audio.stop_all();
        assert!(format!("{audio:?}").contains("Silent"));
    }

    #[test]
    fn music_cue_conversions() {
        let mut server = AssetServer::new("");
        let track = server.insert(wav_asset(0.1, 10, 1_000));
        assert_eq!(MusicCue::from("calm"), MusicCue::State("calm".into()));
        assert_eq!(
            MusicCue::from(String::from("battle")),
            MusicCue::State("battle".into())
        );
        assert_eq!(MusicCue::from(&track), MusicCue::Track(track.clone()));
        assert_eq!(MusicCue::from(track.clone()), MusicCue::Track(track));
        assert_eq!(Fade::default(), Fade::DEFAULT);
        assert_eq!(Fade::millis(600), Fade::DEFAULT);
        assert_eq!(Fade::NONE.secs, 0.0);
    }
}
