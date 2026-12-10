//! Luminance checks in linear sRGB, plus full-severity Machado–Oliveira–Fernandes simulations.
use crate::Color;

fn linear(rgb: [u8; 3]) -> [f64; 3] {
    rgb.map(|c| Color::srgb_channel_to_linear(f32::from(c) / 255.))
}
fn luminance([r, g, b]: [f64; 3]) -> f64 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}
fn ratio(a: f64, b: f64) -> f64 {
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}
pub(super) fn contrast(ink: [u8; 3], background: [u8; 3]) -> f64 {
    ratio(luminance(linear(ink)), luminance(linear(background)))
}

/// Simulated contrast for protanopia, deuteranopia and tritanopia in that order. These
/// estimates help an author inspect a palette. Interactive states still need distinct labels.
pub fn simulated_contrast(ink: [u8; 3], background: [u8; 3]) -> [f64; 3] {
    // https://www.inf.ufrgs.br/~oliveira/pubs_files/CVD_Simulation/CVD_Simulation.html
    const MATRICES: [[[f64; 3]; 3]; 3] = [
        [
            [0.152286, 1.052583, -0.204868],
            [0.114503, 0.786281, 0.099216],
            [-0.003882, -0.048116, 1.051998],
        ],
        [
            [0.367322, 0.860646, -0.227968],
            [0.280085, 0.672501, 0.047413],
            [-0.011820, 0.042940, 0.968881],
        ],
        [
            [1.255528, -0.076749, -0.178779],
            [-0.078411, 0.930809, 0.147602],
            [0.004733, 0.691367, 0.303900],
        ],
    ];
    MATRICES.map(|matrix| {
        let transform =
            |[r, g, b]: [f64; 3]| matrix.map(|[a, c, d]| (a * r + c * g + d * b).clamp(0., 1.));
        ratio(
            luminance(transform(linear(ink))),
            luminance(transform(linear(background))),
        )
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn black_white_and_red_green_primaries_use_linear_light() {
        assert_eq!(contrast([255; 3], [0; 3]), 21.);
        assert_eq!(contrast([160; 3], [160; 3]), 1.);
        assert!(
            simulated_contrast([255; 3], [0; 3])
                .iter()
                .all(|v| (v - 21.).abs() < 1e-4)
        );
        let [p, d, t] = simulated_contrast([255, 0, 0], [0, 255, 0]);
        assert!(p > d && p > 4.5 && d < 2.5 && t > 2.0);
    }
}
