#![forbid(unsafe_code)]
//! Overworld example (T-7): an LDtk map, animated tiles, Y-sorted tile layers and animated,
//! palette-remapped characters, all through `engine_render`'s sprite batcher.
//!
//! - `overworld.ldtk` (next to this file) is an LDtk-format project: an IntGrid `Terrain`
//!   layer with rule tiles (grass with flipped variants, a sand path, a pond whose water tile
//!   is animated through tileset custom data), a `Flowers` layer drawn with a half-tile layer
//!   offset, a `Tufts` layer of tall grass that is **Y-sorted** with the characters, and a
//!   `Walker` entity whose fields give the loop path, speed and follower gap.
//! - The tileset and the character sheet are drawn procedurally at startup and inserted with
//!   `AssetServer::insert` (no files besides the map JSON).
//! - The character sheet is described by Aseprite JSON (frames, tags, a pivot slice at the
//!   feet, cel user data marking footsteps) and only has right-facing art: `walk_left` plays
//!   `walk_right` mirrored through the clip fallback table. Its walk cycle advances one frame
//!   per 8 pixels walked, so feet never slide. Leader and follower share one index image and
//!   one palette strip with different rows: one batch, two colourings.
//!
//! Watch the characters walk through the tall grass on the right and left: blades in front of
//! their feet cover their legs, blades behind them do not.
//!
//! Runs natively and on `wasm32-unknown-unknown` (WebGPU, falling back to WebGL2).
//!
//! With `--camera-rig` (or `OVERWORLD_CAMERA_RIG=1`, native only) the hand-written camera follow
//! is replaced by the engine camera rig (ADR-0009): an interpolated Lock on the leader with exact
//! map bounds. The leader then stays exactly still on screen and the world scrolls in whole
//! texels. Without the flag the example renders exactly as before.

use std::sync::Arc;

use engine::camera::{BoundsTransition, CameraCommand, CameraRigConfig, StampedCommand};
use engine::glam::{UVec2, Vec2};
use engine::prelude::*;
use engine::render::{
    BloomSettings, Camera2d, CameraFollow, CameraRigComponent, CameraRigPlugin, CameraZoom,
    GRADE_LUT_DEFAULT_SIZE, GradeSettings, LookSettings, RenderFrameStats, RenderPlugin,
    ShadowCaster, ShadowSettings, Sprite, SpritePalette, VignetteSettings, WindSettings,
    grade_lut_from_fn, meadow_day_rgb,
};
use engine::sprite::{
    AnimationEventKind, AnimationPlayer, AnimationSet, AnimationTiming, ClipFallbackTable,
    SpriteAnimationEvent, SpriteAnimationPlugin,
};
use engine::tilemap::{
    FieldValue, LdtkProject, TileLayerSettings, Tilemap, TilemapConfig, TilemapExtractStats,
    TilemapPlugin,
};

/// The 640x360 art frame with 32 px tiles (x3 at 1080p, x4 at 1440p, x6 at 4K).
const INTERNAL: UVec2 = UVec2::new(640, 360);
const TILE: u32 = 32;
const LDTK: &str = include_str!("overworld.ldtk");

/// Character frames: 24x32, three directions of four walk frames.
const FRAME: UVec2 = UVec2::new(24, 32);
const DIRECTIONS: [&str; 3] = ["down", "up", "right"];
/// Where the feet touch the ground inside a frame (the pivot slice).
const FOOT: Vec2 = Vec2::new(12.0, 30.0);
/// Foot position inside a grid cell.
const CELL_FOOT: Vec2 = Vec2::new(16.0, 26.0);

// ------------------------------------------------------------------------------------------
// Procedural art
// ------------------------------------------------------------------------------------------

type Rgba = [u8; 4];

struct Canvas {
    width: u32,
    height: u32,
    rgba8: Vec<u8>,
}

