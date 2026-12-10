//! Pixel-art map and compact inspection of the exact frame returned to the headless client.
use super::{HEIGHT, LEFT, PANEL_X, TOP, WIDTH, pixel_glyphs::GLYPHS};
use engine::ai::{
    Fact, InspectorFrame,
    town::{COURIER, GUARD, MAP, RESIDENT, TILE_SIZE, TownDay},
};
use engine::prelude::ImageAsset;

type Ink = [u8; 3];
const NIGHT: Ink = [30, 41, 45];
const PANEL: Ink = [38, 51, 54];
const LINE: Ink = [72, 91, 87];
const PALE: Ink = [235, 229, 204];
const MUTED: Ink = [160, 179, 163];
const AMBER: Ink = [241, 175, 98];
const TEAL: Ink = [113, 204, 184];
const RED: Ink = [225, 127, 104];

#[derive(Clone)]
pub(super) struct Sheet(ImageAsset);
impl Sheet {
    fn blank() -> Self {
        Self(ImageAsset {
            width: WIDTH as u32,
            height: HEIGHT as u32,
            rgba8: [NIGHT[0], NIGHT[1], NIGHT[2], 255].repeat((WIDTH * HEIGHT) as usize),
        })
    }
    fn dot(&mut self, x: i32, y: i32, ink: Ink) {
        if !(0..WIDTH).contains(&x) || !(0..HEIGHT).contains(&y) {
            return;
        }
        let off = ((y * WIDTH + x) * 4) as usize;
        self.0.rgba8[off..off + 3].copy_from_slice(&ink);
    }
    fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, ink: Ink) {
        for yy in y..y + h {
            for xx in x..x + w {
                self.dot(xx, yy, ink);
            }
        }
    }
    fn text(&mut self, mut x: i32, y: i32, text: &str, scale: i32, ink: Ink) {
        for b in text.bytes() {
            if (b'!'..=b'~').contains(&b) {
                for (row, mask) in GLYPHS[(b - b'!') as usize].iter().enumerate() {
                    for col in 0..5 {
                        if mask & (16 >> col) != 0 {
                            self.rect(x + col * scale, y + row as i32 * scale, scale, scale, ink);
                        }
                    }
                }
            }
            x += 6 * scale;
        }
    }
}

fn roof(img: &mut Sheet, x: i32, y: i32, w: i32, h: i32, label: &str, market: bool) {
    let roof = if market {
        [168, 80, 65]
    } else {
        [106, 105, 102]
    };
    let light = if market {
        [226, 195, 150]
    } else {
        [143, 137, 121]
    };
    img.rect(x + 3, y + 3, w - 2, h - 1, [68, 80, 65]);
    img.rect(x + 2, y + 3, w - 5, h - 5, [168, 145, 108]);
    for xx in (x + 4..x + w - 4).step_by(12) {
        img.rect(xx, y + h - 19, 2, 16, [103, 80, 61]);
    }
    img.rect(x + 1, y + 1, w - 2, h / 2, roof);
    for py in 0..h / 2 - 2 {
        for px in 1..w - 1 {
            if (market && (px / 7) % 2 == 1)
                || (!market && (py % 6 == 0 || (px + 4 * (py / 6)) % 10 == 0))
            {
                img.dot(x + px, y + 1 + py, light);
            }
        }
    }
    img.rect(x + 1, y + h / 2, w - 2, 2, [83, 70, 62]);
    let label_width = label.len() as i32 * 6 + 4;
    let label_x = x + (w - label_width) / 2;
    img.rect(label_x, y + h - 16, label_width, 12, NIGHT);
    img.text(label_x + 2, y + h - 15, label, 1, PALE);
}

