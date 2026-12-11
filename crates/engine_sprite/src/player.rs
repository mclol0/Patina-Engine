//! [`AnimationPlayer`]: clip playback on whole fixed-step ticks or by distance moved.

use std::sync::Arc;

use engine_assets::Handle;
use engine_render::Sprite;

use crate::aseprite::PlayDirection;
use crate::set::AnimationSet;
use crate::timing::{duration_to_ticks, scaled_ticks};

/// How a clip repeats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlaybackMode {
    /// As authored: the tag's direction, looping forever unless the tag has a repeat count.
    #[default]
    FromClip,
    /// The tag's direction, looping forever.
    Loop,
    /// One pass in the tag's direction, then [`AnimationPlayer::is_finished`]. A ping-pong
    /// pass ends back on its first frame.
    Once,
    /// Ping-pong forever (starting from the end for reverse tags).
    PingPong,
}

/// What advances the frames.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum AnimationTiming {
    /// One tick per fixed step; frame durations are snapped to whole ticks
    /// `speed` divides the tick count of every frame.
    #[default]
    Ticks,
    /// One frame per `pixels_per_frame` pixels moved (walk cycles locked to movement). Time
    /// does not advance frames; `speed` multiplies the distance.
    Distance {
        /// Pixels of movement per frame.
        pixels_per_frame: f32,
    },
}

/// What happened during playback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnimationEventKind {
    /// A frame became current (also the first frame when a clip starts).
    FrameEntered {
        /// Frame index in the set.
        frame: usize,
        /// Position in the clip's play sequence.
        step: usize,
        /// The frame's event strings (cel user data).
        events: Vec<String>,
    },
    /// A looping clip wrapped back to its first step.
    Looped,
    /// A finite clip played its last step.
    Finished,
}

/// One playback event of a player.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnimationEvent {
    /// Name of the clip as requested with [`AnimationPlayer::play`].
    pub clip: Arc<str>,
    /// What happened.
    pub kind: AnimationEventKind,
}

#[derive(Debug, Clone)]
struct ActiveClip {
    requested: Arc<str>,
    resolved: Arc<str>,
    steps: Steps,
    looping: bool,
    flip_x: bool,
    flip_y: bool,
}

/// Plays clips of an [`AnimationSet`] (an ECS component).
///
/// With `SpriteAnimationPlugin`, the player advances one tick per fixed step (or by the
/// distance its `Transform` moved) and writes the current frame into the entity's `Sprite`:
/// image, source rect, pivot (in untrimmed space) and flips. Events go to
/// `Events<SpriteAnimationEvent>`. Without the plugin, drive it by hand with
/// [`tick`](Self::tick) / [`advance_distance`](Self::advance_distance), then
/// [`apply`](Self::apply) and [`drain_events`](Self::drain_events).
#[derive(Debug, Clone)]
pub struct AnimationPlayer {
    /// The animation set to play from.
    pub set: Handle<AnimationSet>,
    /// Playback speed multiplier (`1.0` = authored; `<= 0` pauses).
    pub speed: f32,
    /// Repeat behaviour.
    pub mode: PlaybackMode,
    /// Tick-based or distance-driven.
    pub timing: AnimationTiming,
    /// Extra horizontal mirror, combined (XOR) with the clip fallback's.
    pub flip_x: bool,
    /// Extra vertical mirror, combined (XOR) with the clip fallback's.
    pub flip_y: bool,
    /// Freezes playback on the current frame.
    pub paused: bool,
    requested: Option<Arc<str>>,
    restart: bool,
    #[cfg(any(feature = "aseprite-native", feature = "sprite-import"))]
    seen_revision: Option<u64>,
    active: Option<ActiveClip>,
    step: u64,
    ticks_in_frame: u32,
    distance: f32,
    finished: bool,
    pub(crate) last_position: Option<glam::Vec2>,
    events: Vec<AnimationEvent>,
}

