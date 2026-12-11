//! Runtime World2d bridge for [`SplineTerrain2dConfig`]: evaluates Catmull-Rom/linear contours
//! and syncs managed fill + top-edge cap [`ObliqueMesh2d`] drawables on WebGPU, WebGL2, Vulkan, and GL.
#![forbid(unsafe_code)]

use crate::oblique::{ObliqueGeometry, ObliqueMesh2d, ObliqueVertex};
use engine_assets::{AssetServer, Handle, ImageAsset};
use engine_core::{
    App, Color, Entity, Plugin, Resources, SplineTerrain2dConfig, Stage, Transform, Visibility,
    World,
};
use glam::{Vec2, Vec3};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

#[derive(Default)]
struct SplineSyncState {
    white_image: Option<Handle<ImageAsset>>,
    loaded_images: BTreeMap<String, Handle<ImageAsset>>,
    managed: BTreeMap<u64, Vec<Entity>>,
}

/// Installs [`sync_spline_terrains_2d`] on `Stage::FixedPostUpdate` so authored
/// [`SplineTerrain2dConfig`] entities render curved fills and top-edge caps automatically in World2d.
#[derive(Debug, Clone, Copy, Default)]
pub struct SplineTerrain2dPlugin;

impl Plugin for SplineTerrain2dPlugin {
    fn build(&self, app: &mut App) {
        app.add_named_system(
            Stage::FixedPostUpdate,
            "spline_terrain_2d.sync",
            sync_spline_terrains_2d,
        );
    }
}

fn oblique_point_for_order(px: Vec2, depth_target: f32) -> Vec3 {
    let y = 0.5 * (depth_target + px.y);
    let h = 0.5 * (depth_target - px.y);
    Vec3::new(px.x, y, h)
}

fn resolve_image(
    path: &str,
    state: &mut SplineSyncState,
    res: &mut Resources,
) -> Option<Handle<ImageAsset>> {
    if path.is_empty() {
        if let Some(ref h) = state.white_image {
            return Some(h.clone());
        }
        let assets = res.get_mut::<AssetServer>()?;
        let handle = assets.insert(ImageAsset::solid(1, 1, [255, 255, 255, 255]));
        state.white_image = Some(handle.clone());
        return Some(handle);
    }
    if let Some(h) = state.loaded_images.get(path) {
        return Some(h.clone());
    }
    let assets = res.get_mut::<AssetServer>()?;
    let handle = assets.load_image(path);
    state.loaded_images.insert(path.to_owned(), handle.clone());
    Some(handle)
}

/// Evaluates every [`SplineTerrain2dConfig`] in `world` and synchronizes its fill + cap [`ObliqueMesh2d`] parts.
pub fn sync_spline_terrains_2d(world: &mut World, res: &mut Resources) {
    let mut state = res.remove::<SplineSyncState>().unwrap_or_default();

    let mut active: Vec<(u64, Vec2, bool, SplineTerrain2dConfig)> = world
        .query::<(
            Entity,
            &SplineTerrain2dConfig,
            Option<&Transform>,
            Option<&Visibility>,
        )>()
        .iter()
        .map(|(e, cfg, tf, vis)| {
            let pos = tf.map_or(Vec2::ZERO, Transform::xy);
            let visible = vis.is_none_or(|v| v.visible);
            (e.to_bits().get(), pos, visible, cfg.clone())
        })
        .collect();
    active.sort_unstable_by_key(|(id, ..)| *id);

    let active_ids: BTreeSet<u64> = active.iter().map(|(id, ..)| *id).collect();
    let stale: Vec<u64> = state
        .managed
        .keys()
        .copied()
        .filter(|id| !active_ids.contains(id))
        .collect();
    for owner in stale {
        if let Some(children) = state.managed.remove(&owner) {
            for child in children {
                let _ = world.despawn(child);
            }
        }
    }

    for (owner_id, root_pos, visible, cfg) in active {
        if !visible || !cfg.enabled || cfg.validate().is_err() {
            if let Some(children) = state.managed.remove(&owner_id) {
                for child in children {
                    let _ = world.despawn(child);
                }
            }
            continue;
        }
        let eval = cfg.evaluate(root_pos);
        let mut meshes: Vec<ObliqueMesh2d> = Vec::with_capacity(2);
        let base_depth = root_pos.y + f32::from(cfg.draw_order) * 2.0 - 32.0;

        if !eval.fill_indices.is_empty()
            && let Some(fill_img) = resolve_image(&cfg.fill_image, &mut state, res)
        {
            let tint = Color::rgba(
                cfg.fill_tint[0],
                cfg.fill_tint[1],
                cfg.fill_tint[2],
                cfg.fill_tint[3],
            );
            let verts: Vec<ObliqueVertex> = eval
                .fill_vertices
                .iter()
                .map(|v| ObliqueVertex {
                    position: oblique_point_for_order(v.position, base_depth),
                    uv: v.uv,
                    tint,
                })
                .collect();
            if let Ok(geom) = ObliqueGeometry::new(verts, eval.fill_indices.clone()) {
                meshes.push(ObliqueMesh2d::new(Arc::new(geom), fill_img));
            }
        }

        if !eval.cap_indices.is_empty()
            && let Some(cap_img) = resolve_image(&cfg.cap_image, &mut state, res)
        {
            let tint = Color::rgba(
                cfg.cap_tint[0],
                cfg.cap_tint[1],
                cfg.cap_tint[2],
                cfg.cap_tint[3],
            );
            let verts: Vec<ObliqueVertex> = eval
                .cap_vertices
                .iter()
                .map(|v| ObliqueVertex {
                    position: oblique_point_for_order(v.position, base_depth + 0.5),
                    uv: v.uv,
                    tint,
                })
                .collect();
            if let Ok(geom) = ObliqueGeometry::new(verts, eval.cap_indices.clone()) {
                meshes.push(ObliqueMesh2d::new(Arc::new(geom), cap_img));
            }
        }

        let children = state.managed.entry(owner_id).or_default();
        while children.len() > meshes.len() {
            if let Some(extra) = children.pop() {
                let _ = world.despawn(extra);
            }
        }
        for (idx, mesh) in meshes.into_iter().enumerate() {
            if let Some(&existing) = children.get(idx) {
                let _ = world.insert(existing, (mesh, Transform::default()));
            } else {
                children.push(world.spawn((mesh, Transform::default())));
            }
        }
    }

    res.insert(state);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_spline_terrains_spawns_fill_and_cap_and_cleans_up_on_despawn() {
        let mut world = World::new();
        let mut res = Resources::new();
        res.insert(AssetServer::new("."));

        let hill = world.spawn((
            SplineTerrain2dConfig::sample_hill(),
            Transform::from_xy(160.0, 120.0),
        ));
        sync_spline_terrains_2d(&mut world, &mut res);
        assert_eq!(world.query::<&ObliqueMesh2d>().iter().count(), 2);

        world.despawn(hill).unwrap();
        sync_spline_terrains_2d(&mut world, &mut res);
        assert_eq!(world.query::<&ObliqueMesh2d>().iter().count(), 0);
    }
}