impl Canvas {
    fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            rgba8: vec![0; (width * height * 4) as usize],
        }
    }

    fn set(&mut self, x: i32, y: i32, c: Rgba) {
        if x >= 0 && y >= 0 && (x as u32) < self.width && (y as u32) < self.height {
            let i = ((y as u32 * self.width + x as u32) * 4) as usize;
            self.rgba8[i..i + 4].copy_from_slice(&c);
        }
    }

    fn get(&self, x: i32, y: i32) -> Rgba {
        if x >= 0 && y >= 0 && (x as u32) < self.width && (y as u32) < self.height {
            let i = ((y as u32 * self.width + x as u32) * 4) as usize;
            [
                self.rgba8[i],
                self.rgba8[i + 1],
                self.rgba8[i + 2],
                self.rgba8[i + 3],
            ]
        } else {
            [0; 4]
        }
    }

    fn into_image(self) -> ImageAsset {
        ImageAsset {
            width: self.width,
            height: self.height,
            rgba8: self.rgba8,
        }
    }
}

fn hash(x: i32, y: i32, salt: u32) -> u32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77) ^ salt;
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 13;
    h
}

const GRASS: Rgba = [76, 148, 72, 255];
const GRASS_DARK: Rgba = [58, 120, 60, 255];
const GRASS_LIGHT: Rgba = [112, 182, 86, 255];
const BLADE_DARK: Rgba = [36, 92, 52, 255];

/// 8x2 tiles of 32 px: grass A, grass B, sand path, flowers, tall-grass tuft; row 2 holds the
/// four water animation frames (ids 8..=11).
fn tileset_image() -> ImageAsset {
    let mut c = Canvas::new(8 * TILE, 2 * TILE);
    let t = TILE as i32;
    let tile_origin = |id: i32| ((id % 8) * t, (id / 8) * t);

    // 0 and 1: grass with speckles (B adds light clumps).
    for id in 0..2 {
        let (ox, oy) = tile_origin(id);
        for y in 0..t {
            for x in 0..t {
                let h = hash(x, y, id as u32 + 1) % 23;
                let col = match h {
                    0 | 1 => GRASS_DARK,
                    2 if id == 1 => GRASS_LIGHT,
                    _ => GRASS,
                };
                c.set(ox + x, oy + y, col);
            }
        }
        if id == 1 {
            for (cx, cy) in [(8, 10), (22, 20), (14, 26)] {
                for (dx, dy) in [(0, 0), (1, 0), (0, -1), (-1, 0)] {
                    c.set(ox + cx + dx, oy + cy + dy, GRASS_LIGHT);
                }
            }
        }
    }

    // 2: sand path with pebbles.
    let (ox, oy) = tile_origin(2);
    for y in 0..t {
        for x in 0..t {
            let h = hash(x, y, 7) % 31;
            let col = match h {
                0 => [168, 140, 96, 255],
                1 => [236, 214, 160, 255],
                _ => [214, 186, 128, 255],
            };
            c.set(ox + x, oy + y, col);
        }
    }

    // 3: three small flowers on a transparent tile (drawn with a half-tile layer offset).
    let (ox, oy) = tile_origin(3);
    for (cx, cy, petal) in [
        (9, 12, [250, 250, 245, 255]),
        (21, 9, [250, 214, 80, 255]),
        (15, 22, [236, 120, 150, 255]),
    ] {
        for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            c.set(ox + cx + dx, oy + cy + dy, petal);
        }
        c.set(ox + cx, oy + cy, [240, 170, 40, 255]);
        c.set(ox + cx, oy + cy + 2, BLADE_DARK);
    }

    // 4: tall-grass tuft: blades rising from the bottom edge, transparent above them.
    let (ox, oy) = tile_origin(4);
    for blade in 0..9 {
        let base_x = 2 + blade * 3 + (hash(blade, 0, 3) % 2) as i32;
        let height = 14 + (hash(blade, 1, 3) % 9) as i32;
        let lean = (hash(blade, 2, 3) % 3) as i32 - 1;
        for i in 0..height {
            let y = t - 1 - i;
            let x = base_x + (lean * i) / 6;
            let col = if i > height - 4 { GRASS_LIGHT } else { GRASS };
            c.set(ox + x, oy + y, col);
            c.set(
                ox + x + 1,
                oy + y,
                if i % 3 == 0 { GRASS_DARK } else { col },
            );
        }
    }
    outline(&mut c, ox, oy, BLADE_DARK);

    // 8..=11: water, a diagonal wave pattern moving one quarter-tile per frame.
    for frame in 0..4 {
        let (ox, oy) = tile_origin(8 + frame);
        for y in 0..t {
            for x in 0..t {
                let wave = (x + 2 * y + frame * 8).rem_euclid(t);
                let col = match wave {
                    0..=2 => [120, 176, 236, 255],
                    3..=5 => [84, 140, 216, 255],
                    _ => [56, 108, 196, 255],
                };
                c.set(ox + x, oy + y, col);
            }
        }
        let (sx, sy) = (
            (hash(frame, 9, 5) % 28) as i32 + 2,
            (hash(frame, 8, 5) % 28) as i32 + 2,
        );
        c.set(ox + sx, oy + sy, [236, 248, 255, 255]);
    }
    c.into_image()
}

