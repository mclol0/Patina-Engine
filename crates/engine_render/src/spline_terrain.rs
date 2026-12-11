//! Runtime World2d bridge for [`SplineTerrain2dConfig`]: evaluates Catmull-Rom/linear contours
//! and syncs managed fill + top-edge cap [`ObliqueMesh2d`] drawables on WebGPU, WebGL2, Vulkan, and GL.
#![forbid(unsafe_code)]

use crate::oblique::{ObliqueGeometry, ObliqueMesh2d, ObliqueVertex};
use crate::oblique_sync::{
    ObliqueImageCache, children_alive, despawn_children, oblique_point_for_order, placement_bits,
    sync_children,
};
use engine_core::{
    App, Color, Entity, Plugin, Resources, SplineTerrain2dConfig, Stage, Transform, Visibility,
    World,
};
use glam::Vec2;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

/// What a terrain's managed meshes were last built from. A terrain whose config and position
/// match is not re-tessellated.
struct BuiltTerrain {
    config: SplineTerrain2dConfig,
    placement: [u32; 3],
    children: Vec<Entity>,
}

#[derive(Default)]
struct SplineSyncState {
    images: ObliqueImageCache,
    built: BTreeMap<u64, BuiltTerrain>,
    /// Terrains re-tessellated since the state was created, for tests and profiling.
    rebuilds: u64,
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

/// Evaluates every [`SplineTerrain2dConfig`] in `world` and synchronizes its fill + cap [`ObliqueMesh2d`] parts.
///
/// A terrain is only re-tessellated when its config, position or visibility has changed, or a
/// managed mesh was despawned; a static hillside costs one comparison per tick.
pub fn sync_spline_terrains_2d(world: &mut World, res: &mut Resources) {
    let mut state = res.remove::<SplineSyncState>().unwrap_or_default();

    // `None` means remove the terrain's meshes; `Some` means rebuild from this config.
    let mut work: Vec<(u64, Option<(Vec2, SplineTerrain2dConfig)>)> = Vec::new();
    let mut seen = BTreeSet::new();
    for (e, cfg, tf, vis) in world
        .query::<(
            Entity,
            &SplineTerrain2dConfig,
            Option<&Transform>,
            Option<&Visibility>,
        )>()
        .iter()
    {
        let id = e.to_bits().get();
        seen.insert(id);
        let pos = tf.map_or(Vec2::ZERO, Transform::xy);
        if !vis.is_none_or(|v| v.visible) || !cfg.enabled {
            if state.built.contains_key(&id) {
                work.push((id, None));
            }
            continue;
        }
        let unchanged = state.built.get(&id).is_some_and(|built| {
            built.placement == placement_bits(pos, 0.0)
                && built.config == *cfg
                && children_alive(world, &built.children)
        });
        if !unchanged {
            work.push((id, Some((pos, cfg.clone()))));
        }
    }
    work.sort_unstable_by_key(|(id, _)| *id);

    let gone: Vec<u64> = state
        .built
        .keys()
        .copied()
        .filter(|id| !seen.contains(id))
        .collect();
    for owner in gone {
        if let Some(built) = state.built.remove(&owner) {
            despawn_children(world, built.children);
        }
    }

    for (owner_id, job) in work {
        let mut children = state
            .built
            .remove(&owner_id)
            .map(|built| built.children)
            .unwrap_or_default();
        let Some((root_pos, cfg)) = job else {
            despawn_children(world, children);
            continue;
        };
        let meshes = if cfg.validate().is_ok() {
            state.rebuilds = state.rebuilds.saturating_add(1);
            build_terrain_meshes(&cfg, root_pos, &mut state.images, res)
        } else {
            // Remembered with no meshes, so an invalid config is not re-validated every tick.
            Vec::new()
        };
        sync_children(world, &mut children, meshes.into_iter());
        state.built.insert(
            owner_id,
            BuiltTerrain {
                config: cfg,
                placement: placement_bits(root_pos, 0.0),
                children,
            },
        );
    }

    res.insert(state);
}

/// Tessellate `cfg` at `root_pos` into its fill and cap meshes.
fn build_terrain_meshes(
    cfg: &SplineTerrain2dConfig,
    root_pos: Vec2,
    images: &mut ObliqueImageCache,
    res: &mut Resources,
) -> Vec<ObliqueMesh2d> {
    let eval = cfg.evaluate(root_pos);
    let mut meshes: Vec<ObliqueMesh2d> = Vec::with_capacity(2);
    let base_depth = root_pos.y + f32::from(cfg.draw_order) * 2.0 - 32.0;

    if !eval.fill_indices.is_empty()
        && let Some(fill_img) = images.resolve(&cfg.fill_image, res)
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
        && let Some(cap_img) = images.resolve(&cfg.cap_image, res)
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
    meshes
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine_assets::AssetServer;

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

    fn rebuilds(res: &Resources) -> u64 {
        res.get::<SplineSyncState>().map_or(0, |s| s.rebuilds)
    }

    #[test]
    fn a_static_hill_is_tessellated_once_and_again_only_when_it_changes() {
        let mut world = World::new();
        let mut res = Resources::new();
        res.insert(AssetServer::new("."));
        let hill = world.spawn((
            SplineTerrain2dConfig::sample_hill(),
            Transform::from_xy(160.0, 120.0),
        ));
        for _ in 0..120 {
            sync_spline_terrains_2d(&mut world, &mut res);
        }
        assert_eq!(rebuilds(&res), 1);
        assert_eq!(world.query::<&ObliqueMesh2d>().iter().count(), 2);

        world.get::<&mut Transform>(hill).unwrap().position.x += 1.0;
        sync_spline_terrains_2d(&mut world, &mut res);
        sync_spline_terrains_2d(&mut world, &mut res);
        assert_eq!(rebuilds(&res), 2, "moving the hill rebuilds it once");

        world
            .get::<&mut SplineTerrain2dConfig>(hill)
            .unwrap()
            .points[1]
            .position[1] -= 8.0;
        sync_spline_terrains_2d(&mut world, &mut res);
        assert_eq!(rebuilds(&res), 3, "editing a node rebuilds it");

        // A managed mesh despawned by something else is put back.
        let child = world
            .query::<(Entity, &ObliqueMesh2d)>()
            .iter()
            .next()
            .unwrap()
            .0;
        world.despawn(child).unwrap();
        sync_spline_terrains_2d(&mut world, &mut res);
        assert_eq!(rebuilds(&res), 4);
        assert_eq!(world.query::<&ObliqueMesh2d>().iter().count(), 2);

        // Hidden: meshes go; shown again: rebuilt.
        world
            .insert_one(hill, Visibility { visible: false })
            .unwrap();
        sync_spline_terrains_2d(&mut world, &mut res);
        assert_eq!(world.query::<&ObliqueMesh2d>().iter().count(), 0);
        world
            .insert_one(hill, Visibility { visible: true })
            .unwrap();
        sync_spline_terrains_2d(&mut world, &mut res);
        assert_eq!(world.query::<&ObliqueMesh2d>().iter().count(), 2);
        assert_eq!(rebuilds(&res), 5);
    }
}
