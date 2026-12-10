//! `patina_proxy_fit`: the light-proxy sidecar v1 and the generic fit tool `patina-proxy-fit`
//! (ADR-0007 milestone L2, part L2a).
//!
//! A game ships a sidecar (`<kit>.lighting.json`, [`sidecar::Sidecar`]) next to its sprite kit:
//! per sprite, the reviewed light proxy, emissive rects, light anchors and the review data the
//! checks need. This crate owns the schema and the checks; no engine crate changes, so the
//! engine's dependency set (and every game's `--locked` build) is untouched. The game loads the
//! sidecar until ADR-0007 L9 moves the loader into `engine_scene`.
//!
//! - [`screenfit`]: checks (i)-(iv) and attachment, as the L0 reference defines them, projected
//!   with the L1 CPU mirror ([`project`]);
//! - [`rows`]: the building rows of check (iv) and the row helper that builds a gable from them;
//! - [`sidecar`]: schema v1, [`sidecar::Object::to_light_proxy`] and the preset table;
//! - [`import`]: `import-r2`, the L0 r2 table to v1, lossless per the L2a addendum;
//! - [`mask`]: the receiver-mask rule grammar and the mask-image checks;
//! - [`check`]: every rule on one object (what `patina-proxy-fit check` runs);
//! - [`sprite`], [`sha256`]: decoding, bboxes, the pivot rule, digests.
//!
//! The library does no file I/O (callers pass bytes), so it builds for `wasm32` too.

pub mod check;
pub mod import;
pub mod mask;
pub mod project;
pub mod rows;
pub mod screenfit;
pub mod sha256;
pub use engine_sprite::proxy_sidecar as sidecar;
pub mod sprite;

pub use sidecar::{Object, PartDesc, Sidecar, SidecarError};