/// Adds a 1 px outline around the opaque pixels of the 32 px tile at `(ox, oy)`.
fn outline(c: &mut Canvas, ox: i32, oy: i32, color: Rgba) {
    let t = TILE as i32;
    let mut edge = Vec::new();
    for y in 0..t {
        for x in 0..t {
            if c.get(ox + x, oy + y)[3] != 0 {
                continue;
            }
            let touches = [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|(dx, dy)| {
                let (nx, ny) = (x + dx, y + dy);
                (0..t).contains(&nx) && (0..t).contains(&ny) && c.get(ox + nx, oy + ny)[3] != 0
            });
            if touches {
                edge.push((ox + x, oy + y));
            }
        }
    }
    for (x, y) in edge {
        c.set(x, y, color);
    }
}

// Palette slots of the character sheet (the index image stores the slot in its red channel).
const S_OUTLINE: u8 = 1;
const S_SKIN: u8 = 2;
const S_SHIRT: u8 = 3;
const S_SHIRT_SHADE: u8 = 4;
const S_PANTS: u8 = 5;
const S_HAIR: u8 = 6;
const S_EYE: u8 = 7;
const S_SHOES: u8 = 8;

/// Two palettes of nine slots: row 0 for the leader, row 1 for the follower. Slot 0 has zero
/// alpha (the per-slot alpha makes the background transparent).
fn character_palette() -> PaletteAsset {
    let rows: [[Rgba; 9]; 2] = [
        [
            [0, 0, 0, 0],
            [34, 28, 42, 255],
            [240, 196, 160, 255],
            [204, 66, 58, 255],
            [150, 42, 42, 255],
            [58, 64, 98, 255],
            [92, 58, 34, 255],
            [250, 250, 250, 255],
            [70, 50, 40, 255],
        ],
        [
            [0, 0, 0, 0],
            [34, 28, 42, 255],
            [222, 172, 132, 255],
            [66, 116, 204, 255],
            [42, 74, 150, 255],
            [96, 74, 52, 255],
            [232, 200, 96, 255],
            [250, 250, 250, 255],
            [44, 40, 52, 255],
        ],
    ];
    PaletteAsset {
        colors_per_row: 9,
        row_count: 2,
        rgba8: rows.iter().flatten().flatten().copied().collect(),
    }
}

