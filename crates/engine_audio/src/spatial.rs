//! Spatial sound in world pixels (east, south, height). Distance includes height;
//! the horizontal displacement on screen determines the stereo image.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AudioEmitter2d {
    pub position: [f32; 3],
    /// Full-volume radius around the listener.
    pub near_px: f32,
    /// Distance at which the sound becomes silent.
    pub far_px: f32,
}

impl AudioEmitter2d {
    /// Linear distance rolloff and equal-power stereo panning. A source on
    /// the listener has equal energy in both channels. Invalid coordinates mute.
    pub fn gains(self, listener: [f32; 3]) -> [f32; 2] {
        if !self.near_px.is_finite() || !self.far_px.is_finite() {
            return [0.0; 2];
        }
        let [dx, dy, dh]: [f64; 3] =
            std::array::from_fn(|i| f64::from(self.position[i]) - f64::from(listener[i]));
        let distance = (dx * dx + dy * dy + dh * dh).sqrt();
        let near = f64::from(self.near_px.max(0.0));
        let far = f64::from(self.far_px);
        if !distance.is_finite() || far <= near || distance >= far {
            return [0.0; 2];
        }
        let volume = 1.0 - ((distance - near) / (far - near)).max(0.0);
        // Directional near field: avoid a hard left/right flip as a source
        // crosses the listener's head. At least one pixel of separation.
        let pan = (dx / distance.max(near).max(1.0)).clamp(-1.0, 1.0);
        [
            (volume * ((1.0 - pan) * 0.5).sqrt()) as f32,
            (volume * ((1.0 + pan) * 0.5).sqrt()) as f32,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn distance_and_direction_in_world_pixels() {
        let mut e = AudioEmitter2d {
            position: [0.; 3],
            near_px: 2.,
            far_px: 10.,
        };
        let origin = [0.; 3];
        let center = e.gains(origin);
        assert_eq!(center[0], center[1]);
        assert!((center[0] * center[0] * 2.0 - 1.0).abs() < 1e-6);
        e.position[0] = 6.;
        assert_eq!(e.gains(origin), [0., 0.5]);
        assert_eq!(e.gains([12., 0., 0.]), [0.5, 0.]);
        assert_eq!(e.gains([6., 0., 10.]), [0., 0.]);
        assert_eq!(e.gains([f32::NAN, 0., 0.]), [0., 0.]);
    }
}