impl AnimationPlayer {
    /// A player for `set` with nothing playing yet.
    pub fn new(set: Handle<AnimationSet>) -> Self {
        Self {
            set,
            speed: 1.0,
            mode: PlaybackMode::FromClip,
            timing: AnimationTiming::Ticks,
            flip_x: false,
            flip_y: false,
            paused: false,
            requested: None,
            restart: false,
            #[cfg(any(feature = "aseprite-native", feature = "sprite-import"))]
            seen_revision: None,
            active: None,
            step: 0,
            ticks_in_frame: 0,
            distance: 0.0,
            finished: false,
            last_position: None,
            events: Vec::new(),
        }
    }

    #[cfg(any(feature = "aseprite-native", feature = "sprite-import"))]
    pub(crate) fn observe_set_revision(&mut self, revision: u64) {
        if self.seen_revision.is_some_and(|r| r != revision) {
            self.restart = true;
        }
        self.seen_revision = Some(revision);
    }

    /// Builder: starts with `clip`.
    #[must_use]
    pub fn with_clip(mut self, clip: &str) -> Self {
        self.play(clip);
        self
    }

    /// Builder: sets the speed.
    #[must_use]
    pub fn with_speed(mut self, speed: f32) -> Self {
        self.speed = speed;
        self
    }

    /// Builder: sets the playback mode.
    #[must_use]
    pub fn with_mode(mut self, mode: PlaybackMode) -> Self {
        self.mode = mode;
        self
    }

    /// Builder: sets the timing.
    #[must_use]
    pub fn with_timing(mut self, timing: AnimationTiming) -> Self {
        self.timing = timing;
        self
    }

    /// Switches to `clip` (resolved through the set's fallback table on the next update).
    /// Requesting the clip that is already playing keeps its phase; use
    /// [`replay`](Self::replay) to restart it.
    pub fn play(&mut self, clip: &str) {
        if self.requested.as_deref() != Some(clip) {
            self.requested = Some(Arc::from(clip));
            self.restart = true;
        }
    }

    /// Restarts `clip` from its first step even if it is already playing.
    pub fn replay(&mut self, clip: &str) {
        self.requested = Some(Arc::from(clip));
        self.restart = true;
    }

    /// Stops playback; the sprite keeps its last frame.
    pub fn stop(&mut self) {
        self.requested = None;
        self.active = None;
        self.restart = false;
    }

    /// The clip name passed to the last `play` / `replay`.
    pub fn clip(&self) -> Option<&str> {
        self.requested.as_deref()
    }

    /// The clip actually playing after fallback resolution (`None` when the requested clip
    /// does not exist, or before the first update).
    pub fn resolved_clip(&self) -> Option<&str> {
        self.active.as_ref().map(|a| &*a.resolved)
    }

    /// Current frame index in the set.
    pub fn current_frame(&self) -> Option<usize> {
        self.active.as_ref().and_then(|a| a.steps.frame(self.step))
    }

    /// Position in the clip's play sequence (a ping-pong clip of 4 frames has 6 steps).
    pub fn current_step(&self) -> usize {
        usize::try_from(self.step).unwrap_or(usize::MAX)
    }

    /// Length of the play sequence (one loop, or the whole finite run).
    pub fn step_count(&self) -> usize {
        usize::try_from(self.step_count_u64()).unwrap_or(usize::MAX)
    }

    /// Exact count, including very long finite authored repeats on 32-bit targets.
    pub fn step_count_u64(&self) -> u64 {
        self.active.as_ref().map_or(0, |a| a.steps.len)
    }

    /// Whether a finite clip has played its last step.
    pub fn is_finished(&self) -> bool {
        self.finished
    }

    /// Combined flips (clip fallback XOR the player's own).
    pub fn flip(&self) -> (bool, bool) {
        let (fx, fy) = self
            .active
            .as_ref()
            .map_or((false, false), |a| (a.flip_x, a.flip_y));
        (fx ^ self.flip_x, fy ^ self.flip_y)
    }