/// One 24x32 frame of slots for `direction` (0 down, 1 up, 2 right) and walk `step` (0..4).
fn character_frame(direction: usize, step: usize) -> Vec<u8> {
    let (w, h) = (FRAME.x as i32, FRAME.y as i32);
    let mut px = vec![0u8; (w * h) as usize];
    let mut set = |x: i32, y: i32, s: u8| {
        if (0..w).contains(&x) && (0..h).contains(&y) {
            px[(y * w + x) as usize] = s;
        }
    };
    // Steps 1 and 3 put one foot forward and bob the body up by a pixel.
    let bob = if step % 2 == 1 { -1 } else { 0 };
    let swing = match step {
        1 => 1,
        3 => -1,
        _ => 0,
    };
    let side = direction == 2;

    // Legs and shoes.
    if side {
        for (leg, dx) in [(0, swing * 2), (1, -swing * 2)] {
            let x0 = 10 + dx + leg;
            for y in 23..29 {
                set(x0, y, S_PANTS);
                set(x0 + 1, y, S_PANTS);
                set(x0 + 2, y, S_PANTS);
            }
            for x in x0..x0 + 4 {
                set(x, 29, S_SHOES);
            }
        }
    } else {
        for (x0, lift) in [(8, swing.max(0)), (13, (-swing).max(0))] {
            for y in 23..29 - lift {
                for x in x0..x0 + 3 {
                    set(x, y, S_PANTS);
                }
            }
            for x in x0..x0 + 3 {
                set(x, 29 - lift, S_SHOES);
            }
        }
    }

    // Body.
    let (bx0, bx1) = if side { (9, 15) } else { (7, 17) };
    for y in 15 + bob..24 + bob {
        for x in bx0..bx1 {
            let shade = x == bx1 - 1 || y == 23 + bob;
            set(x, y, if shade { S_SHIRT_SHADE } else { S_SHIRT });
        }
    }
    // Arms swing against the legs.
    if side {
        for y in 16 + bob..22 + bob {
            set(11 - swing, y, S_SHIRT_SHADE);
            set(12 - swing, y, S_SHIRT_SHADE);
        }
        set(11 - swing, 22 + bob, S_SKIN);
        set(12 - swing, 22 + bob, S_SKIN);
    } else {
        for (x, dy) in [(5, -swing), (6, -swing), (17, swing), (18, swing)] {
            for y in 16 + bob + dy..21 + bob + dy {
                set(x, y, S_SHIRT);
            }
            set(x, 21 + bob + dy, S_SKIN);
        }
    }

    // Head: a 13x12 rounded block with hair and eyes.
    for y in 3 + bob..15 + bob {
        for x in 6..19 {
            let (dx, dy) = (x as f32 - 12.0, (y - bob) as f32 - 9.0);
            if (dx / 6.5).powi(2) + (dy / 6.2).powi(2) > 1.0 {
                continue;
            }
            let hy = y - bob;
            let hair = match direction {
                0 => hy < 7 || (hy < 10 && !(8..=16).contains(&x)),
                1 => hy < 13,
                _ => hy < 7 || x < 10,
            };
            set(x, y, if hair { S_HAIR } else { S_SKIN });
        }
    }
    match direction {
        0 => {
            set(9, 10 + bob, S_OUTLINE);
            set(15, 10 + bob, S_OUTLINE);
            set(9, 9 + bob, S_EYE);
            set(15, 9 + bob, S_EYE);
        }
        2 => {
            set(16, 10 + bob, S_OUTLINE);
            set(16, 9 + bob, S_EYE);
        }
        _ => {}
    }

    // Outline every opaque pixel's empty 4-neighbours.
    let snapshot = px.clone();
    let opaque = |x: i32, y: i32| {
        (0..w).contains(&x) && (0..h).contains(&y) && snapshot[(y * w + x) as usize] != 0
    };
    for y in 0..h {
        for x in 0..w {
            if !opaque(x, y)
                && [(1, 0), (-1, 0), (0, 1), (0, -1)]
                    .iter()
                    .any(|(dx, dy)| opaque(x + dx, y + dy))
            {
                px[(y * w + x) as usize] = S_OUTLINE;
            }
        }
    }
    px
}

/// The character atlas as an index image (slot in the red channel), 12 frames in a row.
fn character_index_image() -> ImageAsset {
    let frames = DIRECTIONS.len() * 4;
    let width = FRAME.x * frames as u32;
    let mut c = Canvas::new(width, FRAME.y);
    for d in 0..DIRECTIONS.len() {
        for step in 0..4 {
            let slots = character_frame(d, step);
            let x0 = ((d * 4 + step) as u32 * FRAME.x) as i32;
            for y in 0..FRAME.y as i32 {
                for x in 0..FRAME.x as i32 {
                    let s = slots[(y * FRAME.x as i32 + x) as usize];
                    c.set(x0 + x, y, [s, 0, 0, 255]);
                }
            }
        }
    }
    c.into_image()
}

