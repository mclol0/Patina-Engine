//! Deterministic world clock: continuous time of day, day count and year position (ADR-0008).
//!
//! - [`WorldTime`] is one instant: a whole `day` plus `seconds_of_day` in
//!   `[0, SECONDS_PER_DAY)`. One world day is always 86 400 world seconds and one world hour is
//!   3 600, whatever the real length of a day.
//! - [`WorldClock`] advances that instant by explicit simulation seconds only
//!   ([`WorldClock::advance`]). It never reads `std::time` or `web_time`, so a server, a client
//!   and a headless test step it identically.
//! - The rate is `86 400 / day_length_secs × time_scale` world seconds per simulation second.
//!   Games choose their own day length, calendar and season names.
//!
//! # Precision and determinism
//!
//! The time of day never exceeds 86 400 and the day count is an integer, so precision does not
//! decay with session length (the `f64` step at 86 400 is about 1.5e-11 s). The clock uses only
//! IEEE addition, multiplication, division, rounding and `rem_euclid` (no trigonometry), so the
//! same inputs give bit-identical results on native targets and `wasm32`.
//!
//! # Server authority
//!
//! A server owns a `WorldClock`, advances it from its own step and sends
//! [`WorldClock::authority_state`] (or just [`WorldClock::time`]); the wire format is the
//! game's. A client feeds what it receives to [`WorldClock::sync_state`] (or
//! [`WorldClock::sync_to`]):
//! - the first sync after creation (or after [`WorldClock::set_time`]) snaps;
//! - errors larger than [`ClockSyncSettings::snap_threshold_secs`] snap;
//! - while the local clock is stopped (paused or time scale 0) any error snaps, because there is
//!   no motion to hide a slew in;
//! - otherwise the error is slewed away over the next advances, at most
//!   [`ClockSyncSettings::max_slew`] of each nominal step, so the clock never runs backwards
//!   except across a snap. Every snap increments [`WorldClock::snap_count`].

use serde::{Deserialize, Serialize};

use crate::environment::ClockSnapshot;

/// A world-clock instant: whole `day` plus `seconds_of_day` in `[0, SECONDS_PER_DAY)`.
///
/// Serde-serializable so games can send it as the authoritative server field. Values built by
/// hand or deserialised may be out of range; [`WorldTime::normalized`] (also applied by
/// [`WorldClock::set_time`] and [`WorldClock::sync_to`]) folds them back.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WorldTime {
    /// Whole days since day 0 (may be negative).
    pub day: i64,
    /// World seconds since the start of `day`, in `[0, SECONDS_PER_DAY)` when normalised.
    pub seconds_of_day: f64,
}

impl WorldTime {
    /// World seconds in one world day.
    pub const SECONDS_PER_DAY: f64 = 86_400.0;
    /// World seconds in one world hour.
    pub const SECONDS_PER_HOUR: f64 = 3_600.0;
    /// Midnight of day 0.
    pub const ZERO: Self = Self {
        day: 0,
        seconds_of_day: 0.0,
    };

    /// Normalised constructor.
    ///
    /// Whole days are carried out of `seconds_of_day` (negative values borrow from `day`), a
    /// rounding result of exactly 86 400 is folded into the next day, the day saturates at the
    /// `i64` range, and non-finite seconds become `0.0`.
    pub fn new(day: i64, seconds_of_day: f64) -> Self {
        if !seconds_of_day.is_finite() {
            return Self {
                day,
                seconds_of_day: 0.0,
            };
        }
        let mut secs = seconds_of_day.rem_euclid(Self::SECONDS_PER_DAY);
        let mut whole_days = ((seconds_of_day - secs) / Self::SECONDS_PER_DAY).round();
        // `rem_euclid` of a tiny negative value rounds up to exactly one day.
        if secs >= Self::SECONDS_PER_DAY {
            secs = 0.0;
            whole_days += 1.0;
        }
        // Also folds `-0.0` into `0.0`.
        if secs <= 0.0 {
            secs = 0.0;
        }
        Self {
            // `as` saturates at the `i64` range.
            day: day.saturating_add(whole_days as i64),
            seconds_of_day: secs,
        }
    }

    /// `new(day, hour * SECONDS_PER_HOUR)`.
    pub fn from_hour(day: i64, hour: f64) -> Self {
        Self::new(day, hour * Self::SECONDS_PER_HOUR)
    }

    /// Re-normalises a hand-built or deserialised value (`Self::new(self.day, self.seconds_of_day)`).
    #[must_use]
    pub fn normalized(self) -> Self {
        Self::new(self.day, self.seconds_of_day)
    }

    /// Hour of the day in `[0, 24)`.
    pub fn hour(&self) -> f64 {
        (self.seconds_of_day / Self::SECONDS_PER_HOUR).clamp(0.0, 24.0f64.next_down())
    }

    /// Fraction of the day in `[0, 1)`.
    pub fn day_fraction(&self) -> f64 {
        (self.seconds_of_day / Self::SECONDS_PER_DAY).clamp(0.0, 1.0f64.next_down())
    }

    /// `self` moved by `world_secs` (may be negative), normalised. A non-finite offset returns
    /// `self` unchanged.
    #[must_use]
    pub fn offset_by(self, world_secs: f64) -> Self {
        if !world_secs.is_finite() {
            return self;
        }
        Self::new(self.day, self.seconds_of_day + world_secs)
    }

    /// Signed world seconds from `earlier` to `self`:
    /// `(day − earlier.day) × 86 400 + (seconds_of_day − earlier.seconds_of_day)`, with a
    /// saturating day difference.
    pub fn seconds_since(&self, earlier: WorldTime) -> f64 {
        self.day.saturating_sub(earlier.day) as f64 * Self::SECONDS_PER_DAY
            + (self.seconds_of_day - earlier.seconds_of_day)
    }
}

