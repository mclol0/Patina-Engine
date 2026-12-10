//! Fixed-tick, data-driven animation. The target key is game-defined; scene clips
//! use persistent entity and field IDs. No wall time or ECS handle enters a timeline.
//!
//! A play started before a fixed tick emits time zero on that tick. The final tick
//! writes its endpoints before its completion cue. Cancel leaves the last sampled
//! values in place. Parallel branches must own distinct fields. Separate plays write
//! in start order, so the most recently started play wins a simultaneous write.
mod ease;
use crate::Color;
pub use ease::{Ease, Family, Key};
use glam::Vec2;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    num::NonZeroU32,
};

/// Implement for game-specific value types. The endpoints have already been validated
/// when `mix` runs. Back and elastic easing can overshoot the unit interval.
pub trait Interpolate: Clone {
    fn compatible(&self, to: &Self) -> bool;
    fn mix(&self, to: &Self, fraction: f64) -> Self;
}

impl Interpolate for f32 {
    fn compatible(&self, to: &Self) -> bool {
        self.is_finite() && to.is_finite()
    }
    fn mix(&self, to: &Self, t: f64) -> Self {
        if t == 0. {
            return *self;
        }
        if t == 1. {
            return *to;
        }
        // Extrapolate in f64 so even opposite f32 extremes have a finite difference.
        let value = f64::from(*self) * (1. - t) + f64::from(*to) * t;
        value.clamp(f64::from(f32::MIN), f64::from(f32::MAX)) as f32
    }
}
impl Interpolate for Vec2 {
    fn compatible(&self, to: &Self) -> bool {
        self.is_finite() && to.is_finite()
    }
    fn mix(&self, to: &Self, t: f64) -> Self {
        Self::new(self.x.mix(&to.x, t), self.y.mix(&to.y, t))
    }
}
impl Interpolate for Color {
    fn compatible(&self, to: &Self) -> bool {
        self.to_array()
            .into_iter()
            .chain(to.to_array())
            .all(|v| (0.0..=1.0).contains(&v))
    }
    fn mix(&self, to: &Self, t: f64) -> Self {
        Self::rgba(
            self.r.mix(&to.r, t).clamp(0., 1.),
            self.g.mix(&to.g, t).clamp(0., 1.),
            self.b.mix(&to.b, t).clamp(0., 1.),
            self.a.mix(&to.a, t).clamp(0., 1.),
        )
    }
}

/// JSON shape for an authored clip. A ping-pong cycle includes the outward and return leg.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Clip<K, V> {
    Span {
        target: K,
        from: V,
        to: V,
        ticks: NonZeroU32,
        ease: Ease,
    },
    Delay(NonZeroU32),
    Sequence(Vec<Self>),
    Parallel(Vec<Self>),
    Repeat {
        cycles: NonZeroU32,
        #[serde(default)]
        ping_pong: bool,
        clip: Box<Self>,
    },
}

#[derive(Debug, Clone)]
enum Step<K, V> {
    Span(K, V, V, Ease, NonZeroU32),
    Delay,
    Group {
        parallel: bool,
        children: Vec<Timeline<K, V>>,
    },
    Loop {
        ping_pong: bool,
        child: Box<Timeline<K, V>>,
    },
}

/// Validated playback plan. Duration is computed once, using checked tick arithmetic.
#[derive(Debug, Clone)]
pub struct Timeline<K, V> {
    duration: u64,
    step: Step<K, V>,
}

