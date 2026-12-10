//! Fixed-tick, game-authored weather fronts. A headless authority and a client can
//! sample the same forecast at any tick without replaying previous frames.

use std::num::NonZeroU32;

use serde::{Deserialize, Serialize};

use crate::{App, Environment, Plugin, PrecipitationKind, Stage, WeatherState};

/// A preset holds for at least one fixed tick, then blends into the next preset.
/// The last front blends back into the first. A zero-length blend cuts directly.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WeatherFront {
    pub weather: WeatherState,
    pub hold_ticks: NonZeroU32,
    pub blend_ticks: u32,
}

/// The complete replay state, including the game's forecast and its clock.
/// An empty forecast explicitly selects clear weather.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Atmosphere {
    fronts: Vec<WeatherFront>,
    tick: u64,
}

impl Atmosphere {
    pub fn new(fronts: Vec<WeatherFront>) -> Self {
        Self { fronts, tick: 0 }
    }

    pub fn stationary(weather: WeatherState) -> Self {
        Self::new(vec![WeatherFront {
            weather,
            hold_ticks: NonZeroU32::MIN,
            blend_ticks: 0,
        }])
    }

    pub fn tick(&self) -> u64 {
        self.tick
    }

    /// Immediately seek to an authoritative fixed tick, including across a loop.
    pub fn seek(&mut self, tick: u64) {
        self.tick = tick;
    }

    pub fn advance(&mut self) -> WeatherState {
        self.tick = self.tick.wrapping_add(1);
        self.weather()
    }

    pub fn weather(&self) -> WeatherState {
        let span = |f: &WeatherFront| u64::from(f.hold_ticks.get()) + u64::from(f.blend_ticks);
        match self.fronts.as_slice() {
            [] => return WeatherState::CLEAR,
            [only] => return only.weather.sanitized(),
            _ => {}
        }
        let period = self.fronts.iter().map(span).fold(0u64, u64::saturating_add);
        let mut t = self.tick % period;
        for (i, front) in self.fronts.iter().enumerate() {
            let hold = u64::from(front.hold_ticks.get());
            if t < hold {
                return front.weather.sanitized();
            }
            if t < span(front) {
                // There are exactly blend_ticks interior samples between the endpoints.
                let alpha = ((t - hold + 1) as f64 / (1.0 + f64::from(front.blend_ticks))) as f32;
                let next = self.fronts[(i + 1) % self.fronts.len()];
                return blend(front.weather.sanitized(), next.weather.sanitized(), alpha);
            }
            t -= span(front);
        }
        unreachable!("tick modulo period belongs to one of the fronts")
    }
}

fn blend(a: WeatherState, b: WeatherState, t: f32) -> WeatherState {
    // Use f64 intermediates to avoid overflow between opposite finite f32 extremes.
    let mix = |a: f32, b: f32| (f64::from(a) + (f64::from(b) - f64::from(a)) * f64::from(t)) as f32;
    let (precipitation, rate) =
        if a.precipitation == b.precipitation || a.precipitation == PrecipitationKind::None {
            (
                b.precipitation,
                mix(a.precipitation_rate, b.precipitation_rate),
            )
        } else if b.precipitation == PrecipitationKind::None {
            (a.precipitation, mix(a.precipitation_rate, 0.0))
        } else if t < 0.5 {
            (a.precipitation, a.precipitation_rate * (1.0 - 2.0 * t))
        } else {
            (b.precipitation, b.precipitation_rate * (2.0 * t - 1.0))
        };
    WeatherState {
        cloud_cover: mix(a.cloud_cover, b.cloud_cover),
        precipitation,
        precipitation_rate: rate,
        fog_density: mix(a.fog_density, b.fog_density),
        fog_tint: match (a.fog_tint, b.fog_tint) {
            (Some(x), Some(y)) => Some(std::array::from_fn(|i| {
                mix(x[i].into(), y[i].into()).round() as u8
            })),
            (x, y) => {
                if t < 0.5 {
                    x
                } else {
                    y
                }
            }
        },
        wind: glam::Vec3::from_array(std::array::from_fn(|i| mix(a.wind[i], b.wind[i]))),
        temperature_c: mix(a.temperature_c, b.temperature_c),
        humidity: mix(a.humidity, b.humidity),
        surface_wetness: mix(a.surface_wetness, b.surface_wetness),
        snow_cover: mix(a.snow_cover, b.snow_cover),
    }
}

