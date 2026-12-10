//! The shared, read-only-for-consumers summary of world conditions (ADR-0008).
//!
//! [`Environment`] is the one resource that lighting, particles, post-processing, audio and the
//! camera read for "what time is it and what is the weather like here".
//!
//! - [`EnvironmentPlugin`] writes the clock part from the [`WorldClock`] resource.
//! - [`crate::AtmospherePlugin`] writes weather from game-authored fixed-tick fronts.
//! - The weather here is the summary at the view's location; per-region state stays inside the
//!   atmosphere system.
//! - Configured 2D atmosphere scales scene fog by weather density (ADR-0008 §9).

use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::app::{App, Plugin, Stage};
use crate::resources::Resources;
use crate::time::Time;
use crate::world_clock::{WorldClock, WorldTime};

/// Kind of precipitation in a [`WeatherState`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrecipitationKind {
    /// No precipitation.
    #[default]
    None,
    /// Rain.
    Rain,
    /// Snow.
    Snow,
    /// Sleet (mixed rain and snow).
    Sleet,
    /// Hail.
    Hail,
}

/// Weather summary at the view's location. Defaults to clear and calm ([`WeatherState::CLEAR`]).
///
/// Fractions are normalised to `[0, 1]`; [`Environment`] stores the
/// [`sanitized`](Self::sanitized) value.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WeatherState {
    /// Cloud cover, `0` clear ..= `1` overcast. Default `0`.
    pub cloud_cover: f32,
    /// Precipitation kind. Default [`PrecipitationKind::None`].
    pub precipitation: PrecipitationKind,
    /// Normalised precipitation intensity, `0` ..= `1` (1 = the heaviest the game renders).
    /// Always `0` when `precipitation` is `None`. Default `0`.
    pub precipitation_rate: f32,
    /// Fog density, `0` clear ..= `1` the densest the game renders. Default `0`.
    pub fog_density: f32,
    /// Optional artist sRGB fog tint. Older presets fall back to the scene fog colour.
    pub fog_tint: Option<[u8; 3]>,
    /// Wind in lighting space (X, Y, H), in world px per second. Default zero.
    pub wind: Vec3,
    /// Air temperature in degrees Celsius. Default `15.0` (the ISA standard atmosphere).
    pub temperature_c: f32,
    /// Relative humidity, `0` ..= `1`. Default `0.5`.
    pub humidity: f32,
    /// Surface wetness, `0` dry ..= `1` standing water. Default `0`.
    pub surface_wetness: f32,
    /// Snow cover, `0` ..= `1`. Default `0`.
    pub snow_cover: f32,
}

impl WeatherState {
    /// Clear and calm: no clouds, precipitation, fog or wind; 15 °C; 50 % humidity; dry ground.
    pub const CLEAR: Self = Self {
        cloud_cover: 0.0,
        precipitation: PrecipitationKind::None,
        precipitation_rate: 0.0,
        fog_density: 0.0,
        fog_tint: None,
        wind: Vec3::ZERO,
        temperature_c: 15.0,
        humidity: 0.5,
        surface_wetness: 0.0,
        snow_cover: 0.0,
    };

    /// Fractions clamped to `[0, 1]`, non-finite values replaced by the [`CLEAR`](Self::CLEAR)
    /// value, and the rate forced to `0` when the kind is `None`.
    #[must_use]
    pub fn sanitized(self) -> Self {
        fn unit(value: f32, fallback: f32) -> f32 {
            if value.is_finite() {
                value.clamp(0.0, 1.0)
            } else {
                fallback
            }
        }
        let clear = Self::CLEAR;
        let precipitation_rate = if self.precipitation == PrecipitationKind::None {
            0.0
        } else {
            unit(self.precipitation_rate, clear.precipitation_rate)
        };
        Self {
            cloud_cover: unit(self.cloud_cover, clear.cloud_cover),
            precipitation: self.precipitation,
            precipitation_rate,
            fog_density: unit(self.fog_density, clear.fog_density),
            fog_tint: self.fog_tint,
            wind: if self.wind.is_finite() {
                self.wind
            } else {
                clear.wind
            },
            temperature_c: if self.temperature_c.is_finite() {
                self.temperature_c
            } else {
                clear.temperature_c
            },
            humidity: unit(self.humidity, clear.humidity),
            surface_wetness: unit(self.surface_wetness, clear.surface_wetness),
            snow_cover: unit(self.snow_cover, clear.snow_cover),
        }
    }