/// How [`WorldClock::sync_to`] reconciles the local clock with an authoritative time.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClockSyncSettings {
    /// Errors larger than this (absolute world seconds) snap instead of slewing. Default `900.0`
    /// (15 world minutes). Non-finite or negative values fall back to the default.
    pub snap_threshold_secs: f64,
    /// Maximum slew as a fraction of the nominal per-step advance, clamped to `[0, 1]`
    /// (default `0.25`). Because it is at most 1, a slewing clock never runs backwards.
    pub max_slew: f64,
}

impl ClockSyncSettings {
    /// The defaults: snap beyond 900 world seconds, slew by at most 25 % of each step.
    pub const DEFAULT: Self = Self {
        snap_threshold_secs: 900.0,
        max_slew: 0.25,
    };

    fn sanitized(self) -> Self {
        let snap_threshold_secs =
            if self.snap_threshold_secs.is_finite() && self.snap_threshold_secs >= 0.0 {
                self.snap_threshold_secs
            } else {
                Self::DEFAULT.snap_threshold_secs
            };
        let max_slew = if self.max_slew.is_finite() {
            self.max_slew.clamp(0.0, 1.0)
        } else {
            Self::DEFAULT.max_slew
        };
        Self {
            snap_threshold_secs,
            max_slew,
        }
    }
}

impl Default for ClockSyncSettings {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Result of [`WorldClock::sync_to`] and [`WorldClock::sync_state`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ClockSyncOutcome {
    /// The error is within the threshold and is absorbed over the next advances. `error_secs`
    /// (authoritative minus local, world seconds) may be `0.0`.
    Slewing {
        /// Authoritative minus local time, in world seconds.
        error_secs: f64,
    },
    /// The clock jumped to the authoritative time (first sync, error beyond the threshold, or
    /// a stopped clock).
    Snapped {
        /// Authoritative minus local time before the jump, in world seconds.
        error_secs: f64,
    },
    /// Non-finite input: nothing changed.
    Ignored,
}

/// Game-agnostic season position: the year split into `count` equal seasons, starting at year
/// fraction 0. Games map `index` to their own names.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SeasonPosition {
    /// Current season, in `0..count`.
    pub index: u32,
    /// Number of seasons in the year (`>= 1`).
    pub count: u32,
    /// Progress through the current season, in `[0, 1)`.
    pub fraction: f64,
}

impl SeasonPosition {
    /// Season position at `year_fraction` with `count` equal seasons.
    ///
    /// `count` is clamped to `>= 1`. The fraction is wrapped into `[0, 1)` (non-finite values
    /// count as `0`); `index = floor(f × count)`, clamped to `count − 1`.
    pub fn from_year_fraction(year_fraction: f64, count: u32) -> Self {
        let count = count.max(1);
        let mut f = if year_fraction.is_finite() {
            year_fraction.rem_euclid(1.0)
        } else {
            0.0
        };
        if f >= 1.0 {
            f = 0.0;
        }
        let scaled = f * f64::from(count);
        let index = (scaled.floor() as u32).min(count - 1);
        let fraction = (scaled - f64::from(index)).clamp(0.0, 1.0f64.next_down());
        Self {
            index,
            count,
            fraction,
        }
    }
}

/// The authoritative clock state a server sends to clients: the time plus everything that
/// decides how it moves (rate, calendar and pause).
///
/// Build it with [`WorldClock::authority_state`] (or [`WorldClockState::new`]) and apply it
/// with [`WorldClock::sync_state`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorldClockState {
    /// The authoritative instant.
    pub time: WorldTime,
    /// Simulation seconds per world day at time scale 1.
    pub day_length_secs: f64,
    /// Multiplier on the clock rate (`0` stops it).
    pub time_scale: f64,
    /// Days per year (`>= 1`).
    pub days_per_year: u32,
    /// Whether the clock is paused.
    pub paused: bool,
}

impl WorldClockState {
    /// State with every field given explicitly.
    pub fn new(
        time: WorldTime,
        day_length_secs: f64,
        time_scale: f64,
        days_per_year: u32,
        paused: bool,
    ) -> Self {
        Self {
            time,
            day_length_secs,
            time_scale,
            days_per_year,
            paused,
        }
    }
}

impl Default for WorldClockState {
    fn default() -> Self {
        WorldClock::default().authority_state()
    }
}

/// Continuous world time of day, day count and year position (a resource).
///
/// It is advanced only by explicit [`advance`](Self::advance) calls. A client reconciles it
/// with server time through [`sync_state`](Self::sync_state) or [`sync_to`](Self::sync_to)
/// (see the module docs).
#[derive(Debug, Clone, PartialEq)]
pub struct WorldClock {
    time: WorldTime,
    day_length_secs: f64,
    time_scale: f64,
    days_per_year: u32,
    paused: bool,
    sync: ClockSyncSettings,
    pending_correction: f64,
    snap_count: u64,
    synced: bool,
}

impl Default for WorldClock {
    /// 12:00 of day 0 (so an unconfigured world starts in daylight), real-time day length.
    fn default() -> Self {
        Self::new(WorldTime::from_hour(0, 12.0))
    }
}

impl WorldClock {
    /// Default day length: a real-time day. Games set their own.
    pub const DEFAULT_DAY_LENGTH_SECS: f64 = 86_400.0;
    /// Default calendar length in days.
    pub const DEFAULT_DAYS_PER_YEAR: u32 = 365;

    /// Clock starting at `start` (normalised), with the default day length, time scale 1,
    /// the default calendar and default sync settings.
    pub fn new(start: WorldTime) -> Self {
        Self {
            time: start.normalized(),
            day_length_secs: Self::DEFAULT_DAY_LENGTH_SECS,
            time_scale: 1.0,
            days_per_year: Self::DEFAULT_DAYS_PER_YEAR,
            paused: false,
            sync: ClockSyncSettings::DEFAULT,
            pending_correction: 0.0,
            snap_count: 0,
            synced: false,
        }
    }

