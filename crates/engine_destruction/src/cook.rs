//! Cook-time pre-fracture: a recipe turns an authored shape into a [`StructureDef`] of pieces,
//! bonds and ground anchors.
//!
//! Cooking is deterministic. The same recipe gives the same pieces, IDs and bonds, and so the
//! same content hash, on every target. IDs are assigned in a fixed order: anchors first, then
//! pieces bottom to top, then along the width and the depth. Recipes are data an agent or
//! creator can diff. They describe structure only; meshes come with the render seam.
//!
//! Axes: `y` is up, and gravity is `[0, -9.81, 0]`. `x` runs along the width and `z` through
//! the thickness. `origin` is the centre of the base. A 2D side view uses `x` and `y`.
use crate::{
    ids::{BondId, PieceId, StructureId},
    material::MaterialPreset,
    model::{
        BondDef, Issue, MAX_BONDS, MAX_BONDS_PER_PIECE, MAX_PIECES, PieceDef, PieceShape, Role,
        StructureDef,
    },
};
use serde::{Deserialize, Serialize};

/// Standard gravity, metres per second squared.
pub const GRAVITY: f64 = 9.81;
/// Smallest piece edge a recipe may ask for, metres.
pub const MIN_PIECE_M: f64 = 0.01;
/// Largest structure edge a recipe may ask for, metres.
pub const MAX_SIZE_M: f64 = 1000.0;

/// How to cut an authored shape into pieces.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "shape", rename_all = "snake_case", deny_unknown_fields)]
pub enum Recipe {
    /// A wall of bricks in running bond on the ground. Each course is offset by half a
    /// brick, so the ends have half bricks.
    BrickWall {
        /// Width, height and thickness, metres.
        size_m: [f64; 3],
        /// Brick length and height, metres.
        brick_m: [f64; 2],
    },
    /// A box on the ground cut into a grid of pieces: slabs, panels, crates, columns.
    Grid {
        /// Width, height and depth, metres.
        size_m: [f64; 3],
        /// Cells along width, height and depth.
        cells: [u32; 3],
    },
}

/// A recipe, its material and where it stands.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CookSpec {
    pub recipe: Recipe,
    pub material: MaterialPreset,
    /// Centre of the base, metres.
    #[serde(default)]
    pub origin: [f64; 3],
}

fn refuse(path: &str, expected: impl Into<String>, got: impl Into<String>) -> Issue {
    Issue::new(
        "destruction.recipe_invalid",
        path,
        expected,
        got,
        "Change the recipe: sizes in metres, pieces at least 1 cm, within the piece and bond limits.",
    )
}

fn check_size(path: &str, v: f64) -> Result<(), Issue> {
    if v.is_finite() && (MIN_PIECE_M..=MAX_SIZE_M).contains(&v) {
        Ok(())
    } else {
        Err(refuse(
            path,
            format!("{MIN_PIECE_M}..={MAX_SIZE_M} metres"),
            v.to_string(),
        ))
    }
}

/// One piece being cooked: an axis-aligned box.
struct Cell {
    min: [f64; 3],
    max: [f64; 3],
}
impl Cell {
    fn centre(&self) -> [f64; 3] {
        [
            (self.min[0] + self.max[0]) / 2.0,
            (self.min[1] + self.max[1]) / 2.0,
            (self.min[2] + self.max[2]) / 2.0,
        ]
    }
    fn volume(&self) -> f64 {
        (self.max[0] - self.min[0]) * (self.max[1] - self.min[1]) * (self.max[2] - self.min[2])
    }
}