    /// Whether anything is falling: a kind other than `None` and a rate above `0`.
    pub fn is_precipitating(&self) -> bool {
        self.precipitation != PrecipitationKind::None && self.precipitation_rate > 0.0
    }
}

impl Default for WeatherState {
    fn default() -> Self {
        Self::CLEAR
    }
}

/// Copy of the [`WorldClock`] taken once per refresh (see [`WorldClock::snapshot`]).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClockSnapshot {
    /// Current day.
    pub day: i64,
    /// World seconds since the start of the day, in `[0, 86 400)`.
    pub seconds_of_day: f64,
    /// Hour of the day, in `[0, 24)`.
    pub hour: f64,
    /// Fraction of the day, in `[0, 1)`.
    pub day_fraction: f64,
    /// Current year.
    pub year: i64,
    /// Day within the year, in `0..days_per_year`.
    pub day_of_year: u32,
    /// Days per year.
    pub days_per_year: u32,
    /// Fraction of the year, in `[0, 1)`.
    pub year_fraction: f64,
    /// Nominal clock rate in world seconds per simulation second (`0` when paused), for
    /// extrapolating between refreshes.
    pub world_seconds_per_second: f64,
    /// Whether the clock is paused.
    pub paused: bool,
    /// Increments on every clock discontinuity, so consumers can reset any smoothing.
    pub snap_count: u64,
}

impl ClockSnapshot {
    /// The instant this snapshot was taken at.
    pub fn time(&self) -> WorldTime {
        WorldTime::new(self.day, self.seconds_of_day)
    }
}

impl Default for ClockSnapshot {
    /// The snapshot of `WorldClock::default()`.
    fn default() -> Self {
        WorldClock::default().snapshot()
    }
}

/// Shared world conditions (a resource): a clock snapshot and the weather summary.
///
/// Consumers only read it. Writers go through [`set_clock`](Self::set_clock) and
/// [`set_weather`](Self::set_weather) so the change counters stay honest: the
/// [`EnvironmentPlugin`] writes the clock, and the atmosphere system the weather.
///
/// Deserialising re-sanitises the weather; the clock snapshot is taken as is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(from = "EnvironmentRepr")]
pub struct Environment {
    clock: ClockSnapshot,
    weather: WeatherState,
    revision: u64,
    weather_revision: u64,
}

/// Deserialisation shape of [`Environment`]; converted through `From` so weather is sanitised.
#[derive(Default, Deserialize)]
#[serde(default)]
struct EnvironmentRepr {
    clock: ClockSnapshot,
    weather: WeatherState,
    revision: u64,
    weather_revision: u64,
}

impl From<EnvironmentRepr> for Environment {
    fn from(repr: EnvironmentRepr) -> Self {
        Self {
            clock: repr.clock,
            weather: repr.weather.sanitized(),
            revision: repr.revision,
            weather_revision: repr.weather_revision,
        }
    }
}

impl Default for Environment {
    fn default() -> Self {
        Self::new(ClockSnapshot::default(), WeatherState::CLEAR)
    }
}

impl Environment {
    /// Environment with the given clock snapshot and (sanitised) weather; both counters `0`.
    pub fn new(clock: ClockSnapshot, weather: WeatherState) -> Self {
        Self {
            clock,
            weather: weather.sanitized(),
            revision: 0,
            weather_revision: 0,
        }
    }

    /// Environment for `clock` with clear weather.
    pub fn from_clock(clock: &WorldClock) -> Self {
        Self::new(clock.snapshot(), WeatherState::CLEAR)
    }

    /// The clock snapshot of the last refresh.
    pub fn clock(&self) -> &ClockSnapshot {
        &self.clock
    }

    /// The current weather summary.
    pub fn weather(&self) -> &WeatherState {
        &self.weather
    }

