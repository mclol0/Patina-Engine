//! Runtime World2d bridge for [`Rig2dConfig`]: steps skeletal clips, solves FK + analytic
//! 2-bone IK + 4-bone linear-blend skinning + sprite-swap slots, and syncs managed
//! [`ObliqueMesh2d`] drawables compatible with WebGPU, WebGL2, Mesa Vulkan, and Mesa GL.
#![forbid(unsafe_code)]

use crate::oblique::{ObliqueGeometry, ObliqueMesh2d, ObliqueVertex};
use engine_assets::{AssetServer, Handle, ImageAsset};
use engine_core::{
    App, Color, Entity, Plugin, Resources, Rig2dConfig, Stage, Transform, Visibility, World,
};
use glam::{Vec2, Vec3};
use std::{collections::BTreeMap, sync::Arc};

#[derive(Default)]
struct Rig2dSyncState {
    white_image: Option<Handle<ImageAsset>>,
    loaded_images: BTreeMap<String, Handle<ImageAsset>>,
    managed: BTreeMap<u64, Vec<Entity>>,
}

/// Installs [`step_rigs_2d`] on `Stage::FixedPostUpdate` so authored [`Rig2dConfig`] entities
/// animate, solve 2-bone IK, deform skinned meshes, and swap sprites automatically in World2d.
#[derive(Debug, Clone, Copy, Default)]
pub struct Rig2dPlugin;

impl Plugin for Rig2dPlugin {
    fn build(&self, app: &mut App) {
        app.add_named_system(Stage::FixedPostUpdate, "rig2d.step", step_rigs_2d);
    }
}

fn oblique_point_for_order(px: Vec2, depth_target: f32) -> Vec3 {
    let y = 0.5 * (depth_target + px.y);
    let h = 0.5 * (depth_target - px.y);
    Vec3::new(px.x, y, h)
}