struct Builder {
    origin: [f64; 3],
    density: f64,
    pieces: Vec<PieceDef>,
    bonds: Vec<BondDef>,
    anchors: u32,
}
impl Builder {
    fn at(&self, p: [f64; 3]) -> [f64; 3] {
        [
            p[0] + self.origin[0],
            p[1] + self.origin[1],
            p[2] + self.origin[2],
        ]
    }
    fn bond(&mut self, a: u32, b: u32, contact: [f64; 3], normal: [f64; 3], area_m2: f64) {
        let id = u32::try_from(self.bonds.len() + 1).expect("bond count checked against MAX_BONDS");
        self.bonds.push(BondDef {
            id: BondId(id),
            a: PieceId(a),
            b: PieceId(b),
            contact: self.at(contact),
            normal,
            area_m2,
            material: 0,
        });
    }
    /// Add `cell` as a structural piece and return its ID.
    fn piece(&mut self, cell: &Cell) -> u32 {
        let id = u32::try_from(self.pieces.len()).expect("piece count checked against MAX_PIECES");
        self.pieces.push(PieceDef {
            id: PieceId(id),
            role: Role::Structural,
            material: 0,
            mass_kg: self.density * cell.volume(),
            centre_of_mass: self.at(cell.centre()),
            shape: Some(PieceShape::Box {
                half_m: [0, 1, 2].map(|a| (cell.max[a] - cell.min[a]) / 2.0),
            }),
        });
        id
    }
    /// Bond each piece in `bottom` (a piece ID and its base cell) to a ground anchor. One
    /// anchor carries at most [`MAX_BONDS_PER_PIECE`] bonds, so wide bases get several.
    fn ground(&mut self, bottom: &[(u32, [f64; 2], [f64; 2])]) {
        let per = usize::try_from(MAX_BONDS_PER_PIECE).expect("64 fits usize");
        for (k, &(piece, x, z)) in bottom.iter().enumerate() {
            let anchor = u32::try_from(k / per).expect("anchor count checked");
            let contact = [(x[0] + x[1]) / 2.0, 0.0, (z[0] + z[1]) / 2.0];
            let area = (x[1] - x[0]) * (z[1] - z[0]);
            self.bond(piece, anchor, contact, [0.0, -1.0, 0.0], area);
        }
    }
}

/// Anchors a base of `n` pieces needs.
fn anchors_for(n: u64) -> u64 {
    n.div_ceil(u64::from(MAX_BONDS_PER_PIECE)).max(1)
}

fn limits(pieces: u64, bonds: u64) -> Result<(), Issue> {
    if pieces > u64::from(MAX_PIECES) {
        return Err(refuse(
            "recipe",
            format!("at most {MAX_PIECES} pieces"),
            pieces.to_string(),
        ));
    }
    if bonds > u64::from(MAX_BONDS) {
        return Err(refuse(
            "recipe",
            format!("at most {MAX_BONDS} bonds"),
            bonds.to_string(),
        ));
    }
    Ok(())
}

/// Count of `size / step` cuts, at least 1, rounded to the nearest whole piece.
fn cuts(size: f64, step: f64) -> u64 {
    // Both are checked finite and within 0.01..=1000, so the ratio is at most 100,000.
    let n = (size / step + 0.5).floor();
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "n is finite, non-negative and at most 100,000 (sizes are checked above)"
    )]
    let n = n as u64;
    n.max(1)
}

