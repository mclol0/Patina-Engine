use super::{HEIGHT, WIDTH, pixel_canvas::PixelCanvas};
use engine::prelude::ImageAsset;
type Ink = [u8; 3];
const NIGHT: Ink = [38, 52, 58];
const WATER: Ink = [62, 104, 116];
const PLASTER: Ink = [215, 187, 144];
const ROOF: Ink = [155, 87, 70];
const SHADE: Ink = [94, 80, 68];

fn line(img: &mut PixelCanvas, a: [i32; 2], b: [i32; 2], ink: Ink) {
    let [mut x, mut y] = a;
    let dx = (b[0] - x).abs();
    let dy = -(b[1] - y).abs();
    let mut err = dx + dy;
    loop {
        img.dot(x, y, ink);
        if [x, y] == b {
            break;
        }
        let e = 2 * err;
        if e >= dy {
            err += dy;
            x += (b[0] - x).signum();
        }
        if e <= dx {
            err += dx;
            y += (b[1] - y).signum();
        }
    }
}
fn building(img: &mut PixelCanvas, x: i32, y: i32, w: i32, h: i32, roof: Ink) {
    img.rect(x + 2, y + 10, w - 4, h - 10, PLASTER);
    for k in 0..10 {
        img.rect(x + 9 - k, y + k, w - 18 + 2 * k, 1, roof);
    }
    img.rect(x, y + 10, w, 2, SHADE);
    for xx in (x + 8..x + w - 7).step_by(16) {
        img.rect(xx, y + 17, 6, 9, SHADE);
        img.rect(xx + 1, y + 17, 3, 6, [140, 172, 167]);
        img.rect(xx - 1, y + 25, 8, 2, [183, 157, 116]);
    }
}
pub(super) fn landscape() -> ImageAsset {
    let mut img = PixelCanvas::new(WIDTH, HEIGHT, [213, 214, 178, 255]);
    // A stepped sky and distant headland keep the horizon readable at integer scale.
    img.rect(0, 29, WIDTH, 27, [173, 197, 184]);
    img.rect(0, 56, WIDTH, 25, [202, 207, 175]);
    for (x, y, w) in [
        (34, 41, 40),
        (43, 38, 18),
        (173, 52, 48),
        (188, 48, 21),
        (323, 40, 52),
        (330, 37, 28),
    ] {
        img.rect(x, y, w, 3, [230, 220, 185]);
    }
    for x in 0..WIDTH {
        let y = 77 + (x.rem_euclid(89) - 43).abs() / 7 + (x.rem_euclid(39) - 19).abs() / 6;
        img.rect(x, y, 1, 102 - y, [132, 156, 139]);
    }
    building(&mut img, 7, 66, 78, 46, [164, 97, 74]);
    building(&mut img, 87, 77, 49, 35, [123, 124, 105]);
    building(&mut img, 248, 65, 65, 47, ROOF);
    building(&mut img, 317, 56, 73, 56, [116, 112, 101]);
    for (x, h) in [(282, 30), (354, 38), (368, 29)] {
        img.rect(x, 80 - h, 6, h, ROOF);
        img.rect(x - 1, 79 - h, 8, 3, SHADE);
        for y in (85 - h..80).step_by(5) {
            img.rect(x, y, 6, 1, [188, 139, 105]);
        }
    }
    // Struts and pilings have sharp vertical edges for the displacement hooks.
    for x in (14..WIDTH).step_by(25) {
        img.rect(x, 86, 2, 25, SHADE);
        line(&mut img, [x, 90], [x + 25, 96], SHADE);
    }
    img.rect(0, 105, WIDTH, 7, [190, 163, 116]);
    img.rect(0, 111, WIDTH, 6, [123, 113, 89]);
    img.rect(0, 118, WIDTH, HEIGHT - 118, WATER);
    for y in 118..HEIGHT {
        let mirror = 117 - (y - 118) * 4 / 5;
        if mirror < 30 {
            continue;
        }
        for x in 0..WIDTH {
            let shift = ((y * 17) % 7) - 3;
            let sample = (mirror * WIDTH + (x + shift).clamp(0, WIDTH - 1)) * 4;
            let mut reflected = [0; 3];
            for (i, out) in reflected.iter_mut().enumerate() {
                let v = img.0.rgba8[sample as usize + i];
                *out = ((u16::from(v) * 2 + u16::from(WATER[i]) * 3) / 5) as u8;
            }
            img.dot(x, y, reflected);
        }
    }
    for x in (16..WIDTH).step_by(41) {
        img.rect(x, 106, 5, 34, SHADE);
        img.rect(x + 1, 108, 2, 28, [169, 146, 104]);
        img.rect(x - 2, 105, 9, 3, [105, 88, 65]);
        img.rect(x + 1, 140, 4, 15, [72, 92, 92]);
    }
    for y in 123..HEIGHT {
        for x in (3..WIDTH).step_by(11) {
            if (x * 37 + y * 51) % 29 == 0 {
                img.rect(x, y, 6, 1, [158, 180, 159]);
            }
        }
    }
    // Mooring stakes continue through the reflection and make a single shifted pixel visible.
    img.rect(196, 95, 5, 63, NIGHT);
    img.rect(197, 96, 2, 57, [188, 159, 109]);
    line(&mut img, [149, 107], [198, 98], SHADE);
    img.0
}

pub(super) fn actor() -> ImageAsset {
    let mut img = PixelCanvas::new(11, 15, [0, 0, 0, 0]);
    img.rect(2, 1, 7, 3, [217, 174, 88]);
    img.rect(0, 4, 11, 2, [207, 150, 72]);
    img.rect(3, 6, 5, 3, [224, 166, 120]);
    img.rect(2, 9, 7, 4, [70, 119, 127]);
    img.dot(7, 7, NIGHT);
    for x in [3, 6] {
        img.rect(x, 13, 2, 2, NIGHT);
    }
    img.0
}

pub(super) fn header(mode: &str, compiled: u64, ready: bool, error: Option<&str>) -> ImageAsset {
    let mut img = PixelCanvas::new(WIDTH, 31, [32, 44, 50, 255]);
    img.text(7, 3, "Saltworks", 2, [238, 230, 200]);
    let status = if error.is_some() {
        "Reload error"
    } else if ready {
        "Ready"
    } else {
        "Warming"
    };
    img.text(
        129,
        2,
        &format!("{} / {}   Builds {}", mode, status, compiled),
        1,
        [185, 202, 177],
    );
    img.text(
        7,
        20,
        error.unwrap_or("0 Original  1 Water  2 Heat  3 Damage  Arrows Walk  Space Freeze"),
        1,
        [179, 197, 180],
    );
    img.0
}