/// Opt-in authoritative weather writer. Menus and scenes with only an
/// `EnvironmentPlugin` retain their authored static 2D fog.
#[derive(Clone, Default)]
pub struct AtmospherePlugin(pub Atmosphere);

struct Installed;

impl Plugin for AtmospherePlugin {
    fn build(&self, app: &mut App) {
        app.resources
            .get_or_insert_default::<Environment>()
            .set_weather(self.0.weather());
        app.insert_resource(self.0.clone());
        if app.resources.contains::<Installed>() {
            return;
        }
        app.insert_resource(Installed);
        app.add_system(Stage::FixedPreUpdate, |_, resources| {
            if let Some(atmosphere) = resources.get_mut::<Atmosphere>() {
                let weather = atmosphere.advance();
                resources
                    .get_or_insert_default::<Environment>()
                    .set_weather(weather);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AppConfig, EnvironmentPlugin};
    use std::time::Duration;

    fn forecast() -> Atmosphere {
        let mut cold = WeatherState::CLEAR;
        cold.temperature_c = -5.0;
        cold.fog_density = 1.0;
        cold.snow_cover = 0.75;
        cold.precipitation = PrecipitationKind::Snow;
        cold.precipitation_rate = 0.5;
        Atmosphere::new(vec![
            WeatherFront {
                weather: WeatherState::CLEAR,
                hold_ticks: NonZeroU32::MIN,
                blend_ticks: 3,
            },
            WeatherFront {
                weather: cold,
                hold_ticks: NonZeroU32::MIN,
                blend_ticks: 0,
            },
        ])
    }

    #[test]
    fn fronts_blend_wrap_and_restore_exactly() {
        let mut a = forecast();
        for (tick, density) in [0., 0.25, 0.5, 0.75, 1., 0.].into_iter().enumerate() {
            a.seek(tick as u64);
            assert_eq!(a.weather().fog_density.to_bits(), f32::to_bits(density));
            assert_eq!(a.weather().precipitation_rate, density * 0.5);
        }
        a.seek(u64::MAX - 1);
        let mut restored: Atmosphere =
            serde_json::from_slice(&serde_json::to_vec(&a).unwrap()).unwrap();
        for _ in 0..12 {
            assert_eq!(a.advance(), restored.advance());
        }
    }

    #[test]
    fn weather_uses_fixed_ticks_independent_of_frame_rate_and_plugin_order() {
        for first in [true, false] {
            let run = |chunks: &[u64]| {
                let mut app = App::new(AppConfig {
                    worker_threads: Some(1),
                    ..Default::default()
                });
                let mut a = forecast();
                a.seek(2);
                if first {
                    app.add_plugin(EnvironmentPlugin::default());
                }
                app.add_plugin(AtmospherePlugin(a.clone()));
                if !first {
                    app.add_plugin(EnvironmentPlugin::default());
                }
                assert_eq!(
                    *app.resources.get::<Environment>().unwrap().weather(),
                    a.weather()
                );
                app.add_plugin(AtmospherePlugin(a)); // one fixed system
                for &ms in chunks {
                    app.tick_frame_with_dt(Duration::from_millis(ms));
                }
                let sim = app.resources.get::<Atmosphere>().unwrap();
                let env = app.resources.get::<Environment>().unwrap();
                assert_eq!(*env.weather(), sim.weather());
                (sim.tick(), *env.weather())
            };
            assert_eq!(run(&[25, 25, 25, 25]), run(&[50, 50]));
            assert!(run(&[25, 25]).0 > 2);
        }
    }
}
