//! The real-time mixer: voices, buses, music crossfades, stingers and polyphony.
//!
//! The mixer is pure and device-free. The native backend owns one inside the `cpal` callback
//! and the web backend owns one on the main thread; both feed it [`MixerCommand`]s and call
//! [`Mixer::render`]. Unit tests drive it directly.

use std::f32::consts::FRAC_PI_2;
use std::sync::Arc;

use crate::sound::Sound;
use crate::types::{Bus, VoiceId};

/// Release time for stopped or stolen voices (avoids clicks).
const RELEASE_SECS: f32 = 0.004;
/// Ramp time of the music duck when a stinger starts or ends.
const DUCK_RAMP_SECS: f32 = 0.08;

/// Equal-power crossfade gains at progress `t ∈ [0, 1]`: `(out, in) = (cos(t·π/2), sin(t·π/2))`,
/// so `out² + in² = 1` throughout the fade. `t` is clamped.
pub fn equal_power_crossfade(t: f32) -> (f32, f32) {
    let t = if t.is_nan() { 0.0 } else { t.clamp(0.0, 1.0) };
    if t <= 0.0 {
        return (1.0, 0.0);
    }
    if t >= 1.0 {
        return (0.0, 1.0);
    }
    let angle = t * FRAC_PI_2;
    (angle.cos(), angle.sin())
}

/// A command for the [`Mixer`], sent from the front-end to the audio thread.
#[derive(Debug, Clone)]
pub enum MixerCommand {
    /// Start a one-shot sound effect.
    PlaySfx {
        /// Voice id (for [`MixerCommand::StopVoice`]).
        id: VoiceId,
        /// Decoded sound.
        sound: Arc<Sound>,
        /// Polyphony group (the sound's asset id).
        key: u64,
        /// Linear voice gain.
        gain: f32,
        /// Playback-rate ratio.
        pitch: f32,
        /// Bus to play on.
        bus: Bus,
        /// Maximum simultaneous voices of `key`; the oldest is stolen beyond it.
        max_polyphony: u32,
    },
    /// One-shot at world-space stereo gains, applied from its first sample.
    PlaySpatialSfx {
        id: VoiceId,
        sound: Arc<Sound>,
        key: u64,
        params: crate::SfxParams,
        channels: [f32; 2],
    },
    #[cfg(feature = "adaptive")]
    PlayAcousticSfx {
        id: VoiceId,
        sound: Arc<Sound>,
        key: u64,
        params: crate::SfxParams,
        channels: [f32; 2],
        profile: crate::adaptive::VoiceAcoustics,
    },
    #[cfg(feature = "adaptive")]
    UpdateAcoustics(VoiceId, [f32; 2], crate::adaptive::VoiceAcoustics),
    #[cfg(feature = "adaptive")]
    SetRoom(f32),
    #[cfg(feature = "adaptive")]
    SetWeather(crate::adaptive::WeatherAmbience),
    /// Update the gains of an existing positional voice.
    MoveSfx(VoiceId, [f32; 2]),
    /// Crossfade to a new looping music track (equal-power over `fade_secs`).
    PlayMusic {
        /// Decoded track; loops over `Sound::loop_frames`, or the whole track without one.
        sound: Arc<Sound>,
        /// Crossfade length in seconds (`0` cuts).
        fade_secs: f32,
        /// Linear track gain.
        gain: f32,
    },
    /// Crossfade to packet-decoded Vorbis music. Uses the same bus and envelopes as PCM.
    PlayVorbisMusic {
        track: Arc<crate::VorbisMusic>,
        fade_secs: f32,
    },
    #[cfg(feature = "adaptive")]
    StartScore(Arc<crate::adaptive::AdaptiveScore>, String),
    #[cfg(feature = "adaptive")]
    ScoreState { state: String, fade_ms: u16 },
    /// Publish the mixed position at the end of each block without blocking the device.
    #[cfg(feature = "adaptive")]
    ObserveScoreClock(Arc<std::sync::Mutex<Option<crate::adaptive::MusicClock>>>),
    /// Queue a stinger for the upcoming downbeat of the running score. Without a score it plays immediately.
    #[cfg(feature = "adaptive")]
    BarStinger(Arc<Sound>, crate::StingerParams),
    /// Fade the music out.
    StopMusic {
        /// Fade length in seconds (`0` cuts).
        fade_secs: f32,
    },
    /// Play a one-shot stinger that ducks the music while it plays.
    PlayStinger {
        /// Decoded sound.
        sound: Arc<Sound>,
        /// Linear gain of the stinger.
        gain: f32,
        /// Music gain multiplier while the stinger plays.
        duck_to: f32,
        /// Bus of the stinger.
        bus: Bus,
    },
    /// Stop one voice (short release).
    StopVoice(VoiceId),
    /// Set a bus gain (ramped over the next render block).
    SetBusGain(Bus, f32),
    /// Stop every voice (short release).
    StopAll,
}