fn resolve_image(
    path: &str,
    state: &mut Rig2dSyncState,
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

/// Evaluates every [`Rig2dConfig`] in `world` and synchronizes its managed [`ObliqueMesh2d`] parts
/// without advancing clip ticks (useful for startup initialization or deterministic inspection).
pub fn sync_rigs_2d(world: &mut World, res: &mut Resources) {
    let mut state = res.remove::<Rig2dSyncState>().unwrap_or_default();

    let mut active: Vec<(u64, Vec2, f32, bool, Rig2dConfig)> = world
        .query::<(
            Entity,
            &Rig2dConfig,
            Option<&Transform>,
            Option<&Visibility>,
        )>()
        .iter()
        .map(|(e, rig, tf, vis)| {
            let pos = tf.map_or(Vec2::ZERO, Transform::xy);
            let rot = tf.map_or(0.0, Transform::rotation_2d);
            let visible = vis.is_none_or(|v| v.visible);
            (e.to_bits().get(), pos, rot, visible, rig.clone())
        })
        .collect();
    active.sort_unstable_by_key(|(id, _, _, _, _)| *id);

    let active_ids: std::collections::BTreeSet<u64> = active.iter().map(|(id, ..)| *id).collect();
    let stale_owners: Vec<u64> = state
        .managed
        .keys()
        .copied()
        .filter(|id| !active_ids.contains(id))
        .collect();
    for owner in stale_owners {
        if let Some(children) = state.managed.remove(&owner) {
            for child in children {
                let _ = world.despawn(child);
            }
        }
    }

    for (owner_id, root_pos, root_rot, visible, rig) in active {
        if !visible || !rig.enabled || rig.validate().is_err() {
            if let Some(children) = state.managed.remove(&owner_id) {
                for child in children {
                    let _ = world.despawn(child);
                }
            }
            continue;
        }

        let pose = rig.evaluate(root_pos, root_rot, rig.playback_tick);
        let mut draw_items: Vec<(i16, u8, ObliqueMesh2d)> =
            Vec::with_capacity(pose.meshes.len() + pose.attachments.len());

        for mesh in &pose.meshes {
            let Some(image) = resolve_image(&mesh.image, &mut state, res) else {
                continue;
            };
            let depth_target =
                root_pos.y + f32::from(rig.layer) * 4.0 + f32::from(mesh.draw_order) * 0.25;
            let tint = Color::rgba(mesh.tint[0], mesh.tint[1], mesh.tint[2], mesh.tint[3]);
            let verts: Vec<ObliqueVertex> = mesh
                .vertices
                .iter()
                .map(|v| ObliqueVertex {
                    position: oblique_point_for_order(v.position, depth_target),
                    uv: v.uv,
                    tint,
                })
                .collect();
            if let Ok(geom) = ObliqueGeometry::new(verts, mesh.indices.clone()) {
                draw_items.push((
                    mesh.draw_order,
                    0,
                    ObliqueMesh2d::new(Arc::new(geom), image),
                ));
            }
        }

        for att in &pose.attachments {
            let Some(image) = resolve_image(&att.image, &mut state, res) else {
                continue;
            };
            let (u0, v0, u1, v1) = if let Some([rx, ry, rw, rh]) = att.source_rect
                && let Some(img_asset) = res.get::<AssetServer>().and_then(|a| a.get(&image))
                && img_asset.width > 0
                && img_asset.height > 0
            {
                let iw = img_asset.width as f32;
                let ih = img_asset.height as f32;
                (
                    rx as f32 / iw,
                    ry as f32 / ih,
                    (rx.saturating_add(rw)) as f32 / iw,
                    (ry.saturating_add(rh)) as f32 / ih,
                )
            } else {
                (0.0, 0.0, 1.0, 1.0)
            };
            let depth_target =
                root_pos.y + f32::from(rig.layer) * 4.0 + f32::from(att.draw_order) * 0.25;
            let tint = Color::rgba(att.tint[0], att.tint[1], att.tint[2], att.tint[3]);
            let uvs = [
                Vec2::new(u0, v0),
                Vec2::new(u1, v0),
                Vec2::new(u1, v1),
                Vec2::new(u0, v1),
            ];
            let verts: Vec<ObliqueVertex> = att
                .corners
                .iter()
                .zip(uvs)
                .map(|(&corner, uv)| ObliqueVertex {
                    position: oblique_point_for_order(corner, depth_target),
                    uv,
                    tint,
                })
                .collect();
            if let Ok(geom) = ObliqueGeometry::new(verts, vec![0, 1, 2, 0, 2, 3]) {
                draw_items.push((att.draw_order, 1, ObliqueMesh2d::new(Arc::new(geom), image)));
            }
        }

        draw_items.sort_by_key(|(order, kind, _)| (*order, *kind));
        let children = state.managed.entry(owner_id).or_default();
        while children.len() > draw_items.len() {
            if let Some(extra) = children.pop() {
                let _ = world.despawn(extra);
            }
        }
        for (idx, (_, _, mesh)) in draw_items.into_iter().enumerate() {
            if let Some(&existing) = children.get(idx) {
                let _ = world.insert(existing, (mesh, Transform::default()));
            } else {
                let child = world.spawn((mesh, Transform::default()));
                children.push(child);
            }
        }
    }

    res.insert(state);
}

/// Advances fixed-tick playback on every [`Rig2dConfig`] and syncs its World2d render geometry.
pub fn step_rigs_2d(world: &mut World, res: &mut Resources) {
    for rig in world.query::<&mut Rig2dConfig>().iter() {
        rig.advance_tick();
    }
    sync_rigs_2d(world, res);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_rigs_spawns_updates_and_cleans_up_managed_oblique_meshes() {
        let mut world = World::new();
        let mut res = Resources::new();
        res.insert(AssetServer::new("."));

        let puppet = world.spawn((
            Rig2dConfig::sample_puppet(),
            Transform::from_xy(160.0, 120.0),
        ));
        step_rigs_2d(&mut world, &mut res);
        // 1 skinned cloak mesh + 5 active slots = 6 managed ObliqueMesh2d entities.
        let count_active = world.query::<&ObliqueMesh2d>().iter().count();
        assert_eq!(count_active, 6);

        // Hiding the tool slot removes 1 managed mesh cleanly.
        world
            .get::<&mut Rig2dConfig>(puppet)
            .unwrap()
            .set_slot_variant("tool", "")
            .unwrap();
        step_rigs_2d(&mut world, &mut res);
        assert_eq!(world.query::<&ObliqueMesh2d>().iter().count(), 5);

        // Despawning the rig entity cleans up all managed render entities.
        world.despawn(puppet).unwrap();
        step_rigs_2d(&mut world, &mut res);
        assert_eq!(world.query::<&ObliqueMesh2d>().iter().count(), 0);
    }
}