pub(super) fn backdrop() -> Sheet {
    let mut img = Sheet::blank();
    img.text(LEFT, 5, "Bracken Square", 2, PALE);
    let map = MAP.lines().map(str::as_bytes).collect::<Vec<_>>();
    for (row, tiles) in map.iter().enumerate() {
        for (col, tile) in tiles.iter().enumerate() {
            let (x, y) = (
                LEFT + (col as i32) * TILE_SIZE,
                TOP + (row as i32) * TILE_SIZE,
            );
            for dy in 0..16 {
                for dx in 0..16 {
                    let noise = (x + dx) * 127 + (y + dy) * 187 + dx * dy * 37;
                    let ink = match tile {
                        b'=' if noise % 19 == 0 => [176, 156, 120],
                        b'=' if noise % 53 == 0 => [223, 203, 158],
                        b'=' => [199, 181, 141],
                        _ if noise % 17 == 0 => [112, 141, 102],
                        _ if noise % 31 == 0 => [165, 180, 128],
                        _ => [137, 161, 112],
                    };
                    img.dot(x + dx, y + dy, ink);
                }
            }
            // The engine collision/occlusion query uses these same hedge cells.
            if *tile == b'W' {
                img.rect(x + 1, y + 2, 15, 14, [66, 89, 68]);
                img.rect(x, y + 1, 14, 12, [81, 110, 79]);
                for off in [1, 5, 10] {
                    img.rect(x + off, y + (off * 5 % 10) + 2, 3, 2, [119, 146, 102]);
                }
            }
        }
    }
    roof(&mut img, LEFT + 16, TOP + 16, 48, 48, "Home", false);
    roof(&mut img, LEFT + 240, TOP + 16, 48, 48, "Market", true);
    roof(&mut img, LEFT + 48, TOP + 144, 48, 32, "Shelter", false);
    let footer = TOP + 12 * 16 + 9;
    for (x, name, color) in [
        (LEFT, "Guard", TEAL),
        (LEFT + 72, "Resident", AMBER),
        (LEFT + 164, "Courier", RED),
    ] {
        img.rect(x, footer + 3, 5, 5, color);
        img.text(x + 10, footer, name, 1, PALE);
    }
    img.text(
        LEFT,
        footer + 20,
        "Click an NPC or press Tab to inspect",
        1,
        MUTED,
    );
    img.text(
        LEFT,
        footer + 35,
        "Space Pause    . Step    R Restart",
        1,
        MUTED,
    );
    img.rect(PANEL_X, 0, WIDTH - PANEL_X, HEIGHT, PANEL);
    img.rect(PANEL_X, 0, 1, HEIGHT, LINE);
    img
}

fn person(img: &mut Sheet, x: i32, y: i32, id: u64, selected: bool) {
    let shirt = match id {
        GUARD => TEAL,
        RESIDENT => AMBER,
        _ => RED,
    };
    if selected {
        for side in [-1, 1] {
            for offset in 0..4 {
                img.dot(x + (8 - offset) * side, y - 14, PALE);
                img.dot(x + 8 * side, y - 14 + offset, PALE);
                img.dot(x + (8 - offset) * side, y + 3, PALE);
                img.dot(x + 8 * side, y + 3 - offset, PALE);
            }
        }
    }
    img.rect(x - 4, y, 9, 2, [94, 100, 79]);
    img.rect(x - 3, y - 3, 2, 4, NIGHT);
    img.rect(x + 1, y - 3, 2, 4, NIGHT);
    img.rect(x - 4, y - 7, 8, 5, shirt);
    img.rect(x - 2, y - 11, 5, 5, [230, 174, 128]);
    img.rect(x - 3, y - 12, 6, 2, NIGHT);
    img.dot(x + 2, y - 9, NIGHT);
    match id {
        GUARD => {
            img.rect(x - 4, y - 13, 8, 2, TEAL);
            img.rect(x - 1, y - 14, 3, 2, PALE);
        }
        RESIDENT => {
            img.rect(x - 3, y - 12, 2, 5, [101, 68, 59]);
            img.dot(x - 3, y - 12, AMBER);
        }
        _ => {
            img.rect(x - 4, y - 5, 4, 3, [127, 86, 61]);
        }
    }
}