    /// Builder for [`set_day_length_secs`](Self::set_day_length_secs).
    #[must_use]
    pub fn with_day_length_secs(mut self, secs: f64) -> Self {
        self.set_day_length_secs(secs);
        self
    }

    /// Builder for [`set_time_scale`](Self::set_time_scale).
    #[must_use]
    pub fn with_time_scale(mut self, scale: f64) -> Self {
        self.set_time_scale(scale);
        self
    }

    /// Builder for [`set_days_per_year`](Self::set_days_per_year).
    #[must_use]
    pub fn with_days_per_year(mut self, days: u32) -> Self {
        self.set_days_per_year(days);
        self
    }

    /// Builder for [`set_sync_settings`](Self::set_sync_settings).
    #[must_use]
    pub fn with_sync_settings(mut self, sync: ClockSyncSettings) -> Self {
        self.set_sync_settings(sync);
        self
    }

    // ----- stepping -------------------------------------------------------------------------

    /// Advances by `dt_secs` simulation seconds and returns the world seconds actually advanced
    /// (`>= 0`, including any slew correction).
    ///
    /// No-op returning `0.0` when paused, when `dt_secs` is not finite or `<= 0`, or when the
    /// nominal world step is not finite (an extreme rate). Otherwise
    /// `world_dt = dt × rate`, `corr = clamp(pending, ±max_slew × world_dt)`,
    /// `pending −= corr`, and the time moves by `world_dt + corr`.
    pub fn advance(&mut self, dt_secs: f64) -> f64 {
        if self.paused || !dt_secs.is_finite() || dt_secs <= 0.0 {
            return 0.0;
        }
        let world_dt = dt_secs * self.nominal_rate();
        if !world_dt.is_finite() || world_dt <= 0.0 {
            return 0.0;
        }
        let bound = (self.sync.max_slew * world_dt).max(0.0);
        let correction = self.pending_correction.clamp(-bound, bound);
        self.pending_correction -= correction;
        let step = world_dt + correction;
        self.time = self.time.offset_by(step);
        step
    }

    // ----- authority ------------------------------------------------------------------------

    /// Hard set (load, teleport, debug): jumps to `time` (normalised), clears the pending
    /// correction and increments [`snap_count`](Self::snap_count). The next sync snaps.
    pub fn set_time(&mut self, time: WorldTime) {
        self.jump_to(time.normalized());
        self.synced = false;
    }

    /// Reconciles the clock with an authoritative time (latency-compensated by the caller if
    /// wanted). See the module docs for when it snaps; otherwise the error replaces any older
    /// pending correction and is slewed away by [`advance`](Self::advance).
    ///
    /// The error is `authoritative.seconds_since(self.time())`, so it is day-aware across
    /// midnight. Non-finite input returns [`ClockSyncOutcome::Ignored`].
    pub fn sync_to(&mut self, authoritative: WorldTime) -> ClockSyncOutcome {
        if !authoritative.seconds_of_day.is_finite() {
            return ClockSyncOutcome::Ignored;
        }
        let target = authoritative.normalized();
        let error_secs = target.seconds_since(self.time);
        let rate = self.world_seconds_per_second();
        let stopped = !rate.is_finite() || rate <= 0.0;
        if !self.synced
            || !error_secs.is_finite()
            || error_secs.abs() > self.sync.snap_threshold_secs
            || (stopped && error_secs != 0.0)
        {
            self.jump_to(target);
            self.synced = true;
            return ClockSyncOutcome::Snapped { error_secs };
        }
        self.pending_correction = error_secs;
        ClockSyncOutcome::Slewing { error_secs }
    }

    /// Applies an authoritative [`WorldClockState`]: adopts its day length, time scale,
    /// calendar and pause first (invalid values are ignored as by the setters), then reconciles
    /// the time with [`sync_to`](Self::sync_to). A non-finite time returns
    /// [`ClockSyncOutcome::Ignored`] and changes nothing.
    pub fn sync_state(&mut self, state: &WorldClockState) -> ClockSyncOutcome {
        if !state.time.seconds_of_day.is_finite() {
            return ClockSyncOutcome::Ignored;
        }
        self.set_day_length_secs(state.day_length_secs);
        self.set_time_scale(state.time_scale);
        self.set_days_per_year(state.days_per_year);
        self.paused = state.paused;
        self.sync_to(state.time)
    }

    /// The state a server sends: time, day length, time scale, calendar and pause.
    pub fn authority_state(&self) -> WorldClockState {
        WorldClockState {
            time: self.time,
            day_length_secs: self.day_length_secs,
            time_scale: self.time_scale,
            days_per_year: self.days_per_year,
            paused: self.paused,
        }
    }

    /// Error (world seconds) still waiting to be slewed away.
    pub fn pending_correction_secs(&self) -> f64 {
        self.pending_correction
    }

    /// Number of discontinuities so far ([`set_time`](Self::set_time) and snapping syncs).
    /// Consumers compare it between frames to reset any smoothing.
    pub fn snap_count(&self) -> u64 {
        self.snap_count
    }

    /// Whether a sync has been applied since creation or the last [`set_time`](Self::set_time).
    pub fn is_synced(&self) -> bool {
        self.synced
    }

    fn jump_to(&mut self, time: WorldTime) {
        self.time = time;
        self.pending_correction = 0.0;
        self.snap_count = self.snap_count.wrapping_add(1);
    }

    // ----- settings -------------------------------------------------------------------------

    /// Simulation seconds per world day at time scale 1.
    pub fn day_length_secs(&self) -> f64 {
        self.day_length_secs
    }

    /// Sets the day length. Non-finite or non-positive values are ignored (with a warning).
    /// The time of day is kept; only the rate changes.
    pub fn set_day_length_secs(&mut self, secs: f64) {
        if secs.is_finite() && secs > 0.0 {
            self.day_length_secs = secs;
        } else {
            log::warn!("WorldClock: ignoring invalid day length {secs}");
        }
    }

    /// Multiplier on the clock rate.
    pub fn time_scale(&self) -> f64 {
        self.time_scale
    }