fn clean_channels(gains: [f32; 2]) -> [f32; 2] {
    gains.map(|v| {
        if v.is_finite() {
            v.clamp(0.0, 1.0)
        } else {
            0.0
        }
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Curve {
    Linear,
    EqualPower,
}

/// A gain envelope from `from` to `to` over `len` frames.
#[derive(Debug, Clone, Copy)]
struct Envelope {
    from: f32,
    to: f32,
    pos: u32,
    len: u32,
    curve: Curve,
}

impl Envelope {
    fn constant(value: f32) -> Self {
        Self {
            from: value,
            to: value,
            pos: 0,
            len: 0,
            curve: Curve::Linear,
        }
    }

    fn ramp(from: f32, to: f32, len: u32, curve: Curve) -> Self {
        Self {
            from,
            to,
            pos: 0,
            len,
            curve,
        }
    }

    fn value(&self) -> f32 {
        if self.pos >= self.len {
            return self.to;
        }
        let t = self.pos as f32 / self.len as f32;
        match self.curve {
            Curve::Linear => self.from + (self.to - self.from) * t,
            Curve::EqualPower => {
                let (out, fade_in) = equal_power_crossfade(t);
                if self.to >= self.from {
                    self.from + (self.to - self.from) * fade_in
                } else {
                    self.to + (self.from - self.to) * out
                }
            }
        }
    }

    fn advance(&mut self) {
        if self.pos < self.len {
            self.pos += 1;
        }
    }

    fn done(&self) -> bool {
        self.pos >= self.len
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Role {
    Sfx { key: u64 },
    Music,
    Stinger { duck_to: f32 },
}

#[derive(Debug)]
enum VoiceSource {
    Pcm(Arc<Sound>),
    Vorbis(Box<crate::stream::MusicCursor>),
}
impl VoiceSource {
    fn info(&self) -> (u64, u32, f32, Option<(u64, u64)>) {
        match self {
            Self::Pcm(s) => (s.frames(), s.sample_rate, s.gain, s.loop_frames),
            Self::Vorbis(c) => {
                let t = c.track();
                (t.frames, t.rate, t.gain, t.looping)
            }
        }
    }
}

#[derive(Debug)]
struct Voice {
    priority: i16,
    #[cfg(feature = "adaptive")]
    filter: crate::adaptive::LowPass,
    id: Option<VoiceId>,
    role: Role,
    bus: Bus,
    source: VoiceSource,
    frames: u64,
    channel_gain: [f32; 2],
    pos: f64,
    step: f64,
    gain: f32,
    looping: Option<(u64, u64)>,
    env: Envelope,
    stop_after_env: bool,
    releasing: bool,
    finished: bool,
    serial: u64,
}

impl Voice {
    fn frame(&mut self, index: u64) -> (f32, f32) {
        if index >= self.frames {
            return (0.0, 0.0);
        }
        let sound = match &mut self.source {
            VoiceSource::Pcm(sound) => sound,
            VoiceSource::Vorbis(cursor) => {
                return cursor.frame(index).unwrap_or_else(|error| {
                    log::warn!("engine_audio: streaming Vorbis decode stopped: {error}");
                    self.finished = true;
                    (0.0, 0.0)
                });
            }
        };
        let s = &sound.samples;
        if sound.channels >= 2 {
            let i = (index * 2) as usize;
            (s[i], s[i + 1])
        } else {
            let v = s[index as usize];
            (v, v)
        }
    }

    /// Linearly interpolated stereo sample at the current position. Looping voices read across
    /// the loop seam from the loop start.
    fn sample(&mut self) -> (f32, f32) {
        let base = self.pos.floor();
        let frac = (self.pos - base) as f32;
        let i0 = base as u64;
        let a = self.frame(i0);
        if frac == 0.0 {
            return a;
        }
        let i1 = match self.looping {
            Some((start, end)) if i0 + 1 >= end => start,
            _ => i0 + 1,
        };
        let b = self.frame(i1);
        (a.0 + (b.0 - a.0) * frac, a.1 + (b.1 - a.1) * frac)
    }

    /// Advances one output frame. Returns `false` when a one-shot reached its end.
    fn advance(&mut self) -> bool {
        self.pos += self.step;
        match self.looping {
            Some((start, end)) => {
                let (start, end) = (start as f64, end as f64);
                let len = end - start;
                while self.pos >= end {
                    self.pos -= len;
                }
                true
            }
            None => self.pos < self.frames as f64,
        }
    }

    fn release(&mut self, frames: u32, curve: Curve) {
        if self.releasing && self.stop_after_env && self.env.done() {
            return;
        }
        self.releasing = true;
        self.stop_after_env = true;
        if frames == 0 {
            self.finished = true;
        } else {
            self.env = Envelope::ramp(self.env.value(), 0.0, frames, curve);
        }
    }
}

/// Device-free real-time mixer producing interleaved `f32` frames.
///
/// Signal path per voice: `sample × voice gain × envelope × (music duck) × bus × master`.
/// Mono sources play on both channels. One output channel receives `(L + R) / 2`; more than
/// two receive `L, R` and silence on the rest. Output is clamped to `[-1, 1]`.
#[derive(Debug)]
pub struct Mixer {
    #[cfg(feature = "adaptive")]
    bar_stingers: std::collections::VecDeque<(u64, Arc<Sound>, crate::StingerParams)>,
    #[cfg(feature = "adaptive")]
    room: crate::adaptive::Room,
    #[cfg(feature = "adaptive")]
    weather: crate::adaptive::WindRain,
    #[cfg(feature = "adaptive")]
    score: Option<crate::adaptive::ScorePlayer>,
    #[cfg(feature = "adaptive")]
    score_clock: Option<Arc<std::sync::Mutex<Option<crate::adaptive::MusicClock>>>>,
    rate: u32,
    channels: u16,
    max_voices: u32,
    voices: Vec<Voice>,
    bus_gain: [f32; 4],
    bus_target: [f32; 4],
    duck: f32,
    duck_step: f32,
    serial: u64,
}

impl Mixer {
    /// A mixer for an output of `output_rate` Hz and `output_channels` channels, with at most
    /// `max_voices` simultaneous voices (SFX beyond it steal the oldest SFX voice).
    pub fn new(output_rate: u32, output_channels: u16, max_voices: u32) -> Self {
        let rate = output_rate.max(1);
        Self {
            #[cfg(feature = "adaptive")]
            score: None,
            #[cfg(feature = "adaptive")]
            bar_stingers: std::collections::VecDeque::with_capacity(8),
            #[cfg(feature = "adaptive")]
            score_clock: None,
            #[cfg(feature = "adaptive")]
            room: crate::adaptive::Room::new(rate),
            #[cfg(feature = "adaptive")]
            weather: crate::adaptive::WindRain::new(rate),
            rate,
            channels: output_channels.max(1),
            max_voices: max_voices.max(1),
            voices: Vec::with_capacity(max_voices.max(1) as usize),
            bus_gain: [1.0; 4],
            bus_target: [1.0; 4],
            duck: 1.0,
            duck_step: 1.0 / secs_to_frames(DUCK_RAMP_SECS, rate).max(1) as f32,
            serial: 0,
        }
    }

    /// Output sample rate in Hz.
    pub fn sample_rate(&self) -> u32 {
        self.rate
    }

    /// Output channel count.
    pub fn channels(&self) -> u16 {
        self.channels
    }

    /// Current sample position of an adaptive score, measured by this output device.
    #[cfg(feature = "adaptive")]
    pub fn music_clock(&self) -> Option<crate::adaptive::MusicClock> {
        self.score.as_ref().map(crate::adaptive::ScorePlayer::clock)
    }

    /// Voices currently playing (releasing voices excluded).
    pub fn active_voices(&self) -> u32 {
        self.voices.iter().filter(|v| v.is_live()).count() as u32
    }

    /// Current music duck multiplier (`1.0` when no stinger plays).
    pub fn music_duck(&self) -> f32 {
        self.duck
    }

    /// Applies one command.
    pub fn apply(&mut self, cmd: MixerCommand) {
        match cmd {
            MixerCommand::PlaySfx {
                id,
                sound,
                key,
                gain,
                pitch,
                bus,
                max_polyphony,
            } => self.play_sfx(id, sound, key, gain, pitch, bus, max_polyphony, [1.0; 2], 0),
            MixerCommand::PlaySpatialSfx {
                id,
                sound,
                key,
                params,
                channels,
            } => self.play_sfx(
                id,
                sound,
                key,
                params.volume,
                params.pitch,
                params.bus,
                params.max_polyphony,
                channels,
                0,
            ),
            #[cfg(feature = "adaptive")]
            MixerCommand::PlayAcousticSfx {
                id,
                sound,
                key,
                params,
                channels,
                profile,
            } => {
                self.play_sfx(
                    id,
                    sound,
                    key,
                    params.volume,
                    params.pitch,
                    params.bus,
                    params.max_polyphony,
                    channels,
                    profile.priority,
                );
                if let Some(v) = self.voices.last_mut().filter(|v| v.id == Some(id)) {
                    v.filter.configure(profile.occlusion, self.rate)
                }
            }
            #[cfg(feature = "adaptive")]
            MixerCommand::UpdateAcoustics(id, channels, profile) => {
                if let Some(v) = self.voices.iter_mut().find(|v| v.id == Some(id)) {
                    v.channel_gain = clean_channels(channels);
                    v.filter.configure(profile.occlusion, self.rate);
                    v.priority = profile.priority;
                }
            }
            #[cfg(feature = "adaptive")]
            MixerCommand::SetRoom(wet) => self.room.set(wet),
            #[cfg(feature = "adaptive")]
            MixerCommand::SetWeather(w) => self.weather.set(w),
            MixerCommand::MoveSfx(id, channels) => {
                if let Some(v) = self.voices.iter_mut().find(|v| v.id == Some(id)) {
                    v.channel_gain = clean_channels(channels);
                }
            }
            MixerCommand::PlayMusic {
                sound,
                fade_secs,
                gain,
            } => self.play_music(VoiceSource::Pcm(sound), fade_secs, gain),
            MixerCommand::PlayVorbisMusic { track, fade_secs } => self.play_music(
                VoiceSource::Vorbis(Box::new(crate::stream::MusicCursor::new(track))),
                fade_secs,
                1.0,
            ),
            #[cfg(feature = "adaptive")]
            MixerCommand::ObserveScoreClock(clock) => self.score_clock = Some(clock),
            #[cfg(feature = "adaptive")]
            MixerCommand::StartScore(score, state) => {
                if let Some(player) = crate::adaptive::ScorePlayer::new(self.rate, score, &state) {
                    for v in self.voices.iter_mut().filter(|v| v.role == Role::Music) {
                        v.release(0, Curve::Linear)
                    }
                    self.bar_stingers.clear();
                    self.score = Some(player);
                }
            }
            #[cfg(feature = "adaptive")]
            MixerCommand::ScoreState { state, fade_ms } => {
                if let Some(s) = &mut self.score {
                    s.request(&state, fade_ms)
                }
            }
            #[cfg(feature = "adaptive")]
            MixerCommand::BarStinger(sound, params) => {
                if let Some(c) = self.music_clock() {
                    if self.bar_stingers.len() < 8 {
                        self.bar_stingers
                            .push_back((c.next_bar_frame(), sound, params));
                    }
                } else {
                    self.apply(MixerCommand::PlayStinger {
                        sound,
                        gain: params.volume,
                        duck_to: params.duck_to,
                        bus: params.bus,
                    });
                }
            }
            MixerCommand::StopMusic { fade_secs } => {
                #[cfg(feature = "adaptive")]
                self.bar_stingers.clear();
                let frames = secs_to_frames(fade_secs, self.rate);
                #[cfg(feature = "adaptive")]
                if let Some(s) = &mut self.score {
                    s.release(frames)
                }
                for v in self.voices.iter_mut().filter(|v| v.role == Role::Music) {
                    v.release(frames, Curve::EqualPower);
                }
            }
            MixerCommand::PlayStinger {
                sound,
                gain,
                duck_to,
                bus,
            } => {
                let duck_to = if duck_to.is_finite() {
                    duck_to.clamp(0.0, 1.0)
                } else {
                    1.0
                };
                if !self.make_room_for_one(i16::MAX) {
                    return;
                }
                self.push_voice(
                    None,
                    Role::Stinger { duck_to },
                    bus,
                    VoiceSource::Pcm(sound),
                    gain,
                    1.0,
                    None,
                    Envelope::constant(1.0),
                );
            }
            MixerCommand::StopVoice(id) => {
                let frames = secs_to_frames(RELEASE_SECS, self.rate);
                for v in self.voices.iter_mut().filter(|v| v.id == Some(id)) {
                    v.release(frames, Curve::Linear);
                }
            }
            MixerCommand::SetBusGain(bus, gain) => {
                self.bus_target[bus.index()] = if gain.is_finite() { gain.max(0.0) } else { 0.0 };
            }
            MixerCommand::StopAll => {
                #[cfg(feature = "adaptive")]
                {
                    self.score = None;
                    self.room.clear();
                    self.bar_stingers.clear();
                    self.weather = crate::adaptive::WindRain::new(self.rate);
                }
                let frames = secs_to_frames(RELEASE_SECS, self.rate);
                for v in &mut self.voices {
                    v.release(frames, Curve::Linear);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn play_sfx(
        &mut self,
        id: VoiceId,
        sound: Arc<Sound>,
        key: u64,
        gain: f32,
        pitch: f32,
        bus: Bus,
        max_polyphony: u32,
        channels: [f32; 2],
        priority: i16,
    ) {
        if sound.frames() == 0 {
            return;
        }
        let release = secs_to_frames(RELEASE_SECS, self.rate);
        let limit = max_polyphony.max(1) as usize;
        loop {
            let same_key = self
                .voices
                .iter()
                .filter(|v| v.is_live() && v.role == Role::Sfx { key })
                .count();
            if same_key < limit {
                break;
            }
            let Some(oldest) = self.oldest_live(priority, |role| role == Role::Sfx { key }) else {
                return;
            };
            self.voices[oldest].release(release, Curve::Linear);
        }
        if !self.make_room_for_one(priority) {
            return;
        }
        self.push_voice(
            Some(id),
            Role::Sfx { key },
            bus,
            VoiceSource::Pcm(sound),
            gain,
            pitch,
            None,
            Envelope::constant(1.0),
        );
        // Empty sounds and capacity failures return before push_voice.
        let voice = self.voices.last_mut().expect("voice just pushed");
        voice.priority = priority;
        voice.channel_gain = clean_channels(channels);
    }

    fn play_music(&mut self, source: VoiceSource, fade_secs: f32, gain: f32) {
        #[cfg(feature = "adaptive")]
        self.bar_stingers.clear();
        let frames = secs_to_frames(fade_secs, self.rate);
        #[cfg(feature = "adaptive")]
        if let Some(s) = &mut self.score {
            s.release(frames)
        }
        for v in self.voices.iter_mut().filter(|v| v.role == Role::Music) {
            v.release(frames, Curve::EqualPower);
        }
        let (total, _, _, range) = source.info();
        if total == 0 {
            return;
        }
        let looping = range.unwrap_or((0, total));
        let env = if frames == 0 {
            Envelope::constant(1.0)
        } else {
            Envelope::ramp(0.0, 1.0, frames, Curve::EqualPower)
        };
        self.push_voice(
            None,
            Role::Music,
            Bus::Music,
            source,
            gain,
            1.0,
            Some(looping),
            env,
        );
    }

    /// Releases the oldest SFX voice while the live voice count is at the cap. Returns `false`
    /// when the cap is reached and nothing can be stolen.
    fn make_room_for_one(&mut self, priority: i16) -> bool {
        let release = secs_to_frames(RELEASE_SECS, self.rate);
        while self.active_voices() >= self.max_voices {
            match self.oldest_live(priority, |role| matches!(role, Role::Sfx { .. })) {
                Some(oldest) => self.voices[oldest].release(release, Curve::Linear),
                None => return false,
            }
        }
        // Bound the memory held by releasing voices under heavy spam.
        let hard_cap = self.max_voices as usize * 2;
        if self.voices.len() >= hard_cap {
            self.voices.retain(|v| !v.releasing);
        }
        true
    }

    fn oldest_live(&self, priority: i16, role: impl Fn(Role) -> bool) -> Option<usize> {
        self.voices
            .iter()
            .enumerate()
            .filter(|(_, v)| v.is_live() && v.priority <= priority && role(v.role))
            .min_by_key(|(_, v)| (v.priority, v.serial))
            .map(|(i, _)| i)
    }

    #[allow(clippy::too_many_arguments)]
    fn push_voice(
        &mut self,
        id: Option<VoiceId>,
        role: Role,
        bus: Bus,
        source: VoiceSource,
        gain: f32,
        pitch: f32,
        looping: Option<(u64, u64)>,
        env: Envelope,
    ) {
        let (frames, rate, source_gain, _) = source.info();
        if frames == 0 {
            return;
        }
        let pitch = if pitch.is_finite() {
            pitch.clamp(1.0 / 16.0, 16.0)
        } else {
            1.0
        };
        let step = f64::from(rate) / f64::from(self.rate) * f64::from(pitch);
        let gain = if gain.is_finite() {
            gain.max(0.0) * source_gain
        } else {
            0.0
        };
        let looping = looping.filter(|(s, e)| s < e && *e <= frames);
        self.serial += 1;
        self.voices.push(Voice {
            priority: 0,
            #[cfg(feature = "adaptive")]
            filter: Default::default(),
            id,
            role,
            bus,
            source,
            frames,
            channel_gain: [1.0; 2],
            pos: 0.0,
            step,
            gain,
            looping,
            env,
            stop_after_env: false,
            releasing: false,
            finished: false,
            serial: self.serial,
        });
    }

    fn duck_target(&self) -> f32 {
        self.voices
            .iter()
            .filter(|v| v.is_live())
            .filter_map(|v| match v.role {
                Role::Stinger { duck_to } => Some(duck_to),
                _ => None,
            })
            .fold(1.0, f32::min)
    }

    /// Mixes the next `out.len() / channels` frames into `out` (interleaved), overwriting it.
    pub fn render(&mut self, out: &mut [f32]) {
        let channels = usize::from(self.channels);
        let frames = out.len() / channels;
        out.fill(0.0);
        if frames == 0 {
            return;
        }
        let start = self.bus_gain;
        let end = self.bus_target;
        let mut duck_target = self.duck_target();
        for (f, frame) in out.chunks_exact_mut(channels).enumerate() {
            #[cfg(feature = "adaptive")]
            while let Some((at, _, _)) = self.bar_stingers.front()
                && self.music_clock().is_some_and(|c| c.frame() >= *at)
            {
                let (_, sound, params) = self.bar_stingers.pop_front().expect("scheduled stinger");
                self.apply(MixerCommand::PlayStinger {
                    sound,
                    gain: params.volume,
                    duck_to: params.duck_to,
                    bus: params.bus,
                });
                duck_target = self.duck_target();
            }
            let t = (f + 1) as f32 / frames as f32;
            let master = start[0] + (end[0] - start[0]) * t;
            let mut eff = [master; 4];
            for b in 1..4 {
                eff[b] = master * (start[b] + (end[b] - start[b]) * t);
            }
            if self.duck < duck_target {
                self.duck = (self.duck + self.duck_step).min(duck_target);
            } else if self.duck > duck_target {
                self.duck = (self.duck - self.duck_step).max(duck_target);
            }
            let duck = self.duck;

            let (mut l, mut r) = (0.0f32, 0.0f32);
            #[cfg(feature = "adaptive")]
            if let Some(player) = &mut self.score {
                let [a, b] = player.sample();
                let g = eff[Bus::Music.index()] * duck;
                l += a * g;
                r += b * g;
                if player.finished() {
                    self.score = None
                }
            }
            #[cfg(feature = "adaptive")]
            let mut room_in = [0.; 2];
            let mut finished_stinger = false;
            for v in &mut self.voices {
                if v.finished {
                    continue;
                }
                let mut g = v.gain * v.env.value() * eff[v.bus.index()];
                if v.role == Role::Music {
                    g *= duck;
                }
                let (a, b) = v.sample();
                #[cfg(feature = "adaptive")]
                let [a, b] = v.filter.run([a, b]);
                #[cfg(feature = "adaptive")]
                if matches!(v.role, Role::Sfx { .. }) {
                    let send = if master > 0. { g / master } else { 0. };
                    room_in[0] += a * send * v.channel_gain[0];
                    room_in[1] += b * send * v.channel_gain[1];
                }
                l += a * g * v.channel_gain[0];
                r += b * g * v.channel_gain[1];
                v.env.advance();
                if (v.stop_after_env && v.env.done()) || !v.advance() {
                    v.finished = true;
                    finished_stinger |= matches!(v.role, Role::Stinger { .. });
                }
            }
            if finished_stinger {
                duck_target = self.duck_target();
            }
            #[cfg(feature = "adaptive")]
            {
                let wet = self.room.mix(room_in);
                let weather = self.weather.next();
                let bus = eff[Bus::Sfx.index()];
                // Apply the master fader to the room return, including any existing tail.
                l += wet[0] * master + weather[0] * bus;
                r += wet[1] * master + weather[1] * bus;
            }
            match channels {
                1 => frame[0] = ((l + r) * 0.5).clamp(-1.0, 1.0),
                _ => {
                    frame[0] = l.clamp(-1.0, 1.0);
                    frame[1] = r.clamp(-1.0, 1.0);
                }
            }
        }
        #[cfg(feature = "adaptive")]
        if let Some(clock) = &self.score_clock
            && let Ok(mut writer) = clock.try_lock()
        {
            *writer = self.music_clock();
        }
        self.bus_gain = end;
        self.voices.retain(|v| !v.finished);
    }

    #[cfg(test)]
    pub(crate) fn live_ids(&self) -> Vec<VoiceId> {
        self.voices
            .iter()
            .filter(|v| v.is_live())
            .filter_map(|v| v.id)
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn music_voices(&self) -> usize {
        self.voices.iter().filter(|v| v.role == Role::Music).count()
    }
}

impl Voice {
    fn is_live(&self) -> bool {
        !self.releasing && !self.finished
    }
}

fn secs_to_frames(secs: f32, rate: u32) -> u32 {
    if !secs.is_finite() || secs <= 0.0 {
        return 0;
    }
    (f64::from(secs) * f64::from(rate))
        .round()
        .min(f64::from(u32::MAX)) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 1_000;

    fn dc(value: f32, frames: usize) -> Arc<Sound> {
        Arc::new(Sound::from_samples(vec![value; frames], 1, RATE))
    }

    fn ramp(frames: usize) -> Arc<Sound> {
        Arc::new(Sound::from_samples(
            (0..frames).map(|i| i as f32 / 1_000.0).collect(),
            1,
            RATE,
        ))
    }

    fn sfx(id: u64, sound: &Arc<Sound>, key: u64, max_polyphony: u32) -> MixerCommand {
        MixerCommand::PlaySfx {
            id: VoiceId(id),
            sound: Arc::clone(sound),
            key,
            gain: 1.0,
            pitch: 1.0,
            bus: Bus::Sfx,
            max_polyphony,
        }
    }

    fn render(mixer: &mut Mixer, frames: usize) -> Vec<f32> {
        let mut out = vec![0.0; frames * usize::from(mixer.channels())];
        mixer.render(&mut out);
        out
    }

    #[test]
    fn equal_power_curve_endpoints_midpoint_and_constant_power() {
        assert_eq!(equal_power_crossfade(0.0), (1.0, 0.0));
        assert_eq!(equal_power_crossfade(1.0), (0.0, 1.0));
        assert_eq!(equal_power_crossfade(-3.0), (1.0, 0.0));
        assert_eq!(equal_power_crossfade(7.0), (0.0, 1.0));
        assert_eq!(equal_power_crossfade(f32::NAN), (1.0, 0.0));
        let (out, fade_in) = equal_power_crossfade(0.5);
        assert!((out - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-6);
        assert!((fade_in - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-6);
        for i in 0..=100 {
            let (out, fade_in) = equal_power_crossfade(i as f32 / 100.0);
            assert!((out * out + fade_in * fade_in - 1.0).abs() < 1e-5);
        }
    }

    #[test]
    fn bus_master_and_voice_gains_multiply_exactly_after_the_ramp() {
        let mut m = Mixer::new(RATE, 2, 8);
        let tone = dc(1.0, 10_000);
        m.apply(MixerCommand::SetBusGain(Bus::Master, 0.8));
        m.apply(MixerCommand::SetBusGain(Bus::Sfx, 0.5));
        m.apply(MixerCommand::SetBusGain(Bus::Music, 0.0));
        m.apply(MixerCommand::PlaySfx {
            id: VoiceId(1),
            sound: Arc::clone(&tone),
            key: 7,
            gain: 0.5,
            pitch: 1.0,
            bus: Bus::Sfx,
            max_polyphony: 4,
        });
        // First block ramps from unity to the targets and ends exactly on them.
        let warm = render(&mut m, 64);
        assert_eq!(warm[warm.len() - 1], 0.8f32 * 0.5 * 0.5);
        assert!(warm[0] > warm[warm.len() - 1]);
        let out = render(&mut m, 64);
        assert!(out.iter().all(|&s| s == 0.8f32 * 0.5 * 0.5), "{out:?}");

        // A voice on the master bus only gets the master gain.
        m.apply(MixerCommand::StopAll);
        let _ = render(&mut m, 64);
        assert_eq!(m.active_voices(), 0);
        m.apply(MixerCommand::PlaySfx {
            id: VoiceId(2),
            sound: tone,
            key: 8,
            gain: 1.0,
            pitch: 1.0,
            bus: Bus::Master,
            max_polyphony: 4,
        });
        let out = render(&mut m, 16);
        assert!(out.iter().all(|&s| s == 0.8), "{out:?}");
    }

    #[test]
    fn mono_and_multichannel_output_mapping() {
        let stereo = Arc::new(Sound::from_samples([0.5, -0.25].repeat(100), 2, RATE));
        let mut mono_out = Mixer::new(RATE, 1, 4);
        mono_out.apply(sfx(1, &stereo, 1, 4));
        assert_eq!(render(&mut mono_out, 4), vec![0.125; 4]);

        let mut quad = Mixer::new(RATE, 4, 4);
        quad.apply(sfx(1, &stereo, 1, 4));
        assert_eq!(&render(&mut quad, 1), &[0.5, -0.25, 0.0, 0.0]);

        // Clamped to [-1, 1].
        let loud = dc(0.9, 100);
        let mut m = Mixer::new(RATE, 2, 4);
        m.apply(sfx(1, &loud, 1, 4));
        m.apply(sfx(2, &loud, 2, 4));
        assert!(render(&mut m, 8).iter().all(|&s| s == 1.0));
    }

    #[test]
    fn music_loop_wrap_is_sample_accurate_across_several_wraps() {
        let mut sound = Sound::from_samples((0..10).map(|i| i as f32 / 1_000.0).collect(), 1, RATE);
        sound.loop_frames = Some((3, 8));
        let mut m = Mixer::new(RATE, 1, 4);
        m.apply(MixerCommand::PlayMusic {
            sound: Arc::new(sound),
            fade_secs: 0.0,
            gain: 1.0,
        });
        // Render in uneven blocks to cross block boundaries too.
        let mut out = render(&mut m, 7);
        out.extend(render(&mut m, 13));
        out.extend(render(&mut m, 4));
        let expected: Vec<f32> = [0, 1, 2, 3, 4, 5, 6, 7]
            .into_iter()
            .chain(std::iter::repeat([3, 4, 5, 6, 7]).flatten())
            .take(24)
            .map(|i| i as f32 / 1_000.0)
            .collect();
        assert_eq!(out, expected);
        assert_eq!(m.music_voices(), 1);
    }

    #[test]
    fn loop_interpolation_reads_across_the_seam_from_the_loop_start() {
        let mut sound = Sound::from_samples(vec![0.0, 0.1, 0.2, 0.3, 0.4], 1, 2_000);
        sound.loop_frames = Some((1, 4));
        // Source 2 kHz into a 1 kHz output: step 2.0; pitch is irrelevant for music.
        let mut m = Mixer::new(RATE, 1, 4);
        m.apply(MixerCommand::PlayMusic {
            sound: Arc::new(sound.clone()),
            fade_secs: 0.0,
            gain: 1.0,
        });
        // Positions 0, 2, 4->1, 3, 5->2, ...
        let out = render(&mut m, 5);
        let expected = [0.0, 0.2, 0.1, 0.3, 0.2];
        for (a, b) in out.iter().zip(expected) {
            assert!((a - b).abs() < 1e-6, "{out:?}");
        }

        // Half-speed: position 3.5 blends frame 3 with the loop start (frame 1).
        let mut m = Mixer::new(4_000, 1, 4);
        m.apply(MixerCommand::PlayMusic {
            sound: Arc::new(sound),
            fade_secs: 0.0,
            gain: 1.0,
        });
        let out = render(&mut m, 8);
        // pos 3.5 is output frame 7: (0.3 + 0.1) / 2.
        assert!((out[7] - 0.2).abs() < 1e-6, "{out:?}");
    }

    #[test]
    fn crossfade_follows_the_equal_power_curve_and_retires_the_old_track() {
        let mut m = Mixer::new(RATE, 1, 4);
        m.apply(MixerCommand::PlayMusic {
            sound: dc(0.5, 5_000),
            fade_secs: 0.0,
            gain: 1.0,
        });
        let _ = render(&mut m, 10);
        // 100 ms crossfade at 1 kHz = 100 frames.
        m.apply(MixerCommand::PlayMusic {
            sound: dc(0.25, 5_000),
            fade_secs: 0.1,
            gain: 1.0,
        });
        assert_eq!(m.music_voices(), 2);
        let out = render(&mut m, 120);
        for (k, &s) in out.iter().enumerate().take(100) {
            let (fo, fi) = equal_power_crossfade(k as f32 / 100.0);
            let expected = 0.5 * fo + 0.25 * fi;
            assert!((s - expected).abs() < 1e-6, "frame {k}: {s} vs {expected}");
        }
        assert!(out[100..].iter().all(|&s| s == 0.25));
        assert_eq!(m.music_voices(), 1);

        // StopMusic fades the remaining track to silence and removes it.
        m.apply(MixerCommand::StopMusic { fade_secs: 0.05 });
        let out = render(&mut m, 60);
        assert_eq!(out[0], 0.25);
        assert!(out[25] < 0.25 && out[25] > 0.0);
        assert!(out[50..].iter().all(|&s| s == 0.0));
        assert_eq!(m.music_voices(), 0);
    }

    #[test]
    fn polyphony_steals_the_oldest_voice_of_the_same_key() {
        let mut m = Mixer::new(RATE, 2, 32);
        let blip = dc(0.1, 1_000);
        let other = dc(0.1, 1_000);
        for id in 1..=4 {
            m.apply(sfx(id, &blip, 100, 4));
        }
        m.apply(sfx(10, &other, 200, 4));
        assert_eq!(m.active_voices(), 5);
        m.apply(sfx(5, &blip, 100, 4));
        assert_eq!(
            m.live_ids(),
            vec![VoiceId(2), VoiceId(3), VoiceId(4), VoiceId(10), VoiceId(5)]
        );
        // A tighter limit on a later play trims the group down to it.
        m.apply(sfx(6, &blip, 100, 2));
        assert_eq!(m.live_ids(), vec![VoiceId(10), VoiceId(5), VoiceId(6)]);
        // Released voices finish after the short release and leave the mixer.
        let _ = render(&mut m, 10);
        assert_eq!(m.active_voices(), 3);
    }

    #[test]
    fn global_voice_cap_steals_the_oldest_sfx_but_never_music() {
        let mut m = Mixer::new(RATE, 2, 3);
        m.apply(MixerCommand::PlayMusic {
            sound: dc(0.1, 1_000),
            fade_secs: 0.0,
            gain: 1.0,
        });
        let a = dc(0.1, 1_000);
        let b = dc(0.1, 1_000);
        let c = dc(0.1, 1_000);
        m.apply(sfx(1, &a, 1, 4));
        m.apply(sfx(2, &b, 2, 4));
        assert_eq!(m.active_voices(), 3);
        m.apply(sfx(3, &c, 3, 4));
        assert_eq!(m.active_voices(), 3);
        assert_eq!(m.live_ids(), vec![VoiceId(2), VoiceId(3)]);
        assert_eq!(m.music_voices(), 1);

        // With only music left to steal, a new SFX is dropped instead.
        let mut m = Mixer::new(RATE, 2, 1);
        m.apply(MixerCommand::PlayMusic {
            sound: dc(0.1, 1_000),
            fade_secs: 0.0,
            gain: 1.0,
        });
        m.apply(sfx(1, &a, 1, 4));
        assert_eq!(m.active_voices(), 1);
        assert!(m.live_ids().is_empty());
    }

    #[test]
    fn pitch_two_consumes_the_source_twice_as_fast() {
        let mut m = Mixer::new(RATE, 1, 4);
        let sound = ramp(100);
        m.apply(MixerCommand::PlaySfx {
            id: VoiceId(1),
            sound,
            key: 1,
            gain: 1.0,
            pitch: 2.0,
            bus: Bus::Sfx,
            max_polyphony: 4,
        });
        let out = render(&mut m, 60);
        for (i, &s) in out.iter().enumerate().take(50) {
            assert_eq!(s, (2 * i) as f32 / 1_000.0);
        }
        assert!(out[50..].iter().all(|&s| s == 0.0));
        assert_eq!(m.active_voices(), 0);

        // SFX ignore loop points: one-shots always end.
        let mut looped = Sound::from_samples(vec![0.5; 10], 1, RATE);
        looped.loop_frames = Some((0, 10));
        m.apply(sfx(2, &Arc::new(looped), 2, 4));
        let _ = render(&mut m, 20);
        assert_eq!(m.active_voices(), 0);
    }

    #[test]
    fn stinger_ducks_the_music_and_restores_it_when_done() {
        let mut m = Mixer::new(RATE, 1, 8);
        m.apply(MixerCommand::PlayMusic {
            sound: dc(1.0, 10_000),
            fade_secs: 0.0,
            gain: 1.0,
        });
        assert_eq!(render(&mut m, 10), vec![1.0; 10]);
        // A silent 300-frame stinger: the output is the music times the duck.
        m.apply(MixerCommand::PlayStinger {
            sound: dc(0.0, 300),
            gain: 1.0,
            duck_to: 0.3,
            bus: Bus::Music,
        });
        let out = render(&mut m, 200);
        // The duck ramps down over ~80 ms (80 frames at 1 kHz) and then holds.
        assert!(out[0] < 1.0 && out[0] > 0.9);
        assert!(out[40] > 0.3 && out[40] < 0.9);
        assert!(
            out[100..].iter().all(|&s| (s - 0.3).abs() < 1e-5),
            "{out:?}"
        );
        // The stinger ends at frame 300; the next block restores the music.
        let _ = render(&mut m, 100);
        assert_eq!(m.active_voices(), 1);
        let out = render(&mut m, 200);
        assert!(out[0] < 0.4);
        assert!(out[150..].iter().all(|&s| s == 1.0), "{out:?}");
        assert_eq!(m.music_duck(), 1.0);
    }

    #[test]
    fn stop_voice_and_degenerate_inputs_are_safe() {
        let mut m = Mixer::new(RATE, 2, 4);
        let tone = dc(0.5, 1_000);
        m.apply(sfx(1, &tone, 1, 4));
        m.apply(sfx(2, &tone, 1, 4));
        m.apply(MixerCommand::StopVoice(VoiceId(1)));
        assert_eq!(m.live_ids(), vec![VoiceId(2)]);
        let _ = render(&mut m, 10);
        assert_eq!(m.active_voices(), 1);

        // Empty sounds, NaN gains/pitches and odd buffers never panic.
        m.apply(sfx(
            3,
            &Arc::new(Sound::from_samples(Vec::new(), 1, RATE)),
            9,
            0,
        ));
        m.apply(MixerCommand::PlaySfx {
            id: VoiceId(4),
            sound: tone,
            key: 2,
            gain: f32::NAN,
            pitch: f32::INFINITY,
            bus: Bus::Voice,
            max_polyphony: 0,
        });
        m.apply(MixerCommand::SetBusGain(Bus::Voice, f32::NAN));
        let mut odd = vec![0.0; 7];
        m.render(&mut odd);
        assert!(odd.iter().all(|s| s.is_finite()));
        m.render(&mut []);
    }
}