/// Aseprite "Array" JSON for the character atlas: 12 frames of 120 ms, one tag per direction,
/// a `pivot` slice at the feet and footstep cel data on the passing frames.
fn character_aseprite_json() -> String {
    let frames: Vec<String> = (0..DIRECTIONS.len() * 4)
        .map(|i| {
            format!(
                r#"{{ "filename": "walker {i}.aseprite", "frame": {{ "x": {x}, "y": 0, "w": {w}, "h": {h} }},
                   "rotated": false, "trimmed": false,
                   "spriteSourceSize": {{ "x": 0, "y": 0, "w": {w}, "h": {h} }},
                   "sourceSize": {{ "w": {w}, "h": {h} }}, "duration": 120 }}"#,
                x = i as u32 * FRAME.x,
                w = FRAME.x,
                h = FRAME.y,
            )
        })
        .collect();
    let tags: Vec<String> = DIRECTIONS
        .iter()
        .enumerate()
        .map(|(d, name)| {
            format!(
                r#"{{ "name": "walk_{name}", "from": {}, "to": {}, "direction": "forward" }}"#,
                d * 4,
                d * 4 + 3
            )
        })
        .collect();
    let steps: Vec<String> = (0..DIRECTIONS.len() * 4)
        .filter(|i| i % 2 == 1)
        .map(|i| format!(r#"{{ "frame": {i}, "data": "footstep" }}"#))
        .collect();
    format!(
        r#"{{ "frames": [ {frames} ],
             "meta": {{ "app": "procedural", "image": "walker.png", "format": "I8",
               "size": {{ "w": {aw}, "h": {ah} }},
               "frameTags": [ {tags} ],
               "layers": [ {{ "name": "body" }}, {{ "name": "events", "cels": [ {steps} ] }} ],
               "slices": [ {{ "name": "pivot", "keys": [
                 {{ "frame": 0, "bounds": {{ "x": 8, "y": 28, "w": 8, "h": 3 }},
                    "pivot": {{ "x": {px}, "y": {py} }} }} ] }} ] }} }}"#,
        frames = frames.join(","),
        tags = tags.join(","),
        steps = steps.join(","),
        aw = FRAME.x * 12,
        ah = FRAME.y,
        px = FOOT.x as i32 - 8,
        py = FOOT.y as i32 - 28,
    )
}

// ------------------------------------------------------------------------------------------
// Simulation
// ------------------------------------------------------------------------------------------

/// Walks a closed loop of grid corners at constant speed, `lag` pixels behind the leader.
struct Walker {
    corners: Vec<Vec2>,
    distance: f32,
    speed: f32,
    lag: f32,
}

impl Walker {
    fn perimeter(&self) -> f32 {
        (0..self.corners.len())
            .map(|i| self.corners[i].distance(self.corners[(i + 1) % self.corners.len()]))
            .sum()
    }

    /// Position and heading at `distance - lag` along the loop.
    fn sample(&self) -> (Vec2, Vec2) {
        let total = self.perimeter().max(1.0);
        let mut d = (self.distance - self.lag).rem_euclid(total);
        for i in 0..self.corners.len() {
            let (a, b) = (self.corners[i], self.corners[(i + 1) % self.corners.len()]);
            let len = a.distance(b);
            if d <= len && len > 0.0 {
                let dir = (b - a) / len;
                return (a + dir * d, dir);
            }
            d -= len;
        }
        (self.corners[0], Vec2::X)
    }
}

/// Marks the walker the camera follows.
struct Leader;

/// Counts footstep events (cel user data on the walk frames).
#[derive(Default)]
struct Footsteps {
    count: u64,
    reader: EventReader<SpriteAnimationEvent>,
}

/// Map size in pixels, for the camera clamp.
struct MapBounds(Vec2);

/// Whether the engine camera rig drives the camera (`--camera-rig`).
struct UseCameraRig(bool);

/// `--camera-rig` on the command line or `OVERWORLD_CAMERA_RIG` = `1`/`true` (native only).
fn camera_rig_requested() -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::env::args().skip(1).any(|a| a == "--camera-rig")
            || std::env::var("OVERWORLD_CAMERA_RIG")
                .is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
    }
    #[cfg(target_arch = "wasm32")]
    {
        false
    }
}

fn clip_for(heading: Vec2) -> &'static str {
    if heading.x.abs() >= heading.y.abs() {
        if heading.x >= 0.0 {
            "walk_right"
        } else {
            // Missing from the sheet: the fallback table plays walk_right mirrored.
            "walk_left"
        }
    } else if heading.y > 0.0 {
        "walk_down"
    } else {
        "walk_up"
    }
}