    /// Sets the time scale. Non-finite values are ignored (with a warning); negative values
    /// become `0` (the clock stops; it never runs backwards).
    pub fn set_time_scale(&mut self, scale: f64) {
        if !scale.is_finite() {
            log::warn!("WorldClock: ignoring invalid time scale {scale}");
            return;
        }
        self.time_scale = if scale > 0.0 { scale } else { 0.0 };
    }

    /// Days per year.
    pub fn days_per_year(&self) -> u32 {
        self.days_per_year
    }

    /// Sets the days per year (`0` becomes `1`).
    pub fn set_days_per_year(&mut self, days: u32) {
        self.days_per_year = days.max(1);
    }

    /// Current sync settings.
    pub fn sync_settings(&self) -> ClockSyncSettings {
        self.sync
    }

    /// Sets the sync settings (`max_slew` clamped to `[0, 1]`; an invalid threshold falls back
    /// to the default).
    pub fn set_sync_settings(&mut self, sync: ClockSyncSettings) {
        self.sync = sync.sanitized();
    }

    /// Whether the clock is paused.
    pub fn is_paused(&self) -> bool {
        self.paused
    }

    /// Pauses or resumes the clock.
    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
    }

    /// Nominal rate in world seconds per simulation second (no slew):
    /// `86 400 / day_length × time_scale`, or `0` when paused.
    pub fn world_seconds_per_second(&self) -> f64 {
        if self.paused {
            0.0
        } else {
            self.nominal_rate()
        }
    }

    fn nominal_rate(&self) -> f64 {
        WorldTime::SECONDS_PER_DAY / self.day_length_secs * self.time_scale
    }

    // ----- reads ----------------------------------------------------------------------------

    /// Current instant.
    pub fn time(&self) -> WorldTime {
        self.time
    }

    /// Current day.
    pub fn day(&self) -> i64 {
        self.time.day
    }

    /// World seconds since the start of the current day, in `[0, 86 400)`.
    pub fn seconds_of_day(&self) -> f64 {
        self.time.seconds_of_day
    }

    /// Hour of the day in `[0, 24)`.
    pub fn hour(&self) -> f64 {
        self.time.hour()
    }

    /// Fraction of the day in `[0, 1)`.
    pub fn day_fraction(&self) -> f64 {
        self.time.day_fraction()
    }

    /// Current year (`day.div_euclid(days_per_year)`; negative before day 0).
    pub fn year(&self) -> i64 {
        self.time.day.div_euclid(i64::from(self.days_per_year))
    }

    /// Day within the current year, in `0..days_per_year`.
    pub fn day_of_year(&self) -> u32 {
        self.time.day.rem_euclid(i64::from(self.days_per_year)) as u32
    }

    /// Fraction of the year in `[0, 1)`: `(day_of_year + day_fraction) / days_per_year`.
    pub fn year_fraction(&self) -> f64 {
        let f = (f64::from(self.day_of_year()) + self.time.day_fraction())
            / f64::from(self.days_per_year);
        f.min(1.0f64.next_down())
    }

    /// Season position with `seasons_per_year` equal seasons starting at year fraction 0.
    pub fn season(&self, seasons_per_year: u32) -> SeasonPosition {
        SeasonPosition::from_year_fraction(self.year_fraction(), seasons_per_year)
    }

    /// Copy of the clock for [`crate::environment::Environment`].
    pub fn snapshot(&self) -> ClockSnapshot {
        ClockSnapshot {
            day: self.time.day,
            seconds_of_day: self.time.seconds_of_day,
            hour: self.hour(),
            day_fraction: self.day_fraction(),
            year: self.year(),
            day_of_year: self.day_of_year(),
            days_per_year: self.days_per_year,
            year_fraction: self.year_fraction(),
            world_seconds_per_second: self.world_seconds_per_second(),
            paused: self.paused,
            snap_count: self.snap_count,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EPS: f64 = 1e-9;

    /// A clock that has already received its first ("connect") sync, so later syncs may slew.
    fn connected(mut clock: WorldClock) -> WorldClock {
        let now = clock.time();
        assert!(matches!(
            clock.sync_to(now),
            ClockSyncOutcome::Snapped { .. }
        ));
        clock
    }

    #[test]
    fn world_time_new_normalises_into_days() {
        assert_eq!(WorldTime::new(0, -3_600.0), WorldTime::from_hour(-1, 23.0));
        assert_eq!(WorldTime::new(0, -3_600.0).day, -1);
        assert_eq!(WorldTime::new(0, -3_600.0).seconds_of_day, 82_800.0);
        let t = WorldTime::new(0, 2.0 * 86_400.0 + 5.0);
        assert_eq!((t.day, t.seconds_of_day), (2, 5.0));
        // A tiny negative value would round to 86 400; it folds to day 0, 0.0.
        let t = WorldTime::new(0, -1e-20);
        assert_eq!((t.day, t.seconds_of_day), (0, 0.0));
        assert!(t.seconds_of_day.is_sign_positive());
        let t = WorldTime::new(3, -0.0);
        assert!(t.seconds_of_day.is_sign_positive() && t.day == 3);
        // Non-finite seconds become 0.
        assert_eq!(WorldTime::new(7, f64::NAN), WorldTime::new(7, 0.0));
        assert_eq!(WorldTime::new(7, f64::INFINITY), WorldTime::new(7, 0.0));
        // Exactly one day carries.
        assert_eq!(WorldTime::new(-2, 86_400.0), WorldTime::new(-1, 0.0));
        // Days saturate.
        assert_eq!(WorldTime::new(i64::MAX, 86_400.0 * 3.0).day, i64::MAX);
        assert_eq!(WorldTime::new(i64::MIN, -1.0).day, i64::MIN);
        // `normalized` folds a hand-built value.
        let raw = WorldTime {
            day: 1,
            seconds_of_day: -86_400.0 * 1.5,
        };
        assert_eq!(raw.normalized(), WorldTime::new(-1, 43_200.0));
    }

    #[test]
    fn world_time_hour_fraction_and_seconds_since_across_midnight() {
        let late = WorldTime::new(4, 86_390.0);
        let early = WorldTime::new(5, 20.0);
        assert!((late.hour() - 86_390.0 / 3_600.0).abs() < EPS);
        assert!((early.day_fraction() - 20.0 / 86_400.0).abs() < EPS);
        assert_eq!(early.seconds_since(late), 30.0);
        assert_eq!(late.seconds_since(early), -30.0);
        assert_eq!(late.offset_by(30.0), early);
        assert_eq!(early.offset_by(-30.0), late);
        assert_eq!(late.offset_by(f64::NAN), late);
        assert_eq!(late.offset_by(f64::INFINITY), late);
        let max = WorldTime::new(0, 86_400.0f64.next_down());
        assert!(max.hour() < 24.0 && max.day_fraction() < 1.0);
        assert_eq!(WorldTime::ZERO.hour(), 0.0);
    }

    #[test]
    fn default_clock_starts_at_hour_12_day_zero_real_time() {
        let clock = WorldClock::default();
        assert_eq!(clock.day(), 0);
        assert_eq!(clock.hour(), 12.0);
        assert_eq!(clock.seconds_of_day(), 43_200.0);
        assert_eq!(clock.world_seconds_per_second(), 1.0);
        assert_eq!(clock.day_length_secs(), WorldClock::DEFAULT_DAY_LENGTH_SECS);
        assert_eq!(clock.days_per_year(), WorldClock::DEFAULT_DAYS_PER_YEAR);
        assert_eq!(clock.sync_settings(), ClockSyncSettings::default());
        assert!(!clock.is_paused() && !clock.is_synced());
        assert_eq!(
            (clock.snap_count(), clock.pending_correction_secs()),
            (0, 0.0)
        );
    }

    #[test]
    fn advance_scales_by_day_length_and_time_scale() {
        let mut clock = WorldClock::new(WorldTime::ZERO).with_day_length_secs(1_440.0);
        assert_eq!(clock.world_seconds_per_second(), 60.0);
        assert_eq!(clock.advance(1.0), 60.0);
        assert_eq!(clock.seconds_of_day(), 60.0);
        clock.set_time_scale(2.0);
        assert_eq!(clock.advance(1.0), 120.0);
        assert_eq!(clock.seconds_of_day(), 180.0);
        assert_eq!(clock.world_seconds_per_second(), 120.0);
    }

    #[test]
    fn advance_wraps_midnight_and_rolls_day() {
        let mut clock = WorldClock::new(WorldTime::new(0, 86_370.0));
        assert_eq!(clock.advance(60.0), 60.0);
        assert_eq!(clock.time(), WorldTime::new(1, 30.0));
        assert_eq!(clock.day(), 1);
    }

    #[test]
    fn advance_carries_multiple_days_in_one_step() {
        let mut clock = WorldClock::default();
        clock.advance(3.5 * 86_400.0);
        assert_eq!(clock.time(), WorldTime::new(4, 0.0));
        let mut fast = WorldClock::new(WorldTime::ZERO).with_day_length_secs(100.0);
        fast.advance(350.0);
        assert_eq!(fast.time(), WorldTime::new(3, 43_200.0));
    }

    #[test]
    fn paused_clock_neither_advances_nor_slews() {
        let mut clock = connected(WorldClock::default());
        let target = clock.time().offset_by(10.0);
        assert_eq!(
            clock.sync_to(target),
            ClockSyncOutcome::Slewing { error_secs: 10.0 }
        );
        clock.set_paused(true);
        let before = clock.time();
        for _ in 0..10 {
            assert_eq!(clock.advance(1.0), 0.0);
        }
        assert_eq!(clock.time(), before);
        assert_eq!(clock.pending_correction_secs(), 10.0);
        assert_eq!(clock.world_seconds_per_second(), 0.0);
        clock.set_paused(false);
        assert!(clock.advance(1.0) > 1.0);
    }

    #[test]
    fn zero_and_negative_time_scale_freeze_never_reverse() {
        let mut clock = WorldClock::default();
        let before = clock.time();
        clock.set_time_scale(0.0);
        assert_eq!(clock.advance(5.0), 0.0);
        clock.set_time_scale(-3.0);
        assert_eq!(clock.time_scale(), 0.0);
        assert_eq!(clock.advance(5.0), 0.0);
        assert_eq!(clock.time(), before);
        assert_eq!(clock.world_seconds_per_second(), 0.0);
    }

    #[test]
    fn invalid_dt_and_settings_are_ignored() {
        let mut clock = WorldClock::default().with_day_length_secs(600.0);
        let before = clock.clone();
        for dt in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0, 0.0, -0.0] {
            assert_eq!(clock.advance(dt), 0.0, "{dt}");
        }
        for secs in [0.0, -5.0, f64::NAN, f64::INFINITY] {
            clock.set_day_length_secs(secs);
        }
        clock.set_time_scale(f64::NAN);
        clock.set_time_scale(f64::INFINITY);
        assert_eq!(clock, before);
        clock.set_days_per_year(0);
        assert_eq!(clock.days_per_year(), 1);
        clock.set_sync_settings(ClockSyncSettings {
            snap_threshold_secs: f64::NAN,
            max_slew: 7.0,
        });
        assert_eq!(clock.sync_settings().snap_threshold_secs, 900.0);
        assert_eq!(clock.sync_settings().max_slew, 1.0);
        clock.set_sync_settings(ClockSyncSettings {
            snap_threshold_secs: -1.0,
            max_slew: f64::NAN,
        });
        assert_eq!(clock.sync_settings(), ClockSyncSettings::DEFAULT);
    }

    #[test]
    fn extreme_rates_are_ignored_without_panicking() {
        // max_slew 0 and an infinite world step would make clamp(-NaN, NaN) panic.
        let mut clock = connected(
            WorldClock::default()
                .with_day_length_secs(1e-300)
                .with_sync_settings(ClockSyncSettings {
                    snap_threshold_secs: 900.0,
                    max_slew: 0.0,
                }),
        );
        clock.sync_to(clock.time().offset_by(5.0));
        let before = clock.time();
        assert_eq!(clock.advance(1e10), 0.0);
        assert_eq!(clock.time(), before);
        assert_eq!(clock.pending_correction_secs(), 5.0);
        let mut huge = WorldClock::default().with_time_scale(1e300);
        assert_eq!(huge.advance(1e300), 0.0);
        assert_eq!(huge.time(), WorldClock::default().time());
    }

    #[test]
    fn long_run_precision_over_one_thousand_world_days() {
        // 60 s days at 60 Hz: 24 world seconds per step, 3.6 M steps = 1000 world days. A 61 s
        // day gives a step that is not exactly representable, so rounding really accumulates.
        for day_length in [60.0, 61.0] {
            let start = WorldTime::ZERO;
            let mut clock = WorldClock::new(start).with_day_length_secs(day_length);
            let dt = 1.0 / 60.0;
            let n = 3_600_000u32;
            let step = clock.advance(dt);
            for _ in 1..n {
                assert_eq!(clock.advance(dt).to_bits(), step.to_bits());
            }
            let total = clock.time().seconds_since(start);
            let expected = f64::from(n) * step;
            assert!(
                (total - expected).abs() < 1e-4,
                "day {day_length}: {total} vs {expected}"
            );
            let days = 3_600_000.0 / 60.0 / day_length;
            assert!((expected - days * 86_400.0).abs() < 1e-3);
            assert!((0.0..86_400.0).contains(&clock.seconds_of_day()));
        }
    }

    #[test]
    fn huge_day_count_keeps_exact_time_of_day() {
        let mut clock = WorldClock::new(WorldTime::new(1_000_000_000_000, 43_200.25));
        assert_eq!(clock.advance(0.5), 0.5);
        assert_eq!(clock.seconds_of_day(), 43_200.75);
        assert_eq!(clock.day(), 1_000_000_000_000);
    }

    #[test]
    fn year_position_and_day_of_year_including_negative_days() {
        let mut clock = WorldClock::new(WorldTime::from_hour(9, 6.0)).with_days_per_year(4);
        assert_eq!((clock.year(), clock.day_of_year()), (2, 1));
        assert!((clock.year_fraction() - 0.3125).abs() < EPS);
        clock.set_time(WorldTime::from_hour(-1, 0.0));
        assert_eq!((clock.year(), clock.day_of_year()), (-1, 3));
        assert!((clock.year_fraction() - 0.75).abs() < EPS);
        clock.set_time(WorldTime::from_hour(-4, 12.0));
        assert_eq!((clock.year(), clock.day_of_year()), (-1, 0));
        assert!((clock.year_fraction() - 0.125).abs() < EPS);
        let s = clock.season(2);
        assert_eq!((s.index, s.count), (0, 2));
        assert!((s.fraction - 0.25).abs() < EPS);
    }

    #[test]
    fn year_fraction_stays_below_one_at_year_end() {
        let mut clock = WorldClock::default().with_days_per_year(1);
        clock.set_time(WorldTime::new(0, 86_400.0f64.next_down()));
        assert!(clock.year_fraction() < 1.0);
        assert_eq!(clock.season(4).index, 3);
        assert!(clock.season(4).fraction < 1.0);
        let mut long_year = WorldClock::default().with_days_per_year(u32::MAX);
        long_year.set_time(WorldTime::new(
            i64::from(u32::MAX) - 1,
            86_400.0f64.next_down(),
        ));
        assert!(long_year.year_fraction() < 1.0);
    }

    #[test]
    fn season_position_is_generic_and_clamped() {
        let s = SeasonPosition::from_year_fraction(0.375, 4);
        assert_eq!((s.index, s.count), (1, 4));
        assert!((s.fraction - 0.5).abs() < EPS);
        let s = SeasonPosition::from_year_fraction(0.6, 0);
        assert_eq!((s.index, s.count), (0, 1));
        assert!((s.fraction - 0.6).abs() < EPS);
        assert_eq!(SeasonPosition::from_year_fraction(f64::NAN, 4).index, 0);
        assert_eq!(SeasonPosition::from_year_fraction(1.0, 4).index, 0);
        let s = SeasonPosition::from_year_fraction(-0.25, 4);
        assert_eq!(s.index, 3);
        assert!(s.fraction.abs() < EPS);
        let s = SeasonPosition::from_year_fraction(1.25, 2);
        assert_eq!(s.index, 0);
        assert!((s.fraction - 0.5).abs() < EPS);
        let s = SeasonPosition::from_year_fraction(1.0f64.next_down(), 3);
        assert_eq!(s.index, 2);
        assert!(s.fraction < 1.0);
    }

    #[test]
    fn first_sync_snaps_even_when_close() {
        let mut clock = WorldClock::default();
        let target = clock.time().offset_by(3.0);
        assert_eq!(
            clock.sync_to(target),
            ClockSyncOutcome::Snapped { error_secs: 3.0 }
        );
        assert_eq!(clock.time(), target);
        assert_eq!(clock.snap_count(), 1);
        assert!(clock.is_synced());
        // A 10-minute error right after connecting does not take 40 real minutes to show.
        let mut fresh = WorldClock::default();
        let ten_minutes = fresh.time().offset_by(600.0);
        assert!(matches!(
            fresh.sync_to(ten_minutes),
            ClockSyncOutcome::Snapped { .. }
        ));
        assert_eq!(fresh.time(), ten_minutes);
    }

    /// Clock advancing 10 world seconds per 1/60 s step.
    fn fast_clock() -> WorldClock {
        WorldClock::new(WorldTime::from_hour(2, 8.0)).with_day_length_secs(144.0)
    }

    #[test]
    fn sync_small_error_slews_smoothly_and_converges() {
        let dt = 1.0 / 60.0;
        let mut server = fast_clock();
        let mut client = connected(fast_clock());
        server.set_time(server.time().offset_by(30.0));
        assert_eq!(
            client.sync_to(server.time()),
            ClockSyncOutcome::Slewing { error_secs: 30.0 }
        );
        let s = client.sync_settings().max_slew;
        for _ in 0..40 {
            let nominal = server.advance(dt);
            let step = client.advance(dt);
            let allowed = nominal * (1.0 - s) - EPS..=nominal * (1.0 + s) + EPS;
            assert!(allowed.contains(&step), "{step} vs {nominal}");
        }
        assert_eq!(client.pending_correction_secs(), 0.0);
        assert!(client.time().seconds_since(server.time()).abs() < EPS);
        assert_eq!(client.snap_count(), 1);
    }

    #[test]
    fn sync_negative_error_slows_but_never_runs_backwards() {
        let dt = 1.0 / 60.0;
        let mut server = fast_clock();
        let mut client = connected(fast_clock());
        server.set_time(server.time().offset_by(-20.0));
        assert_eq!(
            client.sync_to(server.time()),
            ClockSyncOutcome::Slewing { error_secs: -20.0 }
        );
        let s = client.sync_settings().max_slew;
        for _ in 0..40 {
            let nominal = server.advance(dt);
            let before = client.time();
            let step = client.advance(dt);
            let allowed = nominal * (1.0 - s) - EPS..=nominal + EPS;
            assert!(allowed.contains(&step), "{step} vs {nominal}");
            assert!(client.time().seconds_since(before) >= 0.0);
        }
        assert!(client.time().seconds_since(server.time()).abs() < EPS);
    }

    #[test]
    fn sync_large_error_snaps_and_counts() {
        let mut clock = connected(WorldClock::default());
        let target = clock.time().offset_by(2_000.0);
        assert_eq!(
            clock.sync_to(target),
            ClockSyncOutcome::Snapped {
                error_secs: 2_000.0
            }
        );
        assert_eq!(clock.time(), target);
        assert_eq!(clock.snap_count(), 2);
        assert_eq!(clock.pending_correction_secs(), 0.0);
    }

    #[test]
    fn sync_backwards_beyond_threshold_snaps_back() {
        let mut clock = connected(WorldClock::default());
        let before = clock.time();
        let target = before.offset_by(-2_000.0);
        assert_eq!(
            clock.sync_to(target),
            ClockSyncOutcome::Snapped {
                error_secs: -2_000.0
            }
        );
        assert!(clock.time().seconds_since(before) < 0.0);
        assert_eq!(clock.snap_count(), 2);
    }

    #[test]
    fn sync_across_midnight_uses_day_aware_error() {
        let mut clock = connected(WorldClock::new(WorldTime::new(0, 86_398.0)));
        assert_eq!(
            clock.sync_to(WorldTime::new(1, 5.0)),
            ClockSyncOutcome::Slewing { error_secs: 7.0 }
        );
        assert_eq!(clock.pending_correction_secs(), 7.0);
    }

    #[test]
    fn resync_replaces_pending_correction() {
        let mut clock = connected(WorldClock::default());
        clock.sync_to(clock.time().offset_by(10.0));
        assert_eq!(clock.pending_correction_secs(), 10.0);
        clock.sync_to(clock.time().offset_by(3.0));
        assert_eq!(clock.pending_correction_secs(), 3.0);
    }

    #[test]
    fn sync_ignores_non_finite_time() {
        let mut clock = connected(WorldClock::default());
        let before = clock.clone();
        for secs in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let bad = WorldTime {
                day: 5,
                seconds_of_day: secs,
            };
            assert_eq!(clock.sync_to(bad), ClockSyncOutcome::Ignored);
            let state = WorldClockState::new(bad, 10.0, 3.0, 7, true);
            assert_eq!(clock.sync_state(&state), ClockSyncOutcome::Ignored);
        }
        assert_eq!(clock, before);
    }

    #[test]
    fn sync_while_stopped_snaps_instead_of_waiting() {
        let mut clock = connected(WorldClock::default());
        clock.set_paused(true);
        let target = clock.time().offset_by(10.0);
        assert_eq!(
            clock.sync_to(target),
            ClockSyncOutcome::Snapped { error_secs: 10.0 }
        );
        assert_eq!(clock.time(), target);
        // No error, no snap.
        assert_eq!(
            clock.sync_to(target),
            ClockSyncOutcome::Slewing { error_secs: 0.0 }
        );
        clock.set_paused(false);
        clock.set_time_scale(0.0);
        assert!(matches!(
            clock.sync_to(target.offset_by(-4.0)),
            ClockSyncOutcome::Snapped { .. }
        ));
        assert_eq!(clock.snap_count(), 3);
    }

    #[test]
    fn set_time_snaps_clears_pending_and_requires_resync() {
        let mut clock = connected(WorldClock::default());
        clock.sync_to(clock.time().offset_by(10.0));
        let t = WorldTime::from_hour(40, 18.5);
        clock.set_time(t);
        assert_eq!(clock.time(), t);
        assert_eq!(clock.pending_correction_secs(), 0.0);
        assert_eq!(clock.snap_count(), 2);
        assert!(!clock.is_synced());
        assert!(matches!(
            clock.sync_to(t.offset_by(5.0)),
            ClockSyncOutcome::Snapped { .. }
        ));
        // `set_time` normalises.
        clock.set_time(WorldTime {
            day: 0,
            seconds_of_day: -60.0,
        });
        assert_eq!(clock.time(), WorldTime::new(-1, 86_340.0));
    }

    #[test]
    fn changing_day_length_keeps_time_of_day() {
        let mut clock = WorldClock::new(WorldTime::from_hour(3, 7.25));
        let before = clock.time();
        clock.set_day_length_secs(1_440.0);
        assert_eq!(clock.time(), before);
        assert_eq!(clock.world_seconds_per_second(), 60.0);
        assert_eq!(clock.snap_count(), 0);
    }

    #[test]
    fn sync_state_adopts_rate_calendar_and_pause() {
        let mut server = WorldClock::new(WorldTime::from_hour(12, 5.0))
            .with_day_length_secs(1_200.0)
            .with_time_scale(2.0)
            .with_days_per_year(10);
        let mut client = WorldClock::default();
        assert!(matches!(
            client.sync_state(&server.authority_state()),
            ClockSyncOutcome::Snapped { .. }
        ));
        assert_eq!(client.time(), server.time());
        assert_eq!(client.day_length_secs(), 1_200.0);
        assert_eq!(client.time_scale(), 2.0);
        assert_eq!(client.days_per_year(), 10);
        assert_eq!(
            client.world_seconds_per_second(),
            server.world_seconds_per_second()
        );
        for _ in 0..30 {
            server.advance(0.1);
            client.advance(0.1);
        }
        assert_eq!(
            client.sync_state(&server.authority_state()),
            ClockSyncOutcome::Slewing { error_secs: 0.0 }
        );
        // A rate change on the server is adopted, so the clocks stay together.
        server.set_time_scale(5.0);
        client.sync_state(&server.authority_state());
        assert_eq!(client.time_scale(), 5.0);
        for _ in 0..30 {
            server.advance(0.1);
            client.advance(0.1);
        }
        assert_eq!(client.time(), server.time());
        assert_eq!(client.snap_count(), 1);
        assert_eq!(client.authority_state(), server.authority_state());
    }

    #[test]
    fn paused_server_causes_no_repeated_backward_snaps() {
        let dt = 1.0 / 60.0;
        // Zero latency: the client sees every state the step it is made.
        let mut server = fast_clock();
        let mut client = WorldClock::default();
        client.sync_state(&server.authority_state());
        let mut last = client.time();
        for step in 0..200 {
            if step == 50 {
                server.set_paused(true);
            }
            if step == 150 {
                server.set_paused(false);
            }
            let published = server.authority_state();
            client.sync_state(&published);
            server.advance(dt);
            client.advance(dt);
            assert!(client.time().seconds_since(last) >= 0.0, "step {step}");
            last = client.time();
        }
        assert_eq!(client.snap_count(), 1);
        assert_eq!(client.time(), server.time());

        // One step of latency: the pause arrives after the client ran one step further, so it
        // snaps back once by that step and then stays put (no sawtooth).
        let mut server = fast_clock();
        let mut client = WorldClock::default();
        client.sync_state(&server.authority_state());
        let mut in_flight = server.authority_state();
        for step in 0..200 {
            if step == 50 {
                server.set_paused(true);
            }
            server.advance(dt);
            let published = server.authority_state();
            client.sync_state(&in_flight);
            client.advance(dt);
            in_flight = published;
        }
        assert_eq!(client.snap_count(), 2);
        assert!(client.is_paused());
        assert_eq!(client.time(), server.time());
    }

    #[test]
    fn identical_inputs_give_bit_identical_clocks() {
        let run = || {
            let mut clock = connected(fast_clock());
            let mut seed = 0x9e37_79b9_7f4a_7c15u64;
            for i in 0..5_000u32 {
                seed = seed
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                let dt = (seed >> 11) as f64 / (1u64 << 53) as f64 * 0.05;
                clock.advance(dt);
                if i % 97 == 0 {
                    let offset = ((seed >> 20) % 41) as f64 - 20.0;
                    clock.sync_to(clock.time().offset_by(offset * 0.37));
                }
            }
            clock
        };
        let (a, b) = (run(), run());
        assert_eq!(a.day(), b.day());
        assert_eq!(a.seconds_of_day().to_bits(), b.seconds_of_day().to_bits());
        assert_eq!(
            a.pending_correction_secs().to_bits(),
            b.pending_correction_secs().to_bits()
        );
        assert_eq!(a, b);
    }

    #[test]
    fn snapshot_matches_getters() {
        let mut clock = WorldClock::new(WorldTime::from_hour(800, 17.75))
            .with_days_per_year(360)
            .with_day_length_secs(1_800.0);
        clock.set_time(clock.time().offset_by(1.0));
        let s = clock.snapshot();
        assert_eq!(s.day, clock.day());
        assert_eq!(s.seconds_of_day, clock.seconds_of_day());
        assert_eq!(s.hour, clock.hour());
        assert_eq!(s.day_fraction, clock.day_fraction());
        assert_eq!(s.year, clock.year());
        assert_eq!(s.day_of_year, clock.day_of_year());
        assert_eq!(s.days_per_year, 360);
        assert_eq!(s.year_fraction, clock.year_fraction());
        assert_eq!(s.world_seconds_per_second, 48.0);
        assert!(!s.paused);
        assert_eq!(s.snap_count, 1);
        assert_eq!(s.time(), clock.time());
        clock.set_paused(true);
        let s = clock.snapshot();
        assert!(s.paused);
        assert_eq!(s.world_seconds_per_second, 0.0);
    }

    #[test]
    fn world_time_and_state_serde_round_trip() {
        let t = WorldTime::new(-3, 1_234.5);
        let json = serde_json::to_string(&t).unwrap();
        assert_eq!(serde_json::from_str::<WorldTime>(&json).unwrap(), t);
        let state = WorldClock::new(t)
            .with_day_length_secs(900.0)
            .with_time_scale(0.5)
            .authority_state();
        let json = serde_json::to_string(&state).unwrap();
        assert_eq!(
            serde_json::from_str::<WorldClockState>(&json).unwrap(),
            state
        );
        assert_eq!(
            serde_json::from_str::<WorldClockState>("{}").unwrap(),
            WorldClockState::default()
        );
        let sync: ClockSyncSettings = serde_json::from_str(r#"{"max_slew":0.5}"#).unwrap();
        assert_eq!(sync.max_slew, 0.5);
        assert_eq!(sync.snap_threshold_secs, 900.0);
    }
}
