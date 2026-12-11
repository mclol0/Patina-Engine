//! Shared pieces of the World2d bridges that turn authored components (rigs, spline terrain)
//! into managed [`ObliqueMesh2d`] child entities: depth-ordered oblique placement, image handle
//! resolution, and keeping an owner's children in step with the meshes it should draw.
#![forbid(unsafe_code)]

use crate::oblique::ObliqueMesh2d;
use engine_assets::{AssetServer, Handle, ImageAsset};
use engine_core::{Entity, Resources, Transform, World};
use glam::{Vec2, Vec3};
use std::collections::BTreeMap;

/// Place a 2D point so it sorts at `depth_target` in the oblique pass.
pub(crate) fn oblique_point_for_order(px: Vec2, depth_target: f32) -> Vec3 {
    let y = 0.5 * (depth_target + px.y);
    let h = 0.5 * (depth_target - px.y);
    Vec3::new(px.x, y, h)
}

/// Image handles by path, loaded once; an empty path is a 1×1 white image.
#[derive(Default)]
pub(crate) struct ObliqueImageCache {
    white_image: Option<Handle<ImageAsset>>,
    loaded_images: BTreeMap<String, Handle<ImageAsset>>,
}

impl ObliqueImageCache {
    pub(crate) fn resolve(
        &mut self,
        path: &str,
        res: &mut Resources,
    ) -> Option<Handle<ImageAsset>> {
        if path.is_empty() {
            if let Some(handle) = &self.white_image {
                return Some(handle.clone());
            }
            let assets = res.get_mut::<AssetServer>()?;
            let handle = assets.insert(ImageAsset::solid(1, 1, [255, 255, 255, 255]));
            self.white_image = Some(handle.clone());
            return Some(handle);
        }
        if let Some(handle) = self.loaded_images.get(path) {
            return Some(handle.clone());
        }
        let assets = res.get_mut::<AssetServer>()?;
        let handle = assets.load_image(path);
        self.loaded_images.insert(path.to_owned(), handle.clone());
        Some(handle)
    }
}

/// Make `children` hold exactly `meshes`, reusing existing child entities in order.
pub(crate) fn sync_children(
    world: &mut World,
    children: &mut Vec<Entity>,
    meshes: impl ExactSizeIterator<Item = ObliqueMesh2d>,
) {
    while children.len() > meshes.len() {
        if let Some(extra) = children.pop() {
            let _ = world.despawn(extra);
        }
    }
    for (idx, mesh) in meshes.enumerate() {
        match children.get(idx) {
            Some(&existing) if world.contains(existing) => {
                let _ = world.insert(existing, (mesh, Transform::default()));
            }
            Some(_) => children[idx] = world.spawn((mesh, Transform::default())),
            None => children.push(world.spawn((mesh, Transform::default()))),
        }
    }
}

/// Despawn every child in `children`.
pub(crate) fn despawn_children(world: &mut World, children: Vec<Entity>) {
    for child in children {
        let _ = world.despawn(child);
    }
}

/// Whether every child entity still exists; one despawned by something else forces a rebuild.
pub(crate) fn children_alive(world: &World, children: &[Entity]) -> bool {
    children.iter().all(|&child| world.contains(child))
}

/// Exact bit patterns of a position and rotation, so a cache compares them without float
/// equality surprises (`-0.0`, NaN).
pub(crate) fn placement_bits(pos: Vec2, rot: f32) -> [u32; 3] {
    [pos.x.to_bits(), pos.y.to_bits(), rot.to_bits()]
}