    /// Increments (wrapping) whenever the clock snapshot or the weather changes value. While the
    /// clock runs this is every refresh; weather consumers use
    /// [`weather_revision`](Self::weather_revision) instead, and clock discontinuities are
    /// signalled by [`ClockSnapshot::snap_count`].
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Increments (wrapping) only when the weather changes value: the counter for consumers that
    /// rebuild state when the weather changes.
    pub fn weather_revision(&self) -> u64 {
        self.weather_revision
    }

    /// Writer API: stores `snapshot`. Returns `true` (and increments [`revision`](Self::revision))
    /// if it differs from the stored one.
    pub fn set_clock(&mut self, snapshot: ClockSnapshot) -> bool {
        if snapshot == self.clock {
            return false;
        }
        self.clock = snapshot;
        self.revision = self.revision.wrapping_add(1);
        true
    }

    /// Writer API: stores `weather.sanitized()`. Returns `true` (and increments both
    /// [`revision`](Self::revision) and [`weather_revision`](Self::weather_revision)) if it
    /// differs from the stored weather.
    pub fn set_weather(&mut self, weather: WeatherState) -> bool {
        let weather = weather.sanitized();
        if weather == self.weather {
            return false;
        }
        self.weather = weather;
        self.revision = self.revision.wrapping_add(1);
        self.weather_revision = self.weather_revision.wrapping_add(1);
        true
    }
}

/// When [`EnvironmentPlugin`] advances the clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ClockTick {
    /// In `Stage::PreUpdate`, once per frame, by [`Time::delta`] (smooth; zero while `Time` is
    /// paused). The whole frame, `Extract` included, sees one consistent snapshot.
    #[default]
    Frame,
    /// In `Stage::FixedPreUpdate`, once per fixed tick, by [`Time::fixed_delta`]
    /// (tick-deterministic; for headless simulations).
    Fixed,
}

/// Opt-in plugin that keeps [`WorldClock`] and [`Environment`] up to date.
///
/// `build` inserts (replacing) `WorldClock` (= `self.clock`) and `Environment::from_clock`,
/// then registers one system that runs [`advance_environment`] per [`tick`](Self::tick).
/// Adding it a second time only replaces the two resources (with a warning); the system is
/// registered once.
///
/// Servers that do not use `App` own a `WorldClock` directly and call
/// [`WorldClock::advance`] from their own step.
#[non_exhaustive]
#[derive(Debug, Clone, Default)]
pub struct EnvironmentPlugin {
    /// The clock to insert.
    pub clock: WorldClock,
    /// When to advance it.
    pub tick: ClockTick,
}

impl EnvironmentPlugin {
    /// Plugin inserting `clock`, advanced per frame.
    pub fn new(clock: WorldClock) -> Self {
        Self {
            clock,
            tick: ClockTick::Frame,
        }
    }

    /// Builder: sets when the clock advances.
    #[must_use]
    pub fn with_tick(mut self, tick: ClockTick) -> Self {
        self.tick = tick;
        self
    }
}

/// Marker resource: the `EnvironmentPlugin` system is already registered on this `App`.
struct EnvironmentSystemsInstalled;

impl Plugin for EnvironmentPlugin {
    fn build(&self, app: &mut App) {
        let weather = app
            .resources
            .get::<crate::Atmosphere>()
            .map_or(WeatherState::CLEAR, crate::Atmosphere::weather);
        app.insert_resource(Environment::new(self.clock.snapshot(), weather));
        app.insert_resource(self.clock.clone());
        if app.resources.contains::<EnvironmentSystemsInstalled>() {
            log::warn!(
                "EnvironmentPlugin added more than once: WorldClock and Environment were replaced, \
                 the system already registered is kept"
            );
            return;
        }
        app.insert_resource(EnvironmentSystemsInstalled);
        match self.tick {
            ClockTick::Frame => {
                app.add_system(Stage::PreUpdate, |_world, resources| {
                    let dt = resources
                        .get::<Time>()
                        .map_or(0.0, |time| time.delta().as_secs_f64());
                    advance_environment(resources, dt);
                });
            }
            ClockTick::Fixed => {
                app.add_system(Stage::FixedPreUpdate, |_world, resources| {
                    let dt = resources
                        .get::<Time>()
                        .map_or(0.0, |time| time.fixed_delta().as_secs_f64());
                    advance_environment(resources, dt);
                });
            }
        }
    }
}

