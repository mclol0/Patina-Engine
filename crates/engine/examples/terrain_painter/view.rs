use super::{
    model::{COLS, ROWS, TILE, Yard},
    pixel_canvas::PixelCanvas as Surface,
};
use engine::{glam::Vec2, prelude::ImageAsset, render::SpriteRect};
pub(super) const WIDTH: i32 = COLS * TILE;
pub(super) const TOP: i32 = 31;
pub(super) const HEIGHT: i32 = TOP + ROWS * TILE + 43;
const NIGHT: [u8; 3] = [34, 44, 48];
const PALE: [u8; 3] = [238, 230, 199];
const MUTED: [u8; 3] = [163, 181, 159];
pub(super) const ROUTE: [u8; 3] = [249, 184, 85];

pub(super) fn sprite_rect(id: i32) -> SpriteRect {
    assert!(id > 0);
    let slot = (id - 1) as u32;
    SpriteRect::new(slot % 16 * 16, slot / 16 * 16, 16, 16)
}
pub(super) fn ground() -> ImageAsset {
    let mut base = Surface::new(WIDTH, ROWS * TILE, [118, 140, 98, 255]);
    for y in 0..ROWS * TILE {
        for x in 0..WIDTH {
            let t = (x * 127 + y * 137 + x * y * 3) % 97;
            if t < 3 {
                base.dot(x, y, [96, 123, 87]);
            }
            if t == 11 {
                base.dot(x, y, [146, 163, 112]);
                base.dot(x + 1, y - 1, [146, 163, 112]);
            }
        }
    }
    base.0
}
pub(super) fn overlay(yard: &Yard) -> ImageAsset {
    let mut img = Surface::new(WIDTH, ROWS * TILE, [0, 0, 0, 0]);
    if let Some(route) = &yard.route {
        for points in route.steps.windows(2) {
            let a = super::model::space().center(points[0].cell);
            let b = super::model::space().center(points[1].cell);
            for t in [0., 0.25, 0.5, 0.75] {
                let p = a.lerp(b, t).as_ivec2();
                img.dot(p.x, p.y, ROUTE);
                img.dot(p.x + 1, p.y, ROUTE);
            }
        }
    }
    for depot in super::model::DEPOTS {
        let p = super::model::space().center(depot).as_ivec2();
        for dy in -8..=2 {
            img.dot(p.x - 4, p.y + dy, NIGHT);
        }
        for dx in 0..5 {
            for dy in 0..3 {
                img.dot(p.x - 3 + dx, p.y - 8 + dy, PALE);
            }
        }
    }
    img.0
}
pub(super) fn cursor() -> ImageAsset {
    let mut img = Surface::new(TILE, TILE, [0, 0, 0, 0]);
    for i in 0..4 {
        for y in [0, 15] {
            for x in [i, 15 - i] {
                img.dot(x, y, PALE);
            }
        }
        for x in [0, 15] {
            for y in [i, 15 - i] {
                img.dot(x, y, PALE);
            }
        }
    }
    img.0
}
pub(super) fn person(player: bool) -> ImageAsset {
    let rows = [
        "...hhhhh...",
        "..hhhhhhh..",
        ".hhhhhhhhh.",
        "...fffff...",
        "...f.f.f...",
        "....fff....",
        "...ccccc...",
        "..ccccccc..",
        "..fcccccf..",
        "...bbbbb...",
        "...bb.bb...",
        "...oo.oo...",
    ];
    let mut img = Surface::new(11, 12, [0, 0, 0, 0]);
    for (y, row) in rows.iter().enumerate() {
        for (x, ch) in row.bytes().enumerate() {
            let ink = match ch {
                b'h' if player => [244, 186, 87],
                b'h' => [134, 80, 64],
                b'f' => [231, 173, 126],
                b'c' if player => [64, 139, 145],
                b'c' => [202, 107, 84],
                b'b' => [71, 79, 88],
                b'o' => [53, 54, 54],
                _ => continue,
            };
            img.dot(x as i32, y as i32, ink);
        }
    }
    img.0
}
pub(super) fn header(brush: u16) -> ImageAsset {
    let mut img = Surface::new(WIDTH, TOP, [NIGHT[0], NIGHT[1], NIGHT[2], 255]);
    img.text(7, 5, "Mason's Yard", 2, PALE);
    img.text(235, 10, "BRUSH", 1, MUTED);
    img.text(
        280,
        10,
        match brush {
            1 => "Stone wall",
            2 => "Gravel path",
            _ => "Eraser",
        },
        1,
        ROUTE,
    );
    img.0
}
pub(super) fn footer(yard: &Yard, contact: bool) -> ImageAsset {
    let mut img = Surface::new(WIDTH, 43, [NIGHT[0], NIGHT[1], NIGHT[2], 255]);
    img.text(
        7,
        3,
        "1 Wall   2 Gravel   3 Erase   Drag to paint   Arrows Move",
        1,
        PALE,
    );
    let path = yard.route.as_ref().map_or_else(
        || {
            if yard.search.is_some() {
                "Planning".into()
            } else {
                "Blocked".into()
            }
        },
        |p| format!("Route {} cells", p.steps.len()),
    );
    let status = if contact {
        "Mason: wall contact"
    } else {
        "Mason: free"
    };
    img.text(
        7,
        17,
        &format!("{}   {}   Deliveries {}", status, path, yard.deliveries),
        1,
        MUTED,
    );
    img.text(
        7,
        30,
        &format!(
            "Last edit: {} atlas cells / {} chunks    R Restart",
            yard.cells, yard.chunks
        ),
        1,
        MUTED,
    );
    img.0
}
pub(super) fn tile_position(p: [i32; 2]) -> Vec2 {
    Vec2::new((p[0] * TILE) as f32, (p[1] * TILE) as f32)
}
