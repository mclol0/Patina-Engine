//! World2d debug image. Terrain, route and arrows use the same scene and field as the agents.
use super::{CELLS, GOAL, HEADER, Layout, Options, TILE, UI_SIZE};
use crate::pixel_glyphs::GLYPHS;
use engine::{
    nav::{Cell, FlowField, Path},
    prelude::ImageAsset,
};

type Ink = [u8; 3];
const NIGHT: Ink = [28, 36, 44];
const PAPER: Ink = [232, 230, 202];
const MUTED: Ink = [153, 175, 166];
const ROUTE: Ink = [255, 178, 70];
const FLOW: Ink = [75, 121, 127];

struct Canvas {
    data: Vec<u8>,
}
impl Canvas {
    fn new() -> Self {
        let mut data = Vec::new();
        for _ in 0..UI_SIZE.x * UI_SIZE.y {
            data.extend_from_slice(&[NIGHT[0], NIGHT[1], NIGHT[2], 255]);
        }
        Self { data }
    }
    fn dot(&mut self, x: i32, y: i32, color: Ink) {
        let (Ok(x), Ok(y)) = (u32::try_from(x), u32::try_from(y)) else {
            return;
        };
        if x >= UI_SIZE.x || y >= UI_SIZE.y {
            return;
        }
        let i = usize::try_from((y * UI_SIZE.x + x) * 4).expect("bounded framebuffer");
        self.data[i..i + 3].copy_from_slice(&color);
    }
    fn line(&mut self, from: [i32; 2], to: [i32; 2], ink: Ink) {
        let [mut x, mut y] = from;
        let dx = (to[0] - x).abs();
        let dy = -(to[1] - y).abs();
        let mut err = dx + dy;
        loop {
            self.dot(x, y, ink);
            if [x, y] == to {
                break;
            }
            let twice = 2 * err;
            if twice >= dy {
                err += dy;
                x += (to[0] - x).signum();
            }
            if twice <= dx {
                err += dx;
                y += (to[1] - y).signum();
            }
        }
    }
    fn text(&mut self, mut x: i32, y: i32, text: &str, ink: Ink, scale: i32) {
        for byte in text.bytes() {
            if (b'!'..=b'~').contains(&byte) {
                for (row, mask) in GLYPHS[usize::from(byte - b'!')].iter().enumerate() {
                    for col in 0..5 {
                        if mask & (16 >> col) != 0 {
                            for dy in 0..scale {
                                for dx in 0..scale {
                                    self.dot(
                                        x + col * scale + dx,
                                        y + i32::try_from(row).unwrap() * scale + dy,
                                        ink,
                                    );
                                }
                            }
                        }
                    }
                }
            }
            x += 6 * scale;
        }
    }
}

fn center(c: Cell) -> [i32; 2] {
    [c.0[0] * TILE + TILE / 2, HEADER + c.0[1] * TILE + TILE / 2]
}

fn terrain(tile: u8, x: i32, y: i32) -> Ink {
    let grid = x == 0 || y == 0;
    match tile {
        b'#' => {
            if (x + if y < 8 { 4 } else { 0 }) % 10 == 0 || y % 8 == 0 {
                [53, 66, 71]
            } else if y % 8 == 1 {
                [111, 124, 113]
            } else {
                [86, 99, 95]
            }
        }
        b'=' | b'E' | b'S' | b'D' => {
            if grid {
                [145, 132, 101]
            } else if (x * 11 + y * 7) % 61 == 0 {
                [209, 186, 140]
            } else {
                [184, 164, 121]
            }
        }
        b'm' => {
            if grid {
                [101, 81, 65]
            } else if (x + 3 * y) % 15 == 0 {
                [148, 113, 77]
            } else {
                [125, 93, 70]
            }
        }
        b'L' | b'H' => {
            if x == 4 || x == 11 || ((4..=11).contains(&x) && y % 5 == 1) {
                [218, 168, 93]
            } else {
                [73, 81, 70]
            }
        }
        _ => {
            if grid {
                [85, 107, 84]
            } else if (x * 5 + y * 7) % 53 == 0 {
                [135, 156, 108]
            } else {
                [105, 131, 94]
            }
        }
    }
}

