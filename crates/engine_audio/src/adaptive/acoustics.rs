//! Spatial mix parameters and bounded, sample-rate-aware effects for a 2D listener.
use engine_core::environment::{PrecipitationKind, WeatherState};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct VoiceAcoustics {
    /// Lower priorities yield first at the global and per-sound limits.
    pub priority: i16,
    /// A closed wall at 1 reduces direct level and moves the low-pass corner to 650 Hz.
    pub occlusion: f32,
}
impl VoiceAcoustics {
    pub fn between(
        emitter: [f32; 3],
        listener: [f32; 3],
        priority: i16,
        blocked: impl FnOnce([f32; 2], [f32; 2]) -> bool,
    ) -> Self {
        Self {
            priority,
            occlusion: if blocked([listener[0], listener[1]], [emitter[0], emitter[1]]) {
                1.
            } else {
                0.
            },
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub(crate) struct LowPass {
    alpha: f32,
    gain: f32,
    history: [f32; 2],
}
impl Default for LowPass {
    fn default() -> Self {
        Self {
            alpha: 1.,
            gain: 1.,
            history: [0.; 2],
        }
    }
}
impl LowPass {
    pub(crate) fn configure(&mut self, occlusion: f32, rate: u32) {
        let amount = unit(occlusion);
        self.alpha = if amount == 0. {
            1.
        } else {
            let max = (rate as f32 * 0.49).min(20_000.);
            let min = max.min(650.);
            let corner = max * (min / max).powf(amount);
            1. - (-std::f32::consts::TAU * corner / rate as f32).exp()
        };
        self.gain = 1. - 0.55 * amount;
    }
    pub(crate) fn run(&mut self, pair: [f32; 2]) -> [f32; 2] {
        if self.alpha == 1. {
            self.history = pair;
            return pair;
        }
        for (hist, x) in self.history.iter_mut().zip(pair) {
            *hist += self.alpha * (x - *hist)
        }
        self.history.map(|v| v * self.gain)
    }
}
fn unit(v: f32) -> f32 {
    if v.is_finite() { v.clamp(0., 1.) } else { 0. }
}
/// Wet level at a listener inside an axis-aligned room, with an optional edge crossfade.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReverbZone {
    pub min: [f32; 2],
    pub max: [f32; 2],
    pub edge_px: f32,
    pub wet: f32,
}
impl ReverbZone {
    pub fn at(&self, p: [f32; 2]) -> f32 {
        if self
            .min
            .into_iter()
            .chain(self.max)
            .chain(p)
            .any(|x| !x.is_finite())
            || !self.edge_px.is_finite()
            || self.edge_px < 0.
        {
            return 0.;
        }
        let d = (p[0] - self.min[0])
            .min(self.max[0] - p[0])
            .min(p[1] - self.min[1])
            .min(self.max[1] - p[1]);
        if d <= 0. {
            return 0.;
        }
        unit(self.wet)
            * if self.edge_px > 0. {
                unit(d / self.edge_px)
            } else {
                1.
            }
    }
}
#[derive(Debug)]
pub(crate) struct Room {
    line: Vec<[f32; 2]>,
    index: usize,
    wet: f32,
    target: f32,
    step: f32,
}
impl Room {
    pub(crate) fn new(rate: u32) -> Self {
        Self {
            line: vec![[0.; 2]; (u64::from(rate) * 73 / 1000).clamp(1, 32_768) as usize],
            index: 0,
            wet: 0.,
            target: 0.,
            step: (50. / rate as f32).min(1.),
        }
    }
    pub(crate) fn set(&mut self, v: f32) {
        self.target = unit(v)
    }
    pub(crate) fn clear(&mut self) {
        self.line.fill([0.; 2]);
        self.index = 0;
        self.wet = 0.;
        self.target = 0.
    }
    pub(crate) fn mix(&mut self, dry: [f32; 2]) -> [f32; 2] {
        if self.target == 0. && self.wet == 0. {
            return [0.; 2];
        }
        self.wet += (self.target - self.wet).clamp(-self.step, self.step);
        let delayed = self.line[self.index];
        self.line[self.index] = [
            dry[0] * self.wet + delayed[1] * 0.47,
            dry[1] * self.wet + delayed[0] * 0.49,
        ];
        self.index = (self.index + 1) % self.line.len();
        if self.wet == 0. {
            self.clear();
            return [0.; 2];
        }
        delayed.map(|x| x * self.wet * 0.55)
    }
}
/// Wind energy and precipitation density for the current listener.
#[derive(Clone, Copy, Debug, Default)]
pub struct WeatherAmbience {
    pub wind: f32,
    pub rain: f32,
}
impl From<WeatherState> for WeatherAmbience {
    fn from(w: WeatherState) -> Self {
        let wind = unit(w.wind.length() / 96.);
        let rain = match w.precipitation {
            PrecipitationKind::Rain | PrecipitationKind::Hail => 1.,
            PrecipitationKind::Sleet => 0.55,
            _ => 0.,
        } * unit(w.precipitation_rate);
        Self { wind, rain }
    }
}
#[derive(Debug)]
pub(crate) struct WindRain {
    seed: u32,
    low: f32,
    previous: f32,
    target: [f32; 2],
    gains: [f32; 2],
    smooth: f32,
    alpha: f32,
}
impl WindRain {
    pub(crate) fn new(rate: u32) -> Self {
        Self {
            seed: 0x6d1b9475,
            low: 0.,
            previous: 0.,
            target: [0.; 2],
            gains: [0.; 2],
            smooth: (12. / rate as f32).min(1.),
            alpha: 1. - (-std::f32::consts::TAU * 400. / rate as f32).exp(),
        }
    }
    pub(crate) fn set(&mut self, w: WeatherAmbience) {
        self.target = [unit(w.wind), unit(w.rain)]
    }
    pub(crate) fn next(&mut self) -> [f32; 2] {
        if self.target == [0.; 2] && self.gains == [0.; 2] {
            return [0.; 2];
        }
        for (g, t) in self.gains.iter_mut().zip(self.target) {
            *g += (t - *g) * self.smooth;
            if (*g - t).abs() < 1e-6 {
                *g = t
            }
        }
        let mut x = self.seed;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.seed = x;
        let noise = (x as i32 as f32) / (i32::MAX as f32);
        self.low += self.alpha * (noise - self.low);
        let wind = self.low * self.gains[0] * 0.18;
        let rain = (noise - self.previous) * self.gains[1] * 0.038;
        self.previous = noise;
        [wind + rain, wind - rain * 0.65]
    }
}

/// Decodes the optional audio material from a tile's authored JSON custom data.
/// Other LDtk metadata may coexist in the same object.
pub fn footstep_surface(custom_data: &str) -> Result<Option<String>, String> {
    #[derive(Deserialize)]
    struct TileAudio {
        footstep: Option<String>,
    }
    if custom_data.len() > 16 * 1024 {
        return Err("tile audio metadata exceeds 16 KiB".into());
    }
    if !custom_data.trim_start().starts_with('{') {
        return Ok(None);
    }
    let value: TileAudio = serde_json::from_str(custom_data).map_err(|e| e.to_string())?;
    if let Some(s) = &value.footstep
        && (s.is_empty() || s.len() > 128 || s.chars().any(char::is_control))
    {
        return Err("invalid footstep surface name".into());
    }
    Ok(value.footstep)
}
