//! Building rows (ADR-0007 §4.2, L2a addendum §2.1): the projected feature rows of a gable,
//! which check (iv) compares with the author's `art_rows`, and the row helper that builds the
//! gable from those rows. The tool never measures rows from the art.
//!
//! Rows are row boundaries in image texels: row r is the line between pixel rows r − 1 and r, so
//! a part whose front-bottom edge is at ground Y = y projects to row `py + y`.

use std::fmt;

use crate::sidecar::{Axis, PartDesc};

/// The four feature rows of a building, as row boundaries.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GableRows {
    pub wall_base: f64,
    pub eave: f64,
    pub apex: f64,
    pub back_ridge: f64,
}

/// A gable part's numbers (world px rel. the foot).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Gable {
    pub x0: f64,
    pub x1: f64,
    pub y0: f64,
    pub y1: f64,
    pub eave: f64,
    pub ridge: f64,
    pub axis: Axis,
}

impl Gable {
    /// The gable numbers of a gable part.
    pub fn of(p: &PartDesc) -> Option<Gable> {
        match *p {
            PartDesc::Gable {
                x0,
                x1,
                y0,
                y1,
                eave,
                ridge,
                axis,
                ..
            } => Some(Gable {
                x0,
                x1,
                y0,
                y1,
                eave,
                ridge,
                axis,
            }),
            _ => None,
        }
    }

    /// The part with these numbers and the default flags (uncarved, casting, no group).
    pub fn to_part(self) -> PartDesc {
        PartDesc::Gable {
            x0: self.x0,
            x1: self.x1,
            y0: self.y0,
            y1: self.y1,
            eave: self.eave,
            ridge: self.ridge,
            axis: self.axis,
            carve: false,
            casts: true,
            exit_group: None,
            role: None,
        }
    }
}

/// Projected feature rows of a gable at foot row `py` (reference `gable_rows`), in `f64`:
/// - axis Y: wall base `py + y1`, eave `py + y1 − eave`, apex `py + y1 − ridge`, back ridge
///   `py + y0 − ridge`;
/// - axis X (`cy = (y0 + y1) / 2`): wall base and eave as axis Y; apex = back ridge =
///   `py + cy − ridge`.
pub fn gable_rows(g: &Gable, py: f64) -> GableRows {
    match g.axis {
        Axis::Y => GableRows {
            wall_base: py + g.y1,
            eave: py + g.y1 - g.eave,
            apex: py + g.y1 - g.ridge,
            back_ridge: py + g.y0 - g.ridge,
        },
        Axis::X => {
            let cy = (g.y0 + g.y1) / 2.0;
            GableRows {
                wall_base: py + g.y1,
                eave: py + g.y1 - g.eave,
                apex: py + cy - g.ridge,
                back_ridge: py + cy - g.ridge,
            }
        }
    }
}

/// Why the row helper cannot build a gable.
#[derive(Debug, Clone, PartialEq)]
pub enum RowsError {
    /// The rows leave no depth behind the facade (`depth <= 0`, or `half <= 0` on axis X).
    NoDepth(f64),
    /// The eave lies above the ridge.
    EaveAboveRidge { eave: f64, ridge: f64 },
    /// Axis X needs apex = back ridge (the ridge line is one row).
    AxisXRidgeRows { apex: f64, back_ridge: f64 },
    /// Axis X needs the authored ridge height: its rows cannot separate ridge from depth.
    AxisXNeedsRidgeHeight,
    /// The outer wall columns are reversed.
    WallColumns([i32; 2]),
}

impl fmt::Display for RowsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoDepth(d) => write!(f, "the rows leave no depth behind the facade ({d})"),
            Self::EaveAboveRidge { eave, ridge } => {
                write!(f, "eave {eave} is above ridge {ridge}")
            }
            Self::AxisXRidgeRows { apex, back_ridge } => {
                write!(f, "axis x needs apex = back ridge ({apex} vs {back_ridge})")
            }
            Self::AxisXNeedsRidgeHeight => write!(f, "axis x needs the authored ridge height"),
            Self::WallColumns(c) => write!(f, "wall columns {c:?} are reversed"),
        }
    }
}

impl std::error::Error for RowsError {}

/// Builds the gable from the author's rows (L2a addendum §2.1):
/// - `x0 = c0 − px`, `x1 = c1 + 1 − px` for the outer wall columns `c0..=c1`;
/// - `y1 = wall_base − py`, `eave = wall_base − eave_row`;
/// - axis Y: `ridge = wall_base − apex`, `depth = (wall_base − back_ridge) − ridge`,
///   `y0 = y1 − depth`;
/// - axis X: apex = back ridge and `ridge = ridge_h`; `half = (wall_base − back_ridge) − ridge`,
///   `y0 = y1 − 2·half` (so `cy = y1 − half`).
///
/// Overhangs and steps stay authored parts.
pub fn fit_building(
    rows: &GableRows,
    wall_cols: [i32; 2],
    axis: Axis,
    ridge_h: Option<f64>,
    pivot: [i32; 2],
) -> Result<Gable, RowsError> {
    if wall_cols[1] < wall_cols[0] {
        return Err(RowsError::WallColumns(wall_cols));
    }
    let (px, py) = (f64::from(pivot[0]), f64::from(pivot[1]));
    let x0 = f64::from(wall_cols[0]) - px;
    let x1 = f64::from(wall_cols[1]) + 1.0 - px;
    let y1 = rows.wall_base - py;
    let eave = rows.wall_base - rows.eave;
    let (ridge, y0) = match axis {
        Axis::Y => {
            let ridge = rows.wall_base - rows.apex;
            let depth = (rows.wall_base - rows.back_ridge) - ridge;
            if depth <= 0.0 {
                return Err(RowsError::NoDepth(depth));
            }
            (ridge, y1 - depth)
        }
        Axis::X => {
            if rows.apex != rows.back_ridge {
                return Err(RowsError::AxisXRidgeRows {
                    apex: rows.apex,
                    back_ridge: rows.back_ridge,
                });
            }
            let ridge = ridge_h.ok_or(RowsError::AxisXNeedsRidgeHeight)?;
            let half = (rows.wall_base - rows.back_ridge) - ridge;
            if half <= 0.0 {
                return Err(RowsError::NoDepth(half));
            }
            (ridge, y1 - 2.0 * half)
        }
    };
    if eave > ridge {
        return Err(RowsError::EaveAboveRidge { eave, ridge });
    }
    Ok(Gable {
        x0,
        x1,
        y0,
        y1,
        eave,
        ridge,
        axis,
    })
}