fn setup(world: &mut World, res: &mut Resources) {
    let use_rig = res.get::<UseCameraRig>().is_some_and(|u| u.0);
    let project = match LdtkProject::from_json(LDTK, "") {
        Ok(p) => Arc::new(p),
        Err(e) => {
            log::error!("overworld: {e}");
            return;
        }
    };
    let Some(server) = res.get_mut::<AssetServer>() else {
        log::error!("overworld: AssetServer missing (add AssetPlugin)");
        return;
    };

    // Tilemap: ground and flowers flat under everything, tufts Y-sorted with the actors.
    let tiles = server.insert(tileset_image());
    let config = TilemapConfig::default().with_layer("Tufts", TileLayerSettings::y_sorted(0.0));
    let tileset_uid = project.tileset_named("Overworld").map_or(1, |t| t.uid);
    let tilemap = Tilemap::new(Arc::clone(&project), config).with_tileset_image(tileset_uid, tiles);
    log::info!(
        "overworld: {} tile layers in {} chunks, {} animated tile(s)",
        tilemap.layers().len(),
        tilemap.chunk_count(),
        tilemap.animation_count()
    );
    world.spawn((tilemap,));

    // Character sheet: an index image + palette strip, clips from Aseprite JSON.
    let index_image = server.insert(character_index_image());
    let palette = server.insert(character_palette());
    let fallbacks =
        ClipFallbackTable::from_json(r#"{"walk_left": {"clip": "walk_right", "flip_x": true}}"#)
            .unwrap_or_default();
    let set = match AnimationSet::from_aseprite(&character_aseprite_json(), index_image.clone()) {
        Ok(set) => server.insert(set.with_fallbacks(fallbacks)),
        Err(e) => {
            log::error!("overworld: character sheet: {e}");
            return;
        }
    };

    // The Walker entity's fields drive the loop.
    let Some((level, walker)) = project.entities_named("Walker").next() else {
        log::error!("overworld: no Walker entity in the map");
        return;
    };
    let corners: Vec<Vec2> = walker
        .field("path")
        .and_then(FieldValue::as_array)
        .unwrap_or_default()
        .iter()
        .filter_map(FieldValue::as_point)
        .map(|cell| level.world_position.as_vec2() + (cell * TILE as i32).as_vec2() + CELL_FOOT)
        .collect();
    let speed = walker
        .field("speed")
        .and_then(FieldValue::as_float)
        .unwrap_or(64.0) as f32;
    let gap = walker
        .field("follower_gap")
        .and_then(FieldValue::as_int)
        .unwrap_or(40) as f32;
    if corners.len() < 2 {
        log::error!("overworld: the Walker path needs at least two points");
        return;
    }

    for (row, lag) in [(0, 0.0), (1, gap)] {
        let walker = Walker {
            corners: corners.clone(),
            distance: 0.0,
            speed,
            lag,
        };
        let (position, heading) = walker.sample();
        let transform = Transform::from_xy(position.x, position.y);
        let entity = world.spawn((
            Sprite::new(index_image.clone()).with_palette(SpritePalette::new(palette.clone(), row)),
            AnimationPlayer::new(set.clone())
                .with_clip(clip_for(heading))
                .with_timing(AnimationTiming::Distance {
                    pixels_per_frame: 8.0,
                }),
            transform,
            PreviousTransform(transform),
            RenderLayer::ACTORS,
            YSort::default(),
            ShadowCaster::new(0.32).with_contact_width(16.0),
            walker,
        ));
        if row == 0 {
            let _ = world.insert_one(entity, Leader);
            if use_rig {
                let _ = world.insert_one(entity, CameraFollow::default());
            }
        }
    }

    let map_size = project
        .level("Meadow")
        .map_or(Vec2::new(704.0, 416.0), |l| l.size.as_vec2());
    res.insert(MapBounds(map_size));
    res.insert(Footsteps::default());
    let grade_lut = res
        .get_mut::<AssetServer>()
        .map(|a| a.insert(grade_lut_from_fn(GRADE_LUT_DEFAULT_SIZE, meadow_day_rgb)));
    res.insert(LookSettings {
        shadows: ShadowSettings {
            enabled: true,
            ..Default::default()
        },
        grade: GradeSettings {
            enabled: grade_lut.is_some(),
            lut: grade_lut,
            ..Default::default()
        },
        wind: WindSettings {
            enabled: true,
            ..Default::default()
        },
        bloom: BloomSettings {
            enabled: true,
            threshold: 227.5 / 255.0,
            intensity: 0.35,
            ..Default::default()
        },
        vignette: VignetteSettings {
            enabled: true,
            color: Color::from_rgba8(16, 22, 34, 255),
            edge_opacity: 42.0 / 255.0,
            width: 40.0,
        },
        ..Default::default()
    });
    if use_rig {
        let mut rig = CameraRigComponent::new(CameraRigConfig::interpolated_lock());
        rig.0.command(StampedCommand::now(CameraCommand::SetBounds {
            rect: Some((Vec2::ZERO, map_size)),
            transition: BoundsTransition::Cut,
        }));
        rig.0.command(StampedCommand::now(CameraCommand::Cut {
            focus: corners[0].extend(0.0),
        }));
        world.spawn((Camera2d::new(corners[0]), rig, CameraZoom::default()));
    } else {
        world.spawn((Camera2d::new(corners[0]),));
    }
}

/// `FixedUpdate`: moves the walkers along the loop and picks the clip for their heading.
fn walk(world: &mut World, res: &mut Resources) {
    let dt = res.get::<Time>().map_or(1.0 / 60.0, Time::fixed_delta_secs);
    for (walker, transform, player) in
        world.query_mut::<(&mut Walker, &mut Transform, &mut AnimationPlayer)>()
    {
        walker.distance += walker.speed * dt;
        let (position, heading) = walker.sample();
        transform.position.x = position.x;
        transform.position.y = position.y;
        player.play(clip_for(heading));
    }
}

/// `Update`: the camera follows the leader's interpolated position, clamped to the map (unless
/// the camera rig drives it), and footsteps are counted.
fn follow_camera(world: &mut World, res: &mut Resources) {
    let alpha = res.get::<Time>().map_or(1.0, Time::fixed_alpha);
    let Some(MapBounds(map)) = res.get::<MapBounds>() else {
        return;
    };
    let map = *map;
    if !res.get::<UseCameraRig>().is_some_and(|u| u.0) {
        let mut target = None;
        for (_, t, prev) in world
            .query::<(&Leader, &Transform, &PreviousTransform)>()
            .iter()
        {
            target = Some(Transform::interpolate(&prev.0, t, alpha).xy());
        }
        let Some(target) = target else {
            return;
        };
        let half = INTERNAL.as_vec2() * 0.5;
        let clamped = target.clamp(half, (map - half).max(half));
        for camera in world.query_mut::<&mut Camera2d>() {
            camera.position = clamped;
        }
    }

    if let Some(mut steps) = res.remove::<Footsteps>() {
        if let Some(events) = res.events::<SpriteAnimationEvent>() {
            steps.count += steps
                .reader
                .read(events)
                .filter(|e| {
                    matches!(&e.event.kind, AnimationEventKind::FrameEntered { events, .. }
                        if events.iter().any(|s| s == "footstep"))
                })
                .count() as u64;
        }
        res.insert(steps);
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn parse_capture_path() -> Option<String> {
    let mut capture = std::env::var("OVERWORLD_CAPTURE")
        .ok()
        .filter(|s| !s.trim().is_empty());
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--capture"
            && let Some(p) = args.next()
        {
            capture = Some(p);
        }
    }
    capture
}

#[cfg(not(target_arch = "wasm32"))]
fn bmp(size: UVec2, rgba: &[u8]) -> Vec<u8> {
    let row = (size.x * 3).div_ceil(4) * 4;
    let data = row * size.y;
    let mut out = Vec::with_capacity(54 + data as usize);
    out.extend_from_slice(b"BM");
    for v in [54 + data, 0, 54, 40] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&(size.x as i32).to_le_bytes());
    out.extend_from_slice(&(size.y as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    for v in [0u32, data, 2835, 2835, 0, 0] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for y in (0..size.y).rev() {
        let start = out.len();
        for x in 0..size.x {
            let i = ((y * size.x + x) * 4) as usize;
            out.extend_from_slice(&[rgba[i + 2], rgba[i + 1], rgba[i]]);
        }
        out.resize(start + row as usize, 0);
    }
    out
}

#[cfg(not(target_arch = "wasm32"))]
fn capture_system(
    path: String,
    at_frame: u64,
) -> impl FnMut(&Resources, &Resources, &mut Resources) {
    use engine::render::{ExternalTarget, Renderer, read_texture_rgba8, wgpu};
    let mut frame = 0u64;
    move |render_world, res, render_res| {
        frame += 1;
        if frame != at_frame {
            return;
        }
        let Some(renderer) = render_res.get_mut::<Renderer>() else {
            return;
        };
        let size = res
            .get::<WindowResource>()
            .map_or(UVec2::new(1280, 720), |w| w.physical_size);
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let texture = renderer
            .gpu()
            .device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("overworld_capture"),
                size: wgpu::Extent3d {
                    width: size.x,
                    height: size.y,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
        let target = ExternalTarget {
            view: texture.create_view(&wgpu::TextureViewDescriptor::default()),
            size,
            format,
        };
        renderer.render_to_external(render_world, res, &target);
        match read_texture_rgba8(renderer.gpu(), &texture) {
            Ok(rgba) => match std::fs::write(&path, bmp(size, &rgba)) {
                Ok(()) => log::info!("overworld: saved {path}"),
                Err(e) => log::error!("overworld: cannot write {path}: {e}"),
            },
            Err(e) => log::error!("overworld: readback failed: {e}"),
        }
        std::process::exit(0);
    }
}

fn main() {
    #[cfg(not(target_arch = "wasm32"))]
    let capture_path = parse_capture_path();

    let mut app = App::new(AppConfig {
        title: "Engine T-7 — Overworld".to_owned(),
        viewport: ViewportConfig {
            internal_size: INTERNAL,
            scaling_mode: ScalingMode::Letterbox,
            clear_color: Color::from_hex("#1E2A1E").unwrap_or(Color::BLACK),
            ..ViewportConfig::default()
        },
        ..AppConfig::default()
    });

    // TilemapPlugin after RenderPlugin: the renderer's extract clears the sprite list first.
    app.add_plugin(HierarchyPlugin)
        .add_plugin(PlatformPlugin::default())
        .add_plugin(AssetPlugin::default())
        .add_plugin(RenderPlugin::default())
        .add_plugin(SpriteAnimationPlugin)
        .add_plugin(TilemapPlugin);

    let use_rig = camera_rig_requested();
    app.insert_resource(UseCameraRig(use_rig));
    app.add_system(Stage::Startup, setup);
    app.add_system(Stage::FixedUpdate, walk);
    app.add_system(Stage::Update, follow_camera);

    // Log what the renderer did every ~2 seconds.
    let mut frame: u64 = 0;
    app.add_render_system(move |render_world, res, render_res| {
        frame += 1;
        if !frame.is_multiple_of(120) {
            return;
        }
        let tiles = render_world
            .get::<TilemapExtractStats>()
            .copied()
            .unwrap_or_default();
        let steps = res.get::<Footsteps>().map_or(0, |f| f.count);
        if let Some(stats) = render_res.get::<RenderFrameStats>()
            && stats.rendered
        {
            log::info!(
                "{:?}: {}x{} at x{}, {} chunks / {} tiles extracted, {} sprites drawn in {} \
                 batches, {} draw calls, {} footsteps",
                stats.backend,
                stats.logical_size.x,
                stats.logical_size.y,
                stats.scale,
                tiles.chunks,
                tiles.tiles,
                stats.sprites.drawn,
                stats.sprites.batches,
                stats.draw_calls,
                steps,
            );
        }
    });

    #[cfg(not(target_arch = "wasm32"))]
    if let Some(path) = capture_path {
        app.add_render_system(capture_system(path, 30));
    }

    #[cfg(feature = "debug")]
    app.add_plugin(DebugPlugin);

    if use_rig {
        // Added last: its FixedPostUpdate step must run after every system that moves the leader.
        app.add_plugin(CameraRigPlugin);
        log::info!("overworld: engine camera rig (interpolated Lock, exact bounds)");
    }

    app.run();
}
