use super::*;
use engine_camera::{
    CameraCommand, CameraPose, CameraRig, CameraTarget, EaseCurve, RigInput, Shot, ShotFocus,
    ShotHold, ShotId, ShotMove, StampedCommand,
};
use engine_core::{
    Atmosphere, WeatherState,
    tween::{Clip, Timeline as Tween},
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Cue {
    Audio {
        at: u32,
        sound: String,
    },
    Script {
        at: u32,
        actor: String,
        trigger: String,
        required: bool,
    },
}
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SpriteState {
    pub tag: String,
    pub elapsed: u32,
}
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Frame {
    pub tick: u32,
    pub transforms: BTreeMap<String, Vec2>,
    pub sprites: BTreeMap<String, SpriteState>,
    pub camera: CameraPose,
    pub weather: WeatherState,
    pub subtitle: Option<Message>,
}
type MotionChannel = Vec<(u32, Tween<(), Vec2>)>;
struct Program {
    duration: u32,
    movement: BTreeMap<String, MotionChannel>,
    sprites: BTreeMap<String, Vec<Key<String>>>,
    shots: BTreeMap<u32, Vec<CameraCommand>>,
    forecasts: Vec<(u32, Atmosphere)>,
    subtitles: Vec<Subtitle>,
    events: BTreeMap<u32, Vec<Cue>>,
}
fn name(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 160
}
fn keys(at: impl Iterator<Item = u32>, duration: u32, strict: bool) -> Result<(), String> {
    let mut before = None;
    for t in at {
        if t > duration || before.is_some_and(|p| p > t || (strict && p == t)) {
            return Err("clip starts must be ordered and inside the timeline".into());
        }
        before = Some(t);
    }
    Ok(())
}
fn span(at: u32, length: u32, duration: u32) -> Result<(), String> {
    if at.checked_add(length).is_none_or(|end| end > duration) {
        return Err("clip extends past timeline end".into());
    }
    Ok(())
}
fn movement(t: u16) -> ShotMove {
    if t == 0 {
        ShotMove::Cut
    } else {
        ShotMove::Ease {
            ticks: t,
            curve: EaseCurve::SmoothStep,
        }
    }
}
impl Program {
    fn compile(t: &Timeline) -> Result<Self, String> {
        if t.duration == 0 || t.duration > MAX_TICKS || t.tracks.len() > 64 {
            return Err("timeline needs 1..=36000 fixed ticks and at most 64 tracks".into());
        }
        let mut p = Self {
            duration: t.duration,
            movement: Default::default(),
            sprites: Default::default(),
            shots: Default::default(),
            forecasts: vec![],
            subtitles: vec![],
            events: Default::default(),
        };
        let mut used = BTreeSet::new();
        let mut clip_count = 0;
        let mut shot_id = 0;
        for track in &t.tracks {
            let (kind, actor, len) = match track {
                Track::Transform { actor, clips } => ("transform", actor.as_str(), clips.len()),
                Track::Sprite { actor, clips } => ("sprite", actor.as_str(), clips.len()),
                Track::Camera { clips } => ("camera", "scene", clips.len()),
                Track::Weather { clips } => ("weather", "scene", clips.len()),
                Track::Subtitle { clips } => ("subtitle", "scene", clips.len()),
                Track::Audio { clips } => ("audio", "scene", clips.len()),
                Track::Script { clips } => ("script", "scene", clips.len()),
            };
            clip_count += len;
            if clip_count > MAX_CLIPS || !name(actor) || !used.insert((kind, actor)) {
                return Err(format!(
                    "duplicate/invalid {kind} track or more than {MAX_CLIPS} clips"
                ));
            }
            match track {
                Track::Transform { actor, clips } => {
                    let mut result = vec![];
                    let mut end = 0;
                    for c in clips {
                        span(c.at, c.ticks.get(), t.duration)?;
                        if c.at < end {
                            return Err("transform spans overlap".into());
                        }
                        end = c.at + c.ticks.get();
                        result.push((
                            c.at,
                            Clip::Span {
                                target: (),
                                from: c.from,
                                to: c.to,
                                ticks: c.ticks,
                                ease: c.ease.clone(),
                            }
                            .compile()?,
                        ));
                    }
                    p.movement.insert(actor.clone(), result);
                }
                Track::Sprite { actor, clips } => {
                    keys(clips.iter().map(|c| c.at), t.duration, true)?;
                    if clips.iter().any(|c| !name(&c.value)) {
                        return Err("empty sprite tag".into());
                    }
                    p.sprites.insert(actor.clone(), clips.clone());
                }
                Track::Camera { clips } => {
                    keys(clips.iter().map(|c| c.at), t.duration, false)?;
                    for c in clips {
                        span(c.at, c.ticks.get(), t.duration)?;
                        if !c.focus.is_finite() {
                            return Err("camera focus must be finite".into());
                        }
                        shot_id += 1;
                        let id = ShotId(shot_id);
                        let shot = Shot {
                            id,
                            focus: ShotFocus::Point(c.focus.extend(0.)),
                            offset: Vec2::ZERO,
                            enter: movement(c.enter_ticks),
                            hold: ShotHold::UntilReleased,
                            exit: movement(c.exit_ticks),
                            zoom: None,
                            priority: c.priority,
                            reduced: Default::default(),
                            bypass_bounds: false,
                        };
                        p.shots
                            .entry(c.at)
                            .or_default()
                            .push(CameraCommand::PushShot(shot));
                        p.shots
                            .entry(c.at + c.ticks.get())
                            .or_default()
                            .push(CameraCommand::ReleaseShot(id));
                    }
                }
                Track::Weather { clips } => {
                    keys(clips.iter().map(|c| c.at), t.duration, true)?;
                    for c in clips {
                        if c.value.len() > 64 {
                            return Err("weather clip exceeds 64 fronts".into());
                        }
                        p.forecasts.push((c.at, Atmosphere::new(c.value.clone())));
                    }
                }
                Track::Subtitle { clips } => {
                    let mut end = 0;
                    for c in clips {
                        span(c.at, c.ticks.get(), t.duration)?;
                        if c.at < end || !name(&c.message.key.0) {
                            return Err("subtitles overlap or have an empty message key".into());
                        }
                        end = c.at + c.ticks.get();
                    }
                    p.subtitles = clips.clone();
                }
                Track::Audio { clips } => {
                    keys(clips.iter().map(|c| c.at), t.duration, false)?;
                    for c in clips {
                        if !name(&c.value) {
                            return Err("audio requires a registered sound key".into());
                        }
                        p.events.entry(c.at).or_default().push(Cue::Audio {
                            at: c.at,
                            sound: c.value.clone(),
                        });
                    }
                }
                Track::Script { clips } => {
                    keys(clips.iter().map(|c| c.at), t.duration, false)?;
                    for c in clips {
                        if !name(&c.actor) || !name(&c.trigger) {
                            return Err("script cue needs actor and trigger keys".into());
                        }
                        p.events.entry(c.at).or_default().push(Cue::Script {
                            at: c.at,
                            actor: c.actor.clone(),
                            trigger: c.trigger.clone(),
                            required: c.required,
                        });
                    }
                }
            }
        }
        // A released top shot may stay on the rig during its authored exit motion.
        // Reserve that slot for the full exit so playback never silently drops a shot.
        let mut active = BTreeMap::<u32, i32>::new();
        if let Some(Track::Camera { clips }) =
            t.tracks.iter().find(|t| matches!(t, Track::Camera { .. }))
        {
            for c in clips {
                *active.entry(c.at).or_default() += 1;
                *active
                    .entry(c.at + c.ticks.get() + u32::from(c.exit_ticks))
                    .or_default() -= 1;
            }
        }
        let mut count = 0;
        for delta in active.values() {
            count += delta;
            if count > engine_camera::MAX_SHOTS as i32 {
                return Err("timeline exceeds the camera shot stack capacity".into());
            }
        }
        Ok(p)
    }
}
impl Timeline {
    pub fn validate(&self) -> Result<(), String> {
        Program::compile(self).map(|_| ())
    }
}

pub struct Player {
    program: Program,
    rig: CameraRig,
    tick: u32,
    playing: bool,
    include_start: bool,
}
impl Player {
    pub fn new(data: &Timeline) -> Result<Self, String> {
        let mut p = Self {
            program: Program::compile(data)?,
            rig: CameraRig::default(),
            tick: 0,
            playing: false,
            include_start: true,
        };
        p.camera_step(0);
        Ok(p)
    }
    pub fn play(&mut self) {
        self.playing = self.tick < self.program.duration;
    }
    pub fn pause(&mut self) {
        self.playing = false;
    }
    pub fn playing(&self) -> bool {
        self.playing
    }
    pub fn tick(&self) -> u32 {
        self.tick
    }
    pub fn duration(&self) -> u32 {
        self.program.duration
    }
    fn camera_step(&mut self, tick: u32) {
        if let Some(events) = self.program.shots.get(&tick) {
            for ev in events {
                self.rig.command(StampedCommand::now(ev.clone()));
            }
        }
        let base = [CameraTarget::default()];
        self.rig.step(&RigInput {
            tick: u64::from(tick),
            targets: &base,
            view: Default::default(),
            prefs: Default::default(),
        });
    }
    fn move_to(&mut self, to: u32) {
        if to < self.tick {
            self.rig = CameraRig::default();
            self.camera_step(0);
            self.tick = 0;
        }
        if self.program.shots.is_empty() {
            self.tick = to;
            return;
        }
        while self.tick < to {
            self.tick += 1;
            self.camera_step(self.tick);
        }
    }
    /// A silent absolute scrub. Below the end, the existing play/pause selection is preserved.
    pub fn seek(&mut self, tick: u32) -> Result<(), String> {
        if tick > self.program.duration {
            return Err("seek exceeds timeline duration".into());
        }
        self.move_to(tick);
        self.include_start = false;
        if tick == self.program.duration {
            self.playing = false;
        }
        Ok(())
    }
    pub fn restart(&mut self) {
        self.move_to(0);
        self.include_start = true;
        self.play();
    }
    fn cross(&mut self, to: u32, skip: bool) -> Vec<Cue> {
        let lo = if self.include_start {
            self.tick
        } else {
            self.tick + 1
        };
        self.include_start = false;
        let cues = if lo > to {
            vec![]
        } else {
            self.program
                .events
                .range(lo..=to)
                .flat_map(|(_, v)| v.iter())
                .filter(|c| !skip || matches!(c, Cue::Script { required: true, .. }))
                .cloned()
                .collect()
        };
        self.move_to(to);
        if to == self.program.duration {
            self.playing = false;
        }
        cues
    }
    pub fn advance(&mut self, ticks: u32) -> Vec<Cue> {
        if !self.playing || ticks == 0 {
            return vec![];
        }
        self.cross(
            self.tick.saturating_add(ticks).min(self.program.duration),
            false,
        )
    }
    /// Ordered stateful script edges through this cursor, for restoring a game-owned
    /// checkpoint after a silent scrub. Calling this reader never dispatches an event.
    pub fn required_cues_at_cursor(&self) -> Vec<Cue> {
        self.program
            .events
            .range(..=self.tick)
            .flat_map(|(_, v)| v.iter())
            .filter(|c| matches!(c, Cue::Script { required: true, .. }))
            .cloned()
            .collect()
    }
    pub fn skip(&mut self) -> Vec<Cue> {
        self.cross(self.program.duration, true)
    }
    pub fn snapshot(&self) -> Frame {
        let tick = self.tick;
        let mut transforms = BTreeMap::new();
        let mut sprites = BTreeMap::new();
        for (actor, clips) in &self.program.movement {
            let end = clips.partition_point(|(at, _)| *at <= tick);
            if end > 0 {
                let (at, t) = &clips[end - 1];
                t.sample(u64::from(tick - *at), |_, v| {
                    transforms.insert(actor.clone(), v);
                });
            }
        }
        for (actor, clips) in &self.program.sprites {
            let end = clips.partition_point(|c| c.at <= tick);
            if end > 0 {
                let c = &clips[end - 1];
                sprites.insert(
                    actor.clone(),
                    SpriteState {
                        tag: c.value.clone(),
                        elapsed: tick - c.at,
                    },
                );
            }
        }
        let mut weather = WeatherState::CLEAR;
        if let Some((at, fronts)) = self
            .program
            .forecasts
            .iter()
            .rev()
            .find(|(at, _)| *at <= tick)
        {
            let mut atmosphere = fronts.clone();
            atmosphere.seek(u64::from(tick - *at));
            weather = atmosphere.weather();
        }
        Frame {
            tick,
            transforms,
            sprites,
            camera: self.rig.pose(),
            weather,
            subtitle: self
                .program
                .subtitles
                .iter()
                .find(|c| c.at <= tick && tick < c.at + c.ticks.get())
                .map(|c| c.message.clone()),
        }
    }
}