pub(super) fn background(
    layout: &Layout,
    field: Option<&FlowField>,
    path: Option<&Path>,
    options: Options,
) -> ImageAsset {
    let mut img = Canvas::new();
    img.text(8, 5, "Towpath crossing", PAPER, 2);
    img.text(
        239,
        7,
        if options.closed {
            "GATE CLOSED"
        } else {
            "GATE OPEN"
        },
        if options.closed { ROUTE } else { MUTED },
        1,
    );
    for y in 0..CELLS[1] {
        for x in 0..CELLS[0] {
            let cell = Cell::new(x, y);
            let tile = layout.tile(cell);
            for py in 0..TILE {
                for px in 0..TILE {
                    img.dot(x * TILE + px, HEADER + y * TILE + py, terrain(tile, px, py));
                }
            }
            if x == 6 && (3..=9).contains(&y) {
                for py in 0..TILE {
                    let row = HEADER + y * TILE + py;
                    img.dot(x * TILE + 4, row, [123, 88, 58]);
                    img.dot(x * TILE + 11, row, [123, 88, 58]);
                    if py % 5 == 1 {
                        img.line([x * TILE + 5, row], [x * TILE + 10, row], [216, 173, 109]);
                    }
                }
            }
            let [cx, cy] = center(cell);
            if options.flow
                && let Some(edge) = field.and_then(|f| f.next(cell))
            {
                let dx = (edge.to.0[0] - x).signum();
                let dy = (edge.to.0[1] - y).signum();
                let tip = [cx + 3 * dx, cy + 3 * dy];
                img.line([cx - 2 * dx, cy - 2 * dy], tip, FLOW);
                img.dot(tip[0] - dx + dy, tip[1] - dy - dx, FLOW);
                img.dot(tip[0] - dx - dy, tip[1] - dy + dx, FLOW);
            }
            if tile == b'D' {
                for side in [-6, 6] {
                    img.line([cx + side, cy - 6], [cx + side, cy + 5], NIGHT);
                }
                if options.closed {
                    for oy in [-3, -2, 2, 3] {
                        img.line([cx - 6, cy + oy], [cx + 6, cy + oy], [121, 68, 52]);
                    }
                }
            }
        }
    }
    if options.path
        && let Some(path) = path
    {
        for pair in path.steps.windows(2) {
            let a = center(pair[0].cell);
            let b = center(pair[1].cell);
            img.line(a, b, ROUTE);
            img.dot(a[0], a[1], PAPER);
        }
    }
    let [x, y] = center(GOAL);
    img.line([x - 3, y + 5], [x - 3, y - 6], NIGHT);
    for row in 0..4 {
        img.line([x - 2, y - 6 + row], [x + 3 - row, y - 6 + row], PAPER);
    }
    let y = HEADER + CELLS[1] * TILE + 5;
    img.text(8, y, "D Gate   F Flow   P Path   R Restart", PAPER, 1);
    img.text(8, y + 12, "Road 1 / Grass 3 / Mud 8", MUTED, 1);
    if let Some(path) = path {
        img.text(242, y + 12, &format!("Route cost {}", path.cost), ROUTE, 1);
    }
    ImageAsset {
        width: UI_SIZE.x,
        height: UI_SIZE.y,
        rgba8: img.data,
    }
}

pub(super) fn walker(shirt: Ink) -> ImageAsset {
    let rows = [
        "...ooo...",
        "..ooooo..",
        "..oxxxo..",
        "..oxoxo..",
        "...xx....",
        "..sssss..",
        ".xsssssx.",
        "..sssss..",
        "...bbb...",
        "..bb.bb..",
        "..oo.oo..",
    ];
    let mut rgba8 = Vec::new();
    for row in rows {
        for b in row.bytes() {
            let pix = match b {
                b'o' => [55, 47, 44, 255],
                b'x' => [239, 187, 135, 255],
                b's' => [shirt[0], shirt[1], shirt[2], 255],
                b'b' => [64, 74, 91, 255],
                _ => [0, 0, 0, 0],
            };
            rgba8.extend_from_slice(&pix);
        }
    }
    ImageAsset {
        width: 9,
        height: 11,
        rgba8,
    }
}