fn value(f: &Fact) -> String {
    match f {
        Fact::Flag(v) => v.to_string(),
        Fact::Number(v) => v.to_string(),
        Fact::Text(s) => s.clone(),
        Fact::Point(p) => format!("{},{}", p.0[0], p.0[1]),
    }
}

fn panel(img: &mut Sheet, frame: &InspectorFrame) {
    let x = PANEL_X + 10;
    let title = if frame.entity == GUARD {
        "Guard"
    } else {
        "Resident"
    };
    let accent = if frame.entity == GUARD { TEAL } else { AMBER };
    img.text(x, 6, "NPC INSPECTOR", 1, MUTED);
    img.text(x, 20, title, 2, accent);
    let current = frame.recent.last().expect("one observed tick");
    img.text(
        x,
        45,
        &format!("{} / {:?}", current.node, current.status),
        1,
        PALE,
    );
    img.text(
        x,
        57,
        &format!(
            "Action  {}",
            current.last_action.as_deref().unwrap_or("none")
        ),
        1,
        PALE,
    );
    let heading = |img: &mut Sheet, y, text| {
        img.rect(x, y - 5, WIDTH - x - 9, 1, LINE);
        img.text(x, y, text, 1, MUTED);
    };
    heading(img, 78, "UTILITY");
    if current.scores.is_empty() {
        img.text(x, 91, "Selector follows first match", 1, PALE);
    } else {
        let max = current
            .scores
            .iter()
            .map(|s| s.score.max(1))
            .max()
            .unwrap_or(1);
        for (i, s) in current.scores.iter().enumerate() {
            let y = 91 + i as i32 * 10;
            img.text(x, y, &s.child, 1, PALE);
            img.rect(x + 58, y + 3, 58, 3, LINE);
            img.rect(
                x + 58,
                y + 3,
                ((i64::from(s.score.max(0)) * 58) / i64::from(max)) as i32,
                3,
                accent,
            );
            img.text(x + 124, y, &s.score.to_string(), 1, PALE);
        }
    }
    heading(img, 132, "PERCEPTION");
    let p = &frame.perception;
    img.text(
        x,
        145,
        if p.visible {
            "Courier in sight"
        } else {
            "Courier out of sight"
        },
        1,
        PALE,
    );
    let seen = p.last_seen.as_ref().map_or_else(
        || "No sighting in memory".into(),
        |o| format!("Seen {},{} at tick {}", o.pixel.0[0], o.pixel.0[1], o.tick),
    );
    img.text(x, 157, &seen, 1, PALE);
    heading(img, 180, "BLACKBOARD");
    for (i, (key, fact)) in frame.blackboard.iter().enumerate() {
        let y = 194 + i as i32 * 10;
        img.text(x, y, key, 1, MUTED);
        img.text(x + 84, y, &value(fact), 1, PALE);
    }
}

pub(super) fn frame(base: &Sheet, town: &TownDay, selected: u64, paused: bool) -> ImageAsset {
    let mut img = base.clone();
    let minute = town.minute();
    img.text(
        LEFT,
        27,
        &format!(
            "{:02}:{:02}   {}   {} {}",
            minute / 60,
            minute % 60,
            if town.raining() { "Rain" } else { "Clear" },
            if paused { "Paused at tick" } else { "Tick" },
            town.tick()
        ),
        1,
        MUTED,
    );
    if town.raining() {
        for i in 0..40 {
            let phase = (town.tick() % 192) as i32;
            let x = LEFT + (i * 67 - phase / 3).rem_euclid(302);
            let y = TOP + (i * 73 + phase * 3).rem_euclid(189);
            img.dot(x, y, [186, 207, 199]);
            img.dot(x - 1, y + 2, [186, 207, 199]);
        }
    }
    for id in [COURIER, GUARD, RESIDENT] {
        let p = town.pixel(id).unwrap();
        person(&mut img, LEFT + p.0[0], TOP + p.0[1], id, id == selected);
    }
    if let Some(data) = town.inspect(selected) {
        panel(&mut img, &data);
    }
    img.0
}