    /// Events since the last [`drain_events`](Self::drain_events).
    pub fn events(&self) -> &[AnimationEvent] {
        &self.events
    }

    /// Takes the pending events.
    pub fn drain_events(&mut self) -> std::vec::Drain<'_, AnimationEvent> {
        self.events.drain(..)
    }

    /// Applies a pending `play` / `replay`: resolves the clip and enters its first frame.
    /// Returns `true` when the frame changed.
    pub fn resolve(&mut self, set: &AnimationSet) -> bool {
        if !self.restart {
            return false;
        }
        self.restart = false;
        let Some(requested) = self.requested.clone() else {
            return false;
        };
        self.step = 0;
        self.ticks_in_frame = 0;
        self.distance = 0.0;
        self.finished = false;
        self.active = set.resolve_clip(&requested).map(|resolved| {
            let clip = &set.clips()[resolved.clip];
            let (steps, looping) =
                Steps::new(clip.from, clip.to, clip.direction, clip.repeat, self.mode);
            ActiveClip {
                requested,
                resolved: Arc::clone(&clip.name),
                steps,
                looping,
                flip_x: resolved.flip_x,
                flip_y: resolved.flip_y,
            }
        });
        self.enter_step(set);
        self.active.is_some()
    }

    /// Advances one fixed-step tick (tick timing only). Returns `true` when the frame changed.
    ///
    /// The tick that starts a clip shows its first frame and does not count towards that
    /// frame's duration, so every frame stays on screen for exactly its snapped tick count.
    pub fn tick(&mut self, set: &AnimationSet, fixed_hz: f32) -> bool {
        if self.resolve(set) {
            return true;
        }
        if self.paused || self.finished || self.timing != AnimationTiming::Ticks {
            return false;
        }
        let Some(frame) = self.current_frame().and_then(|f| set.frame(f)) else {
            return false;
        };
        let Some(length) = scaled_ticks(duration_to_ticks(frame.duration_ms, fixed_hz), self.speed)
        else {
            return false;
        };
        self.ticks_in_frame += 1;
        if self.ticks_in_frame >= length {
            self.ticks_in_frame = 0;
            return self.advance_step(set);
        }
        false
    }

    /// Advances by `pixels` of movement (distance timing only). Returns `true` when the frame
    /// changed.
    pub fn advance_distance(&mut self, set: &AnimationSet, pixels: f32) -> bool {
        let mut changed = self.resolve(set);
        let AnimationTiming::Distance { pixels_per_frame } = self.timing else {
            return changed;
        };
        if self.paused
            || self.finished
            || pixels_per_frame.is_nan()
            || pixels_per_frame <= 0.0
            || !pixels.is_finite()
        {
            return changed;
        }
        self.distance += pixels.abs() * self.speed.max(0.0);
        while self.distance >= pixels_per_frame && !self.finished {
            self.distance -= pixels_per_frame;
            changed |= self.advance_step(set);
        }
        changed
    }

    /// Writes the current frame into `sprite`: image, source rect, pivot and flips. Does
    /// nothing while no clip is playing.
    pub fn apply(&self, set: &AnimationSet, sprite: &mut Sprite) {
        let Some(index) = self.current_frame() else {
            return;
        };
        let (Some(frame), Some(pivot)) = (set.frame(index), set.sprite_pivot(index)) else {
            return;
        };
        if &sprite.image != set.frame_image(index) {
            sprite.image = set.frame_image(index).clone();
        }
        sprite.source_rect = Some(frame.rect);
        sprite.pivot = pivot;
        (sprite.flip_x, sprite.flip_y) = self.flip();
    }

    fn advance_step(&mut self, set: &AnimationSet) -> bool {
        let Some(active) = &self.active else {
            return false;
        };
        let clip = Arc::clone(&active.requested);
        if self.step + 1 < active.steps.len {
            self.step += 1;
        } else if active.looping {
            self.step = 0;
            self.events.push(AnimationEvent {
                clip,
                kind: AnimationEventKind::Looped,
            });
        } else {
            self.finished = true;
            self.events.push(AnimationEvent {
                clip,
                kind: AnimationEventKind::Finished,
            });
            return false;
        }
        self.enter_step(set);
        true
    }

    fn enter_step(&mut self, set: &AnimationSet) {
        let Some(active) = &self.active else {
            return;
        };
        let Some(frame) = active.steps.frame(self.step) else {
            return;
        };
        self.events.push(AnimationEvent {
            clip: Arc::clone(&active.requested),
            kind: AnimationEventKind::FrameEntered {
                frame,
                step: self.current_step(),
                events: set
                    .frame(frame)
                    .map(|f| f.events.clone())
                    .unwrap_or_default(),
            },
        });
    }
}

