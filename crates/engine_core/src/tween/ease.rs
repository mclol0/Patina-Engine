//! Easing is evaluated on a unit interval. Transcendental functions use the same Rust
//! implementation on native and Wasm. Key positions and values are normalized u16s.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Family {
    Quadratic,
    Cubic,
    Quartic,
    Quintic,
    Sine,
    Circular,
    Exponential,
    Bounce,
    Back,
    Elastic,
}

impl Family {
    fn ease_in(self, t: f64) -> f64 {
        if t == 0. || t == 1. {
            return t;
        }
        let square = t * t;
        match self {
            Self::Quadratic => square,
            Self::Cubic => square * t,
            Self::Quartic => square * square,
            Self::Quintic => square * square * t,
            Self::Sine => 1.0 - libm::cos(t * std::f64::consts::FRAC_PI_2),
            Self::Circular => 1.0 - libm::sqrt(1.0 - square),
            Self::Exponential => (libm::exp2(10.0 * t) - 1.0) / 1023.0,
            Self::Bounce => 1.0 - bounce_out(1.0 - t),
            Self::Back => square * (2.70158 * t - 1.70158),
            Self::Elastic => {
                -libm::exp2(10. * t - 10.)
                    * libm::sin((10. * t - 10.75) * std::f64::consts::TAU / 3.)
            }
        }
    }
}

fn bounce_out(t: f64) -> f64 {
    let (x, offset) = if t < 1.0 / 2.75 {
        (t, 0.)
    } else if t < 2.0 / 2.75 {
        (t - 1.5 / 2.75, 0.75)
    } else if t < 2.5 / 2.75 {
        (t - 2.25 / 2.75, 0.9375)
    } else {
        (t - 2.625 / 2.75, 0.984375)
    };
    7.5625 * x * x + offset
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Key {
    pub at: u16,
    pub value: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ease {
    Linear,
    SmoothStep,
    In(Family),
    Out(Family),
    InOut(Family),
    Curve(Vec<Key>),
}

impl Ease {
    pub(super) fn validate(&self) -> Result<(), &'static str> {
        if let Self::Curve(keys) = self
            && (keys.first() != Some(&Key { at: 0, value: 0 })
                || keys.last()
                    != Some(&Key {
                        at: u16::MAX,
                        value: u16::MAX,
                    })
                || keys.windows(2).any(|pair| pair[0].at >= pair[1].at))
        {
            return Err("curve needs strictly increasing keys from (0, 0) to (65535, 65535)");
        }
        Ok(())
    }

    pub(super) fn sample(&self, t: f64) -> f64 {
        if t <= 0. || t >= 1. {
            return t;
        }
        match self {
            Self::Linear => t,
            Self::SmoothStep => t * t * (3.0 - 2.0 * t),
            Self::In(f) => f.ease_in(t),
            Self::Out(f) => 1.0 - f.ease_in(1.0 - t),
            Self::InOut(f) => {
                if t < 0.5 {
                    0.5 * f.ease_in(2.0 * t)
                } else {
                    1.0 - 0.5 * f.ease_in(2.0 * (1.0 - t))
                }
            }
            Self::Curve(keys) => {
                let x = t * f64::from(u16::MAX);
                let i = keys.partition_point(|k| f64::from(k.at) < x);
                let (a, b) = (keys[i - 1], keys[i]);
                let f = (x - f64::from(a.at)) / f64::from(b.at - a.at);
                (f64::from(a.value) + (f64::from(b.value) - f64::from(a.value)) * f)
                    / f64::from(u16::MAX)
            }
        }
    }
}