impl CookSpec {
    /// Cook the recipe into a structure named `id`. Refuses, with a structured issue,
    /// sizes out of range and recipes over the piece or bond limits, before allocating.
    pub fn cook(&self, id: StructureId) -> Result<StructureDef, Issue> {
        if !self.origin.iter().all(|v| v.is_finite()) {
            return Err(refuse(
                "origin",
                "finite metres",
                format!("{:?}", self.origin),
            ));
        }
        let material = self.material.material();
        let mut b = Builder {
            origin: self.origin,
            density: material.density_kg_m3,
            pieces: Vec::new(),
            bonds: Vec::new(),
            anchors: 0,
        };
        match &self.recipe {
            Recipe::BrickWall { size_m, brick_m } => {
                for (i, v) in size_m.iter().enumerate() {
                    check_size(&format!("recipe.size_m[{i}]"), *v)?;
                }
                for (i, v) in brick_m.iter().enumerate() {
                    check_size(&format!("recipe.brick_m[{i}]"), *v)?;
                }
                let [w, h, t] = *size_m;
                let [bl, bh] = *brick_m;
                let courses = cuts(h, bh);
                let per_course = cuts(w, bl) + 1;
                let pieces = courses * per_course;
                // Beside each brick, plus at most two below each brick, plus the ground.
                limits(pieces + anchors_for(per_course), pieces * 3 + per_course)?;
                b.anchors = u32::try_from(anchors_for(per_course)).expect("checked by limits");
                b.place_anchors();
                // Bricks are laid exactly; the course height fills the wall.
                #[allow(clippy::cast_precision_loss, reason = "courses <= 65,536")]
                let course_h = h / courses as f64;
                let mut below: Vec<(u32, f64, f64)> = Vec::new();
                for k in 0..courses {
                    #[allow(clippy::cast_precision_loss, reason = "k < 65,536")]
                    let y0 = k as f64 * course_h;
                    let offset = if k % 2 == 1 { bl / 2.0 } else { 0.0 };
                    let mut edges = vec![-w / 2.0];
                    let mut x = -w / 2.0 + if offset > 0.0 { offset } else { bl };
                    while x < w / 2.0 - MIN_PIECE_M {
                        edges.push(x);
                        x += bl;
                    }
                    edges.push(w / 2.0);
                    let mut course = Vec::new();
                    for pair in edges.windows(2) {
                        let cell = Cell {
                            min: [pair[0], y0, -t / 2.0],
                            max: [pair[1], y0 + course_h, t / 2.0],
                        };
                        let id = b.piece(&cell);
                        if let Some(&(left, _, _)) = course.last() {
                            b.bond(
                                id,
                                left,
                                [pair[0], y0 + course_h / 2.0, 0.0],
                                [-1.0, 0.0, 0.0],
                                course_h * t,
                            );
                        }
                        course.push((id, pair[0], pair[1]));
                    }
                    if k == 0 {
                        let base: Vec<_> = course
                            .iter()
                            .map(|&(id, x0, x1)| (id, [x0, x1], [-t / 2.0, t / 2.0]))
                            .collect();
                        b.ground(&base);
                    } else {
                        for &(id, x0, x1) in &course {
                            for &(under, u0, u1) in &below {
                                let overlap = x1.min(u1) - x0.max(u0);
                                if overlap > MIN_PIECE_M / 2.0 {
                                    let cx = (x0.max(u0) + x1.min(u1)) / 2.0;
                                    b.bond(id, under, [cx, y0, 0.0], [0.0, -1.0, 0.0], overlap * t);
                                }
                            }
                        }
                    }
                    below = course;
                }
            }
            Recipe::Grid { size_m, cells } => {
                for (i, v) in size_m.iter().enumerate() {
                    check_size(&format!("recipe.size_m[{i}]"), *v)?;
                }
                if cells.contains(&0) {
                    return Err(refuse(
                        "recipe.cells",
                        "at least 1 cell on each axis",
                        format!("{cells:?}"),
                    ));
                }
                let [nx, ny, nz] = cells.map(u64::from);
                let pieces = nx * ny * nz;
                let bonds = 3 * pieces;
                limits(pieces.saturating_add(anchors_for(nx * nz)), bonds)?;
                for (i, n) in cells.iter().enumerate() {
                    let edge = size_m[i] / f64::from(*n);
                    check_size(&format!("recipe.cells[{i}]"), edge)?;
                }
                let [w, h, d] = *size_m;
                b.anchors = u32::try_from(anchors_for(nx * nz)).expect("checked by limits");
                b.place_anchors();
                let step = [
                    w / f64::from(cells[0]),
                    h / f64::from(cells[1]),
                    d / f64::from(cells[2]),
                ];
                let base = [-w / 2.0, 0.0, -d / 2.0];
                let first = b.anchors;
                let id_of = |x: u32, y: u32, z: u32| first + (y * cells[2] + z) * cells[0] + x;
                let mut bottom = Vec::new();
                for y in 0..cells[1] {
                    for z in 0..cells[2] {
                        for x in 0..cells[0] {
                            let min = [
                                base[0] + f64::from(x) * step[0],
                                base[1] + f64::from(y) * step[1],
                                base[2] + f64::from(z) * step[2],
                            ];
                            let max = [min[0] + step[0], min[1] + step[1], min[2] + step[2]];
                            let cell = Cell { min, max };
                            let centre = cell.centre();
                            let id = b.piece(&cell);
                            debug_assert_eq!(id, id_of(x, y, z));
                            if x > 0 {
                                b.bond(
                                    id,
                                    id_of(x - 1, y, z),
                                    [min[0], centre[1], centre[2]],
                                    [-1.0, 0.0, 0.0],
                                    step[1] * step[2],
                                );
                            }
                            if z > 0 {
                                b.bond(
                                    id,
                                    id_of(x, y, z - 1),
                                    [centre[0], centre[1], min[2]],
                                    [0.0, 0.0, -1.0],
                                    step[0] * step[1],
                                );
                            }
                            if y > 0 {
                                b.bond(
                                    id,
                                    id_of(x, y - 1, z),
                                    [centre[0], min[1], centre[2]],
                                    [0.0, -1.0, 0.0],
                                    step[0] * step[2],
                                );
                            } else {
                                bottom.push((id, [min[0], max[0]], [min[2], max[2]]));
                            }
                        }
                    }
                }
                b.ground(&bottom);
            }
        }
        Ok(StructureDef {
            id,
            gravity: [0.0, -GRAVITY, 0.0],
            materials: vec![material],
            pieces: b.pieces,
            bonds: b.bonds,
        })
    }
}

impl Builder {
    /// The ground anchors, IDs `0..anchors`, as slabs under the base.
    fn place_anchors(&mut self) {
        for i in 0..self.anchors {
            self.pieces.push(PieceDef {
                id: PieceId(i),
                role: Role::Anchor,
                material: 0,
                mass_kg: 0.0,
                centre_of_mass: self.at([0.0, -0.5, 0.0]),
                shape: None,
            });
        }
    }
}