/// Constant-space playback of an authored tag regardless of its repeat count.
#[derive(Debug, Clone)]
struct Steps {
    from: usize,
    to: usize,
    reverse: bool,
    cycle: u64,
    len: u64,
}
impl Steps {
    fn new(
        from: usize,
        to: usize,
        direction: PlayDirection,
        repeat: Option<u32>,
        mode: PlaybackMode,
    ) -> (Self, bool) {
        let reverse = matches!(
            direction,
            PlayDirection::Reverse | PlayDirection::PingPongReverse
        );
        let ping = mode == PlaybackMode::PingPong
            || matches!(
                direction,
                PlayDirection::PingPong | PlayDirection::PingPongReverse
            );
        let count = match mode {
            PlaybackMode::FromClip => repeat.filter(|&n| n > 0),
            PlaybackMode::Once => Some(1),
            PlaybackMode::Loop | PlaybackMode::PingPong => None,
        };
        let frames = (to - from) as u64 + 1;
        let cycle = if ping && frames > 1 {
            (frames - 1) * 2
        } else {
            frames
        };
        let len = count.map_or(cycle, |n| {
            cycle
                .saturating_mul(u64::from(n))
                .saturating_add(u64::from(ping && frames > 1))
        });
        (
            Self {
                from,
                to,
                reverse,
                cycle,
                len,
            },
            count.is_none(),
        )
    }
    fn frame(&self, step: u64) -> Option<usize> {
        if step >= self.len {
            return None;
        }
        let at = step % self.cycle;
        let span = (self.to - self.from) as u64;
        let offset = if at > span { self.cycle - at } else { at } as usize;
        Some(if self.reverse {
            self.to - offset
        } else {
            self.from + offset
        })
    }
}