impl<K: Ord + Clone, V: Interpolate> Clip<K, V> {
    pub fn compile(self) -> Result<Timeline<K, V>, &'static str> {
        self.build(0, &mut BTreeSet::new())
    }
    fn build(self, depth: u8, keys: &mut BTreeSet<K>) -> Result<Timeline<K, V>, &'static str> {
        if depth > 32 {
            return Err("clip nesting exceeds 32 levels");
        }
        let parallel = matches!(self, Self::Parallel(_));
        let (duration, step) = match self {
            Self::Span {
                target,
                from,
                to,
                ticks,
                ease,
            } => {
                if !from.compatible(&to) {
                    return Err("incompatible or non-finite tween endpoints");
                }
                ease.validate()?;
                keys.insert(target.clone());
                (
                    u64::from(ticks.get()),
                    Step::Span(target, from, to, ease, ticks),
                )
            }
            Self::Delay(n) => (u64::from(n.get()), Step::Delay),
            Self::Repeat {
                cycles,
                ping_pong,
                clip,
            } => {
                let child = clip.build(depth + 1, keys)?;
                let legs = u64::from(cycles.get()) * if ping_pong { 2 } else { 1 };
                let duration = child
                    .duration
                    .checked_mul(legs)
                    .ok_or("repeat duration overflows tick range")?;
                (
                    duration,
                    Step::Loop {
                        ping_pong,
                        child: Box::new(child),
                    },
                )
            }
            Self::Sequence(items) | Self::Parallel(items) => {
                if items.is_empty() {
                    return Err("clip group is empty");
                }
                let mut children = Vec::with_capacity(items.len());
                let mut duration = 0_u64;
                let mut group_keys = BTreeSet::new();
                for item in items {
                    let mut child_keys = BTreeSet::new();
                    let child = item.build(depth + 1, &mut child_keys)?;
                    if parallel && !group_keys.is_disjoint(&child_keys) {
                        return Err("parallel branches animate the same target");
                    }
                    group_keys.append(&mut child_keys);
                    duration = if parallel {
                        duration.max(child.duration)
                    } else {
                        duration
                            .checked_add(child.duration)
                            .ok_or("sequence duration overflows tick range")?
                    };
                    children.push(child);
                }
                keys.append(&mut group_keys);
                (duration, Step::Group { parallel, children })
            }
        };
        Ok(Timeline { duration, step })
    }
}

impl<K, V: Interpolate> Timeline<K, V> {
    pub fn duration_ticks(&self) -> u64 {
        self.duration
    }
    /// Emits started spans in authored order. A shorter parallel branch holds its
    /// endpoint. A delay makes no writes. At a sequence boundary the next span wins.
    pub fn sample(&self, tick: u64, mut write: impl FnMut(&K, V)) {
        self.visit(tick.min(self.duration), &mut write);
    }
    fn visit(&self, tick: u64, write: &mut impl FnMut(&K, V)) {
        match &self.step {
            Step::Delay => {}
            Step::Span(key, from, to, ease, length) => {
                // Leaf lengths are u32; each local tick fits exactly in f64.
                let t = tick as f64 / f64::from(length.get());
                write(key, from.mix(to, ease.sample(t)));
            }
            Step::Group { parallel, children } => {
                let mut remaining = tick;
                for child in children {
                    child.visit(remaining.min(child.duration), write);
                    if !parallel {
                        let Some(rest) = remaining.checked_sub(child.duration) else {
                            break;
                        };
                        remaining = rest;
                    }
                }
            }
            Step::Loop { ping_pong, child } => {
                let len = child.duration;
                // At a boundary, finish the preceding leg. The next tick starts
                // advancing on the new leg; time zero always samples the first leg.
                let leg = tick.saturating_sub(1) / len;
                let local = tick - leg * len;
                let local = if *ping_pong && leg % 2 == 1 {
                    len - local
                } else {
                    local
                };
                child.visit(local, write);
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct TweenId(u64);

struct Play<K, V> {
    timeline: Timeline<K, V>,
    elapsed: u64,
    cue: Option<String>,
}

pub struct Tweens<K, V> {
    last_id: u64,
    active: BTreeMap<TweenId, Play<K, V>>,
}

impl<K, V> Default for Tweens<K, V> {
    fn default() -> Self {
        Self {
            last_id: 0,
            active: BTreeMap::new(),
        }
    }
}
impl<K, V: Interpolate> Tweens<K, V> {
    pub fn play(
        &mut self,
        timeline: Timeline<K, V>,
        completion: Option<String>,
    ) -> Result<TweenId, &'static str> {
        self.last_id = self
            .last_id
            .checked_add(1)
            .ok_or("tween ID space exhausted")?;
        let id = TweenId(self.last_id);
        self.active.insert(
            id,
            Play {
                timeline,
                elapsed: 0,
                cue: completion,
            },
        );
        Ok(id)
    }
    pub fn cancel(&mut self, id: TweenId) -> bool {
        self.active.remove(&id).is_some()
    }
    pub fn is_empty(&self) -> bool {
        self.active.is_empty()
    }
    pub fn step(
        &mut self,
        mut write: impl FnMut(TweenId, &K, V),
        mut completed: impl FnMut(TweenId, Option<&str>),
    ) {
        self.active.retain(|&id, play| {
            play.timeline
                .sample(play.elapsed, |key, value| write(id, key, value));
            if play.elapsed == play.timeline.duration {
                completed(id, play.cue.as_deref());
                false
            } else {
                play.elapsed += 1;
                true
            }
        });
    }
}

#[cfg(test)]
mod tests;
