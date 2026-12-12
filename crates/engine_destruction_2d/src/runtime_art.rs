//! Each standing destructible's own art, for Studio's Play view and MCP's `capture`: both
//! load it once when the session starts and draw the same [`ArtQuad`]s from it. A structure
//! whose art cannot be cut is listed in [`DestructionArt::issues`] and draws as boxes.
use super::Destruction2d;
use crate::art::{Art, ArtQuad, rasterize};
#[cfg(feature = "art-files")]
use crate::issue;
#[cfg(feature = "art-files")]
use engine_core::Transform;
use engine_core::{Entity, World};
use engine_destruction::{Issue, StructureId};
use engine_physics_rapier2d::DynamicsWorld;
#[cfg(feature = "art-files")]
use engine_scene::sprite_source::SpriteSource;
use std::collections::BTreeMap;
use std::path::Path;

/// The art of every standing structure that has some, by structure.
#[derive(Debug, Default, Clone)]
pub struct DestructionArt {
    art: BTreeMap<StructureId, Art>,
    issues: Vec<Issue>,
}

impl DestructionArt {
    /// Read the still frame of each standing structure's `engine.sprite_source` from the
    /// project at `root`. `ids` maps scene entity IDs to live entities. A destructible with no
    /// sprite draws as boxes with no issue. One that is rotated or scaled, or whose art cannot
    /// be read, draws as boxes and is listed in [`Self::issues`].
    #[must_use]
    pub fn load(
        world: &World,
        ids: &BTreeMap<u64, Entity>,
        destruction: &Destruction2d,
        root: Option<&Path>,
    ) -> Self {
        #[cfg_attr(
            not(feature = "art-files"),
            expect(unused_mut, reason = "filled only with art-files")
        )]
        let mut out = Self::default();
        #[cfg(feature = "art-files")]
        for &structure in destruction.views.keys() {
            let Some(&e) = ids.get(&structure.0) else {
                continue;
            };
            let Some(reference) = world
                .get::<&SpriteSource>(e)
                .ok()
                .map(|r| (*r).clone())
                .filter(|r| !r.source.is_empty())
            else {
                continue;
            };
            let path = format!("entities[{}].engine.sprite_source", structure.0);
            let tf = world.get::<&Transform>(e).ok().map(|t| *t);
            let upright =
                tf.is_none_or(|t| t.rotation_2d() == 0.0 && t.scale.x == 1.0 && t.scale.y == 1.0);
            if !upright {
                out.issues.push(not_cut(path, "rotated or scaled"));
                continue;
            }
            match read(root, &reference) {
                Ok(Read::Art(art)) => {
                    out.art.insert(structure, art);
                }
                Ok(Read::Scaled(ppu)) => {
                    out.issues
                        .push(not_cut(path, &format!("{ppu} pixels per unit")));
                }
                Err(why) => out.issues.push(issue(
                    "destruction.sprite_not_loaded",
                    path,
                    "the destructible's sprite frame",
                    why,
                    "Fix the sprite asset; until then its pieces draw as boxes.",
                )),
            }
        }
        #[cfg(not(feature = "art-files"))]
        let _ = (world, ids, destruction, root);
        out
    }

    /// Use `art` for `structure`, replacing any it had.
    pub fn insert(&mut self, structure: StructureId, art: Art) {
        self.art.insert(structure, art);
    }

    /// `structure`'s art, if it has some that can be cut.
    #[must_use]
    pub fn get(&self, structure: StructureId) -> Option<&Art> {
        self.art.get(&structure)
    }

    /// Why each structure that has a sprite draws as boxes instead.
    #[must_use]
    pub fn issues(&self) -> &[Issue] {
        &self.issues
    }

    /// Every piece of every structure with art, posed where the solver has it: structures in
    /// ID order, pieces in ID order within each.
    #[must_use]
    pub fn quads(&self, destruction: &Destruction2d, sim: &DynamicsWorld) -> Vec<ArtQuad> {
        let mut out = Vec::new();
        for (&id, art) in &self.art {
            if let Some(view) = destruction.view(id) {
                out.extend(view.art_quads(
                    &destruction.bodies_of(id, sim),
                    [art.width, art.height],
                    art.pivot,
                ));
            }
        }
        out
    }

    /// Draw `quads` into an RGBA8 `canvas` `width` by `height` whose top-left is world pixel
    /// `origin`. See [`rasterize`].
    pub fn rasterize(
        &self,
        quads: &[ArtQuad],
        canvas: &mut [u8],
        width: u32,
        height: u32,
        origin: [f32; 2],
    ) {
        rasterize(quads, |s| self.art.get(&s), canvas, width, height, origin);
    }
}

#[cfg(feature = "art-files")]
fn not_cut(path: String, got: &str) -> Issue {
    issue(
        "destruction.sprite_not_cut",
        path,
        "an upright sprite at one source pixel per world pixel",
        got.into(),
        "Draw the destructible upright at its own size to see it break into its art.",
    )
}

#[cfg(feature = "art-files")]
#[cfg_attr(
    target_family = "wasm",
    expect(dead_code, reason = "web builds cannot read project files")
)]
enum Read {
    Art(Art),
    Scaled(f64),
}

#[cfg(all(feature = "art-files", not(target_family = "wasm")))]
fn read(root: Option<&Path>, reference: &SpriteSource) -> Result<Read, String> {
    let root = root.ok_or("no project folder is open")?;
    let still = engine_sprite::project::still_frame(root, reference)?;
    if still.pixels_per_unit != 1.0 {
        return Ok(Read::Scaled(still.pixels_per_unit));
    }
    let image = still.image;
    Art::new(image.width, image.height, image.rgba8, still.pivot)
        .map(Read::Art)
        .map_err(|i| format!("{}: expected {}, got {}", i.code, i.expected, i.got))
}

#[cfg(all(feature = "art-files", target_family = "wasm"))]
fn read(_: Option<&Path>, _: &SpriteSource) -> Result<Read, String> {
    Err("this build cannot read project sprite files".into())
}