/// Advances the [`WorldClock`] resource (if present) by `dt_secs` simulation seconds and copies
/// its snapshot into the [`Environment`] resource (if present).
///
/// `dt_secs = 0.0` only refreshes the snapshot, for example right after a mid-frame
/// [`WorldClock::sync_to`] or [`WorldClock::set_time`]. This is the routine the plugin runs;
/// headless code can call it directly.
pub fn advance_environment(resources: &mut Resources, dt_secs: f64) {
    let Some(clock) = resources.get_mut::<WorldClock>() else {
        return;
    };
    clock.advance(dt_secs);
    let snapshot = clock.snapshot();
    if let Some(environment) = resources.get_mut::<Environment>() {
        environment.set_clock(snapshot);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::AppConfig;
    use web_time::Duration;

    fn app() -> App {
        App::new(AppConfig {
            worker_threads: Some(1),
            ..Default::default()
        })
    }

    fn clock_of(app: &App) -> &WorldClock {
        app.resources.get::<WorldClock>().unwrap()
    }

    fn env_of(app: &App) -> &Environment {
        app.resources.get::<Environment>().unwrap()
    }

    #[test]
    fn weather_default_is_clear_and_calm() {
        let w = WeatherState::default();
        assert_eq!(w, WeatherState::CLEAR);
        assert_eq!(w.cloud_cover, 0.0);
        assert_eq!(w.precipitation, PrecipitationKind::None);
        assert_eq!(w.precipitation_rate, 0.0);
        assert_eq!(w.fog_density, 0.0);
        assert_eq!(w.wind, Vec3::ZERO);
        assert_eq!(w.temperature_c, 15.0);
        assert_eq!(w.humidity, 0.5);
        assert_eq!(w.surface_wetness, 0.0);
        assert_eq!(w.snow_cover, 0.0);
        assert!(!w.is_precipitating());
        assert_eq!(w.sanitized(), w);
    }

    #[test]
    fn precipitation_default_is_none() {
        assert_eq!(PrecipitationKind::default(), PrecipitationKind::None);
    }

    #[test]
    fn weather_sanitized_clamps_and_replaces_non_finite() {
        let mut w = WeatherState::CLEAR;
        w.cloud_cover = 1.5;
        w.precipitation = PrecipitationKind::Rain;
        w.precipitation_rate = f32::NAN;
        w.fog_density = -0.25;
        w.wind = Vec3::new(f32::INFINITY, 0.0, 0.0);
        w.temperature_c = f32::NEG_INFINITY;
        w.humidity = 2.0;
        w.surface_wetness = f32::NAN;
        w.snow_cover = 0.4;
        let s = w.sanitized();
        assert_eq!(s.cloud_cover, 1.0);
        assert_eq!(s.precipitation, PrecipitationKind::Rain);
        assert_eq!(s.precipitation_rate, 0.0);
        assert_eq!(s.fog_density, 0.0);
        assert_eq!(s.wind, Vec3::ZERO);
        assert_eq!(s.temperature_c, 15.0);
        assert_eq!(s.humidity, 1.0);
        assert_eq!(s.surface_wetness, 0.0);
        assert_eq!(s.snow_cover, 0.4);
        assert!(!s.is_precipitating());

        // A rate without a kind is dropped; a real temperature is kept.
        let mut w = WeatherState::CLEAR;
        w.precipitation_rate = 0.8;
        w.temperature_c = -30.0;
        w.wind = Vec3::new(12.0, -3.0, 0.5);
        let s = w.sanitized();
        assert_eq!(s.precipitation_rate, 0.0);
        assert_eq!(s.temperature_c, -30.0);
        assert_eq!(s.wind, Vec3::new(12.0, -3.0, 0.5));

        let mut w = WeatherState::CLEAR;
        w.precipitation = PrecipitationKind::Snow;
        w.precipitation_rate = 0.3;
        assert!(w.sanitized().is_precipitating());
    }

    #[test]
    fn environment_default_wraps_default_clock_revision_zero() {
        let env = Environment::default();
        assert_eq!(*env.clock(), WorldClock::default().snapshot());
        assert_eq!(*env.clock(), ClockSnapshot::default());
        assert_eq!(*env.weather(), WeatherState::CLEAR);
        assert_eq!((env.revision(), env.weather_revision()), (0, 0));
        assert_eq!(env.clock().hour, 12.0);
        assert_eq!(env.clock().time(), WorldTime::from_hour(0, 12.0));
        assert_eq!(Environment::from_clock(&WorldClock::default()), env);
    }

    #[test]
    fn set_weather_bumps_revisions_only_on_change() {
        let mut env = Environment::default();
        assert!(!env.set_weather(WeatherState::CLEAR));
        assert_eq!((env.revision(), env.weather_revision()), (0, 0));
        let mut rain = WeatherState::CLEAR;
        rain.precipitation = PrecipitationKind::Rain;
        rain.precipitation_rate = 0.6;
        assert!(env.set_weather(rain));
        assert_eq!((env.revision(), env.weather_revision()), (1, 1));
        assert!(!env.set_weather(rain));
        assert_eq!((env.revision(), env.weather_revision()), (1, 1));
        // Values that sanitise to the stored weather are no change.
        let mut same = rain;
        same.cloud_cover = -1.0;
        assert!(!env.set_weather(same));
        assert_eq!(env.weather().precipitation_rate, 0.6);
    }

    #[test]
    fn set_clock_bumps_revision_only_on_change() {
        let mut env = Environment::default();
        let mut clock = WorldClock::default();
        assert!(!env.set_clock(clock.snapshot()));
        assert_eq!(env.revision(), 0);
        clock.advance(1.0);
        assert!(env.set_clock(clock.snapshot()));
        assert!(!env.set_clock(clock.snapshot()));
        assert_eq!((env.revision(), env.weather_revision()), (1, 0));
        assert_eq!(env.clock().seconds_of_day, 43_201.0);
    }

    #[test]
    fn serde_round_trips_and_partial_json_defaults() {
        let mut weather = WeatherState::CLEAR;
        weather.precipitation = PrecipitationKind::Rain;
        weather.precipitation_rate = 0.25;
        weather.wind = Vec3::new(3.0, -1.0, 0.0);
        let json = serde_json::to_string(&weather).unwrap();
        assert!(json.contains("\"precipitation\":\"rain\""), "{json}");
        assert_eq!(
            serde_json::from_str::<WeatherState>(&json).unwrap(),
            weather
        );
        assert_eq!(
            serde_json::from_str::<WeatherState>("{}").unwrap(),
            WeatherState::CLEAR
        );
        let partial: WeatherState = serde_json::from_str(r#"{"cloud_cover":0.5}"#).unwrap();
        assert_eq!(partial.cloud_cover, 0.5);
        assert_eq!(partial.humidity, 0.5);

        // Values with short decimal forms, so the comparison does not depend on serde_json's
        // float-parsing precision.
        let mut clock = WorldClock::new(WorldTime::from_hour(9, 21.0)).with_days_per_year(8);
        clock.set_time(clock.time());
        let snapshot = clock.snapshot();
        assert_eq!(snapshot.year_fraction, 0.234_375);
        let json = serde_json::to_string(&snapshot).unwrap();
        assert_eq!(
            serde_json::from_str::<ClockSnapshot>(&json).unwrap(),
            snapshot
        );
        assert_eq!(
            serde_json::from_str::<ClockSnapshot>("{}").unwrap(),
            ClockSnapshot::default()
        );

        let mut env = Environment::from_clock(&clock);
        env.set_weather(weather);
        let json = serde_json::to_string(&env).unwrap();
        assert_eq!(serde_json::from_str::<Environment>(&json).unwrap(), env);
        assert_eq!(
            serde_json::from_str::<Environment>("{}").unwrap(),
            Environment::default()
        );

        // Deserialised weather is sanitised; the counters are kept.
        let raw = r#"{"weather":{"cloud_cover":3.0,"precipitation":"none","precipitation_rate":0.7},"revision":5,"weather_revision":2}"#;
        let env: Environment = serde_json::from_str(raw).unwrap();
        assert_eq!(env.weather().cloud_cover, 1.0);
        assert_eq!(env.weather().precipitation_rate, 0.0);
        assert_eq!((env.revision(), env.weather_revision()), (5, 2));
    }

    #[test]
    fn advance_environment_without_resources_is_noop() {
        let mut resources = Resources::new();
        advance_environment(&mut resources, 1.0);
        assert!(!resources.contains::<WorldClock>());
        assert!(!resources.contains::<Environment>());
        // An Environment without a clock is left alone.
        resources.insert(Environment::default());
        advance_environment(&mut resources, 1.0);
        assert_eq!(resources.get::<Environment>().unwrap().revision(), 0);
        // A clock without an Environment still advances.
        let mut resources = Resources::new();
        resources.insert(WorldClock::default());
        advance_environment(&mut resources, 2.0);
        assert_eq!(
            resources.get::<WorldClock>().unwrap().seconds_of_day(),
            43_202.0
        );
    }

    #[test]
    fn advance_environment_zero_dt_refreshes_after_sync() {
        let mut resources = Resources::new();
        resources.insert(WorldClock::default());
        resources.insert(Environment::default());
        let target = WorldTime::from_hour(2, 6.0);
        resources.get_mut::<WorldClock>().unwrap().sync_to(target);
        advance_environment(&mut resources, 0.0);
        let env = resources.get::<Environment>().unwrap();
        assert_eq!(env.clock().time(), target);
        assert_eq!(env.clock().snap_count, 1);
        assert_eq!(env.revision(), 1);
    }

    #[test]
    fn plugin_inserts_clock_and_environment() {
        let mut app = app();
        let clock = WorldClock::new(WorldTime::from_hour(5, 7.0)).with_day_length_secs(1_200.0);
        app.add_plugin(EnvironmentPlugin::new(clock.clone()));
        assert_eq!(*clock_of(&app), clock);
        assert_eq!(*env_of(&app), Environment::from_clock(&clock));
        assert_eq!(EnvironmentPlugin::default().tick, ClockTick::Frame);
        assert_eq!(
            EnvironmentPlugin::default()
                .with_tick(ClockTick::Fixed)
                .tick,
            ClockTick::Fixed
        );
    }

    #[test]
    fn plugin_frame_tick_advances_once_per_frame_by_time_delta() {
        let mut app = app();
        // 864 s days: 100 world seconds per real second.
        let clock = WorldClock::default().with_day_length_secs(864.0);
        let start = clock.time();
        app.add_plugin(EnvironmentPlugin::new(clock));
        for _ in 0..10 {
            app.tick_frame_with_dt(Duration::from_millis(100));
        }
        let clock = clock_of(&app);
        assert!((clock.time().seconds_since(start) - 100.0).abs() < 1e-9);
        let env = env_of(&app);
        assert_eq!(*env.clock(), clock.snapshot());
        assert_eq!(env.revision(), 10);
        assert_eq!(env.weather_revision(), 0);
    }

    #[test]
    fn plugin_fixed_tick_advances_per_fixed_step() {
        let mut app = app();
        let clock = WorldClock::default().with_day_length_secs(864.0);
        let start = clock.time();
        app.add_plugin(EnvironmentPlugin::new(clock).with_tick(ClockTick::Fixed));
        app.tick_frame_with_dt(Duration::from_millis(50));
        let time = app.resources.get::<Time>().unwrap();
        let ticks = time.fixed_tick_count();
        assert!(ticks >= 2, "{ticks}");
        let expected = ticks as f64 * time.fixed_delta().as_secs_f64() * 100.0;
        let advanced = clock_of(&app).time().seconds_since(start);
        assert!(
            (advanced - expected).abs() < 1e-9,
            "{advanced} vs {expected}"
        );
        assert_eq!(*env_of(&app).clock(), clock_of(&app).snapshot());
        // A frame too short for a fixed tick does not move the clock.
        app.tick_frame_with_dt(Duration::from_millis(1));
        let advanced_again = clock_of(&app).time().seconds_since(start);
        let ticks_again = app.resources.get::<Time>().unwrap().fixed_tick_count();
        if ticks_again == ticks {
            assert_eq!(advanced_again, advanced);
        }
    }

    #[test]
    fn plugin_respects_paused_time_and_paused_clock() {
        let mut app = app();
        app.add_plugin(EnvironmentPlugin::new(WorldClock::default()));
        let start = clock_of(&app).time();
        app.resources.get_mut::<Time>().unwrap().set_paused(true);
        for _ in 0..5 {
            app.tick_frame_with_dt(Duration::from_millis(100));
        }
        assert_eq!(clock_of(&app).time(), start);
        assert_eq!(env_of(&app).revision(), 0);

        app.resources.get_mut::<Time>().unwrap().set_paused(false);
        app.resources
            .get_mut::<WorldClock>()
            .unwrap()
            .set_paused(true);
        app.tick_frame_with_dt(Duration::from_millis(100));
        // Only the pause flag (and the zero rate) changed in the snapshot.
        assert_eq!(env_of(&app).revision(), 1);
        assert!(env_of(&app).clock().paused);
        for _ in 0..5 {
            app.tick_frame_with_dt(Duration::from_millis(100));
        }
        assert_eq!(clock_of(&app).time(), start);
        assert_eq!(env_of(&app).revision(), 1);
    }

    #[test]
    fn plugin_runs_are_deterministic_for_identical_dt_sequences() {
        let run = |tick: ClockTick| {
            let mut app = app();
            let clock = WorldClock::new(WorldTime::from_hour(1, 5.5)).with_day_length_secs(720.0);
            app.add_plugin(EnvironmentPlugin::new(clock).with_tick(tick));
            let dts = [16u64, 17, 33, 5, 250, 400, 1, 16, 16, 40];
            for (i, ms) in dts.iter().cycle().take(120).enumerate() {
                if i == 30 {
                    let c = app.resources.get_mut::<WorldClock>().unwrap();
                    let now = c.time();
                    c.sync_to(now);
                }
                if i == 60 {
                    let c = app.resources.get_mut::<WorldClock>().unwrap();
                    let ahead = c.time().offset_by(42.5);
                    c.sync_to(ahead);
                }
                app.tick_frame_with_dt(Duration::from_millis(*ms));
            }
            (clock_of(&app).clone(), env_of(&app).clone())
        };
        for tick in [ClockTick::Frame, ClockTick::Fixed] {
            let (clock_a, env_a) = run(tick);
            let (clock_b, env_b) = run(tick);
            assert_eq!(clock_a, clock_b);
            assert_eq!(
                clock_a.seconds_of_day().to_bits(),
                clock_b.seconds_of_day().to_bits()
            );
            assert_eq!(env_a, env_b);
        }
    }

    #[test]
    fn plugin_environment_sees_snap_after_sync() {
        let mut app = app();
        app.add_plugin(EnvironmentPlugin::new(WorldClock::default()));
        app.tick_frame_with_dt(Duration::from_millis(16));
        assert_eq!(env_of(&app).clock().snap_count, 0);
        let target = WorldTime::from_hour(3, 6.0);
        let outcome = app
            .resources
            .get_mut::<WorldClock>()
            .unwrap()
            .sync_to(target);
        assert!(matches!(
            outcome,
            crate::world_clock::ClockSyncOutcome::Snapped { .. }
        ));
        // Not visible until the next refresh ...
        assert_eq!(env_of(&app).clock().snap_count, 0);
        app.tick_frame_with_dt(Duration::from_millis(16));
        // ... which sees the jump and the new day.
        let env = env_of(&app);
        assert_eq!(env.clock().snap_count, 1);
        assert_eq!(env.clock().day, 3);
    }

    #[test]
    fn plugin_added_twice_advances_once() {
        let mut app = app();
        let first = WorldClock::default().with_day_length_secs(864.0);
        let second = WorldClock::new(WorldTime::from_hour(7, 1.0)).with_day_length_secs(864.0);
        let start = second.time();
        app.add_plugin(EnvironmentPlugin::new(first));
        app.add_plugin(EnvironmentPlugin::new(second));
        // The second plugin's clock replaced the first.
        assert_eq!(clock_of(&app).time(), start);
        for _ in 0..10 {
            app.tick_frame_with_dt(Duration::from_millis(100));
        }
        let advanced = clock_of(&app).time().seconds_since(start);
        assert!((advanced - 100.0).abs() < 1e-9, "{advanced}");
        assert_eq!(env_of(&app).revision(), 10);
    }
}
