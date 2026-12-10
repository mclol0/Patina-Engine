use super::{IVec2, MAX_PLAYERS, SIZE, WIDTH, pixel_canvas::PixelCanvas};
use engine::prelude::ImageAsset;
const COLORS: [[u8; 3]; 4] = [
    [241, 165, 88],
    [114, 209, 171],
    [241, 120, 143],
    [133, 172, 239],
];
#[derive(PartialEq)]
pub(super) struct HarborView {
    pub crew: [Option<IVec2>; MAX_PLAYERS],
    pub scroll: i32,
    pub tide: u32,
    pub marks: [bool; MAX_PLAYERS],
    pub rows: [(String, u8); MAX_PLAYERS],
}
pub(super) fn draw(s: &HarborView) -> ImageAsset {
    let mut c = PixelCanvas::new(SIZE.x as i32, SIZE.y as i32, [20, 36, 49, 255]);
    let white = [244, 232, 202];
    let blue = [100, 147, 168];
    c.text(8, 5, "Signal Ferry", 2, white);
    c.text(242, 9, &format!("Crossings  {:02}", s.tide), 1, white);
    c.text(8, 26, "All crews ring inside the gold buoys", 1, blue);
    c.rect(0, 40, 380, 95, [47, 96, 114]);
    c.rect(0, 40, 380, 6, [63, 116, 127]);
    for x in (0..WIDTH).step_by(19) {
        for y in [57, 78, 99, 120] {
            c.rect(x - s.scroll + y % 13, y, 6, 1, [69, 132, 146]);
        }
    }
    for x in [100, WIDTH - 100] {
        let on = (x == 100) == s.tide.is_multiple_of(2);
        let ink = if on { [245, 200, 103] } else { [133, 153, 151] };
        for dx in [-40, 40] {
            let left = x + dx - s.scroll;
            c.rect(left, 48, 3, 6, ink);
            c.rect(left - 2, 54, 7, 2, ink);
            c.rect(left, 123, 3, 6, ink);
            c.rect(left - 2, 129, 7, 2, ink);
        }
    }
    for (i, p) in s.crew.iter().enumerate() {
        if let Some(p) = p {
            let (x, y) = (p.x - s.scroll, p.y);
            c.rect(x - 5, y - 2, 11, 5, COLORS[i]);
            c.rect(x + 6, y - 1, 2, 3, COLORS[i]);
            c.rect(x - 2, y - 3, 4, 2, white);
            if s.marks[i] {
                c.rect(x - 1, y - 13, 2, 4, white);
                c.rect(x - 1, y - 8, 2, 1, white);
            }
        }
    }
    for (i, (button, intensity)) in s.rows.iter().enumerate() {
        let x = 8 + ((i % 2) * 189) as i32;
        let y = 141 + ((i / 2) * 13) as i32;
        c.rect(x, y + 2, 4, 4, COLORS[i]);
        if s.crew[i].is_some() {
            c.text(
                x + 8,
                y,
                &format!("P{} {}  rumble {}%", i + 1, button, intensity),
                1,
                white,
            );
        } else {
            c.text(x + 8, y, &format!("P{} open", i + 1), 1, blue);
        }
    }
    c.text(8, 172, "Enter / Start join   Esc / Select leave", 1, white);
    c.text(8, 184, "Move: arrows / stick    Rumble: 1-4", 1, blue);
    c.0
}