#[cfg(test)]
fn build_steps(
    from: usize,
    to: usize,
    direction: PlayDirection,
    repeat: Option<u32>,
    mode: PlaybackMode,
) -> (Vec<usize>, bool) {
    let (seq, looping) = Steps::new(from, to, direction, repeat, mode);
    ((0..seq.len).filter_map(|i| seq.frame(i)).collect(), looping)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::aseprite::tests::ARRAY_JSON;
    use crate::fallback::{ClipFallback, ClipFallbackTable};
    use engine_assets::{AssetServer, ImageAsset};
    use glam::Vec2;

    fn set() -> (AnimationSet, Handle<AnimationSet>) {
        let mut server = AssetServer::new("");
        let image = server.insert(ImageAsset::solid(58, 24, [255; 4]));
        let set = AnimationSet::from_aseprite(ARRAY_JSON, image)
            .unwrap()
            .with_fallbacks(
                ClipFallbackTable::new()
                    .with("walk_left", ClipFallback::new("walk_right", true, false)),
            );
        let handle = server.insert(set.clone());
        (set, handle)
    }

    fn frames_over_ticks(
        player: &mut AnimationPlayer,
        set: &AnimationSet,
        ticks: usize,
    ) -> Vec<usize> {
        (0..ticks)
            .map(|_| {
                player.tick(set, 60.0);
                player.current_frame().unwrap()
            })
            .collect()
    }

    #[test]
    fn steps_cover_every_direction_and_repeat() {
        use crate::aseprite::PlayDirection::*;
        let fc = PlaybackMode::FromClip;
        assert_eq!(
            build_steps(0, 3, Forward, None, fc),
            (vec![0, 1, 2, 3], true)
        );
        assert_eq!(
            build_steps(0, 3, Reverse, None, fc),
            (vec![3, 2, 1, 0], true)
        );
        assert_eq!(
            build_steps(1, 3, PingPong, None, fc),
            (vec![1, 2, 3, 2], true)
        );
        assert_eq!(
            build_steps(0, 2, PingPongReverse, None, fc),
            (vec![2, 1, 0, 1], true)
        );
        // Aseprite repeat count: two ping-pong passes, ending back on the first frame.
        assert_eq!(
            build_steps(1, 3, PingPong, Some(2), fc),
            (vec![1, 2, 3, 2, 1, 2, 3, 2, 1], false)
        );
        assert_eq!(build_steps(0, 1, PingPong, None, fc), (vec![0, 1], true));
        assert_eq!(build_steps(2, 2, PingPong, None, fc), (vec![2], true));
        // Mode overrides.
        assert_eq!(
            build_steps(0, 3, Forward, Some(5), PlaybackMode::Once),
            (vec![0, 1, 2, 3], false)
        );
        assert_eq!(
            build_steps(0, 3, Forward, Some(5), PlaybackMode::Loop),
            (vec![0, 1, 2, 3], true)
        );
        assert_eq!(
            build_steps(0, 2, Reverse, None, PlaybackMode::PingPong),
            (vec![2, 1, 0, 1], true)
        );
        assert_eq!(
            build_steps(0, 2, Forward, None, PlaybackMode::PingPong),
            (vec![0, 1, 2, 1], true)
        );
    }

    #[test]
    fn tick_timing_uses_snapped_whole_tick_durations() {
        let (set, handle) = set();
        // walk_right: 100 ms (6 ticks), 125 ms (8 ticks), 100 ms (6), 50 ms (3), looping.
        let mut player = AnimationPlayer::new(handle).with_clip("walk_right");
        assert_eq!(player.current_frame(), None, "resolved on the first update");
        let frames = frames_over_ticks(&mut player, &set, 6 + 8 + 6 + 3 + 6);
        let expected: Vec<usize> = [(0, 6), (1, 8), (2, 6), (3, 3), (0, 6)]
            .iter()
            .flat_map(|&(frame, ticks)| std::iter::repeat_n(frame, ticks))
            .collect();
        assert_eq!(frames, expected);

        // Every visit to frame 1 lasts exactly 8 ticks (never 7 then 8).
        let frames = frames_over_ticks(&mut player, &set, 23 * 10);
        let mut runs = Vec::new();
        let mut run = 0;
        for pair in frames.windows(2) {
            run += 1;
            if pair[0] != pair[1] {
                if pair[0] == 1 {
                    runs.push(run);
                }
                run = 0;
            }
        }
        assert!(runs.len() >= 8);
        assert!(runs.iter().all(|&r| r == 8), "{runs:?}");

        // Double speed halves every frame length.
        let mut fast = AnimationPlayer::new(player.set.clone())
            .with_clip("walk_right")
            .with_speed(2.0);
        let frames = frames_over_ticks(&mut fast, &set, 12);
        assert_eq!(frames, vec![0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 3, 3]);
    }

    #[test]
    fn once_mode_finishes_and_reports_events() {
        let (set, handle) = set();
        let mut player = AnimationPlayer::new(handle)
            .with_clip("walk_right")
            .with_mode(PlaybackMode::Once);
        for _ in 0..200 {
            player.tick(&set, 60.0);
        }
        assert!(player.is_finished());
        assert_eq!(player.current_frame(), Some(3), "holds the last frame");
        let events: Vec<_> = player.drain_events().collect();
        let entered: Vec<usize> = events
            .iter()
            .filter_map(|e| match &e.kind {
                AnimationEventKind::FrameEntered { frame, .. } => Some(*frame),
                _ => None,
            })
            .collect();
        assert_eq!(entered, vec![0, 1, 2, 3]);
        assert_eq!(events.last().unwrap().kind, AnimationEventKind::Finished);
        // Frame 2 carries the "footstep" cel data.
        assert!(events.iter().any(|e| matches!(
            &e.kind,
            AnimationEventKind::FrameEntered { frame: 2, events, .. } if events == &["footstep"]
        )));
        assert!(player.events().is_empty());

        // `play` of the same clip keeps the state; `replay` restarts.
        player.play("walk_right");
        player.tick(&set, 60.0);
        assert!(player.is_finished());
        player.replay("walk_right");
        player.tick(&set, 60.0);
        assert!(!player.is_finished());
        assert_eq!(player.current_frame(), Some(0));
    }

    #[test]
    fn looping_and_pingpong_clips_emit_loop_events() {
        let (set, handle) = set();
        let mut player = AnimationPlayer::new(handle)
            .with_clip("back")
            .with_mode(PlaybackMode::Loop);
        // back: pingpong_reverse over frames 0..=2 -> 2, 1, 0, 1, (loop) 2 ...
        let mut seen = vec![];
        for _ in 0..40 {
            if player.tick(&set, 60.0) {
                seen.push(player.current_frame().unwrap());
            }
        }
        assert_eq!(&seen[..6], &[2, 1, 0, 1, 2, 1]);
        assert!(
            player
                .events()
                .iter()
                .any(|e| e.kind == AnimationEventKind::Looped)
        );
    }

    #[test]
    fn distance_timing_advances_one_frame_per_n_pixels() {
        let (set, handle) = set();
        let mut player = AnimationPlayer::new(handle)
            .with_clip("walk_right")
            .with_timing(AnimationTiming::Distance {
                pixels_per_frame: 8.0,
            });
        player.resolve(&set);
        assert_eq!(player.current_frame(), Some(0));
        // Time alone never advances a distance-driven clip.
        for _ in 0..100 {
            player.tick(&set, 60.0);
        }
        assert_eq!(player.current_frame(), Some(0));
        let mut frames = vec![];
        for _ in 0..12 {
            player.advance_distance(&set, 2.0); // 2 px per step: a new frame every 4 steps
            frames.push(player.current_frame().unwrap());
        }
        assert_eq!(frames, vec![0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3]);
        // A big jump advances several frames, and negative distances count as movement.
        player.advance_distance(&set, -24.0);
        assert_eq!(player.current_frame(), Some(2));
    }

    #[test]
    fn fallback_clips_flip_and_apply_writes_the_sprite() {
        let (set, handle) = set();
        let mut player = AnimationPlayer::new(handle).with_clip("walk_left");
        player.tick(&set, 60.0);
        assert_eq!(player.resolved_clip(), Some("walk_right"));
        assert_eq!(player.flip(), (true, false));
        player.flip_y = true;
        assert_eq!(player.flip(), (true, true));

        let mut sprite = Sprite::new(set.image.clone());
        // Advance into the trimmed frame 1.
        while player.current_frame() != Some(1) {
            player.tick(&set, 60.0);
        }
        player.apply(&set, &mut sprite);
        assert_eq!(
            sprite.source_rect,
            Some(engine_render::SpriteRect::new(16, 0, 10, 20))
        );
        assert_eq!(sprite.pivot, Vec2::new(5.0, 20.0));
        assert!(sprite.flip_x && sprite.flip_y);

        // A missing clip without fallback plays nothing and leaves the sprite alone.
        player.play("swim");
        player.tick(&set, 60.0);
        assert_eq!(player.current_frame(), None);
        assert_eq!(player.clip(), Some("swim"));
        let before = sprite.source_rect;
        player.apply(&set, &mut sprite);
        assert_eq!(sprite.source_rect, before);
    }
}
