//! Optional structural destruction for Patina: the shared, solver-independent core.
//!
//! Off by default and zero cost when unused. A game that does not enable the `engine`
//! crate's `destruction` feature does not compile, ship, load or step any of this, and a
//! project with no destructible structures runs no graph, scan or analysis.
//!
//! Phase 0 (seams) holds the parts both the 3D headline and the 2D side-view system share:
//!
//! - stable, fixed-width IDs for structures, pieces and bonds ([`ids`]);
//! - materials with strengths and their presets ([`material`]);
//! - destruction presets with body and analysis budgets, and the measured target gates
//!   ([`preset`]);
//! - the cooked structure model, validated with structured, actionable issues ([`model`]);
//! - the support-and-stress graph ([`graph`]): load carried to anchors through bonds in
//!   compression, tension, shear and bending, analysed incrementally under a work budget, so
//!   one corner pillar cannot hold a floor the numbers say it cannot;
//! - the destruction journal and save diff, in a fixed-width binary form ([`journal`]);
//! - cook-time pre-fracture recipes for walls, slabs and crates ([`cook`]), and typed damage
//!   that breaks bonds near a hit, with loose islands reported from budgeted analysis.
//!
//! Nothing here simulates rigid bodies, fractures meshes or renders. Those join behind this
//! core in later phases, through a solver boundary that does not decide the 3D solver.
//! See `docs/destruction.md`.
#![forbid(unsafe_code)]

pub mod cook;
pub mod graph;
pub mod ids;
pub mod journal;
pub mod material;
pub mod model;
pub mod preset;
pub mod sections;
mod vector;

pub use cook::{CookSpec, Recipe};
pub use graph::{
    Analysis, Analyzer, BondLoad, Hit, LoadMode, MAX_SAG_RATE, SAG_TICKS, Structure, StructureSet,
};
pub use ids::{BondId, PieceId, PieceKey, StructureId};
pub use journal::{BondWear, DIFF_VERSION, DamageKind, JournalEvent, SaveDiff};
pub use material::{Material, MaterialPreset};
pub use model::{BondDef, Issue, PieceDef, PieceShape, Role, StructureDef};
pub use preset::{BlastPush, Budgets, Preset};
pub use sections::split_island;
