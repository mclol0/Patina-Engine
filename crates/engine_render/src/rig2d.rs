//! Runtime World2d bridge for [`Rig2dConfig`]: steps skeletal clips, solves FK + analytic
//! 2-bone IK + 4-bone linear-blend skinning + sprite-swap slots, and syncs managed
//! [`ObliqueMesh2d`] drawables compatible with WebGPU, WebGL2, Mesa Vulkan, and Mesa GL.
#![forbid(unsafe_code)]

use crate::oblique::{ObliqueGeometry, ObliqueMesh2d, ObliqueVertex};
use crate::oblique_sync::{
    ObliqueImageCache, children_alive, despawn_children, oblique_point_for_order, placement_bits,
    sync_children,
};
use engine_assets::{AssetServer, Handle, ImageAsset};
use engine_core::{
    App, Color, Entity, Plugin, Resources, Rig2dConfig, Stage, Transform, Visibility, World,
};
use glam::Vec2;
use std::{collections::BTreeMap, sync::Arc};

/// What a rig's managed meshes were last built from. A rig whose config, placement and
/// attachment image sizes all match is not rebuilt.
struct BuiltRig {
    config: Rig2dConfig,
    placement: [u32; 3],
    /// Attachment images whose size sets UVs, with the size they had (`None` while loading).
    image_sizes: ImageSizes,
    children: Vec<Entity>,
}

#[derive(Default)]
struct Rig2dSyncState {
    images: ObliqueImageCache,
    built: BTreeMap<u64, BuiltRig>,
    /// Rigs rebuilt since the state was created, for tests and profiling.
    rebuilds: u64,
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

fn image_size(res: &Resources, image: &Handle<ImageAsset>) -> Option<(u32, u32)> {
    res.get::<AssetServer>()
        .and_then(|assets| assets.get(image))
        .map(|img| (img.width, img.height))
}

/// What one rig needs this tick.
enum RigWork {
    /// Hidden, disabled, or gone: drop its meshes.
    Remove,
    /// Changed since it was built (or never built): rebuild from this config.
    Rebuild {
        pos: Vec2,
        rot: f32,
        config: Rig2dConfig,
    },
}

/// Evaluates every [`Rig2dConfig`] in `world` and synchronizes its managed [`ObliqueMesh2d`] parts
/// without advancing clip ticks (useful for startup initialization or deterministic inspection).
///
/// A rig is only re-evaluated when its config, transform, visibility or the size of an
/// attachment image it crops from has changed, or a managed mesh was despawned; a paused or
/// static rig costs one comparison per tick.
pub fn sync_rigs_2d(world: &mut World, res: &mut Resources) {
    let mut state = res.remove::<Rig2dSyncState>().unwrap_or_default();

    let mut work: Vec<(u64, RigWork)> = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for (e, rig, tf, vis) in world
        .query::<(
            Entity,
            &Rig2dConfig,
            Option<&Transform>,
            Option<&Visibility>,
        )>()
        .iter()
    {
        let id = e.to_bits().get();
        seen.insert(id);
        let pos = tf.map_or(Vec2::ZERO, Transform::xy);
        let rot = tf.map_or(0.0, Transform::rotation_2d);
        if !vis.is_none_or(|v| v.visible) || !rig.enabled {
            if state.built.contains_key(&id) {
                work.push((id, RigWork::Remove));
            }
            continue;
        }
        let unchanged = state.built.get(&id).is_some_and(|built| {
            built.placement == placement_bits(pos, rot)
                && built.config == *rig
                && built
                    .image_sizes
                    .iter()
                    .all(|(image, size)| image_size(res, image) == *size)
                && children_alive(world, &built.children)
        });
        if !unchanged {
            work.push((
                id,
                RigWork::Rebuild {
                    pos,
                    rot,
                    config: rig.clone(),
                },
            ));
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
        let RigWork::Rebuild { pos, rot, config } = job else {
            if let Some(built) = state.built.remove(&owner_id) {
                despawn_children(world, built.children);
            }
            continue;
        };
        let mut children = state
            .built
            .remove(&owner_id)
            .map(|built| built.children)
            .unwrap_or_default();
        if config.validate().is_err() {
            // Remember the invalid config too, so it is not cloned and re-validated every tick.
            despawn_children(world, children);
            state.built.insert(
                owner_id,
                BuiltRig {
                    config,
                    placement: placement_bits(pos, rot),
                    image_sizes: Vec::new(),
                    children: Vec::new(),
                },
            );
            continue;
        }
        state.rebuilds = state.rebuilds.saturating_add(1);
        let (draw_items, image_sizes) = build_rig_meshes(&config, pos, rot, &mut state.images, res);
        sync_children(
            world,
            &mut children,
            draw_items.into_iter().map(|(_, _, mesh)| mesh),
        );
        state.built.insert(
            owner_id,
            BuiltRig {
                config,
                placement: placement_bits(pos, rot),
                image_sizes,
                children,
            },
        );
    }

    res.insert(state);
}

type DrawItems = Vec<(i16, u8, ObliqueMesh2d)>;
type ImageSizes = Vec<(Handle<ImageAsset>, Option<(u32, u32)>)>;

/// Pose `rig` at `pos`/`rot` and build its meshes in draw order, with the attachment images
/// whose size went into UVs.
fn build_rig_meshes(
    rig: &Rig2dConfig,
    root_pos: Vec2,
    root_rot: f32,
    images: &mut ObliqueImageCache,
    res: &mut Resources,
) -> (DrawItems, ImageSizes) {
    let pose = rig.evaluate(root_pos, root_rot, rig.playback_tick);
    let mut draw_items: DrawItems = Vec::with_capacity(pose.meshes.len() + pose.attachments.len());
    let mut image_sizes = Vec::new();

    for mesh in &pose.meshes {
        let Some(image) = images.resolve(&mesh.image, res) else {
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
        let Some(image) = images.resolve(&att.image, res) else {
            continue;
        };
        let size = att.source_rect.and_then(|_| {
            let size = image_size(res, &image);
            image_sizes.push((image.clone(), size));
            size
        });
        let (u0, v0, u1, v1) = if let Some([rx, ry, rw, rh]) = att.source_rect
            && let Some((width, height)) = size
            && width > 0
            && height > 0
        {
            let iw = width as f32;
            let ih = height as f32;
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
    (draw_items, image_sizes)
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

    fn rebuilds(res: &Resources) -> u64 {
        res.get::<Rig2dSyncState>().map_or(0, |s| s.rebuilds)
    }

    #[test]
    fn a_paused_rig_is_built_once_and_a_playing_rig_every_tick() {
        let mut world = World::new();
        let mut res = Resources::new();
        res.insert(AssetServer::new("."));
        let mut paused = Rig2dConfig::sample_puppet();
        paused.playing = false;
        world.spawn((paused, Transform::from_xy(160.0, 120.0)));
        for _ in 0..60 {
            step_rigs_2d(&mut world, &mut res);
        }
        assert_eq!(rebuilds(&res), 1);
        assert_eq!(world.query::<&ObliqueMesh2d>().iter().count(), 6);

        let mut world = World::new();
        let mut res = Resources::new();
        res.insert(AssetServer::new("."));
        world.spawn((
            Rig2dConfig::sample_puppet(),
            Transform::from_xy(160.0, 120.0),
        ));
        for _ in 0..10 {
            step_rigs_2d(&mut world, &mut res);
        }
        assert_eq!(
            rebuilds(&res),
            10,
            "a playing clip poses the rig every tick"
        );
    }

    #[test]
    fn a_cropped_attachment_is_rebuilt_when_its_image_finishes_loading() {
        let dir = std::env::temp_dir().join(format!("patina_rig2d_crop_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = crate::palette::encode_test_png(16, 16, 6, 8, &[255; 16 * 16 * 4], None, None);
        std::fs::write(dir.join("part.png"), png).unwrap();

        let mut world = World::new();
        let mut res = Resources::new();
        res.insert(AssetServer::new(dir.to_string_lossy().into_owned()));
        let mut rig = Rig2dConfig::default();
        let mut slot = engine_core::RigSlot2d::default();
        let attachment = slot.variants.get_mut("default").unwrap();
        attachment.image = "part.png".into();
        attachment.source_rect = Some([0, 0, 4, 4]);
        slot.active_variant = "default".into();
        rig.slots.push(slot);
        world.spawn((rig, Transform::from_xy(0.0, 0.0)));

        let uv_max = |world: &World| {
            let mut query = world.query::<&ObliqueMesh2d>();
            let mesh = query.iter().next().expect("one attachment mesh");
            mesh.geometry
                .vertices()
                .iter()
                .fold(Vec2::ZERO, |m, v| m.max(v.uv))
        };

        // The image loads on the next `pump`, like a browser fetch finishing on a later tick.
        sync_rigs_2d(&mut world, &mut res);
        let handle = res
            .get::<Rig2dSyncState>()
            .unwrap()
            .built
            .values()
            .next()
            .unwrap()
            .image_sizes[0]
            .0
            .clone();
        assert!(res.get::<AssetServer>().unwrap().get(&handle).is_none());
        assert_eq!(
            uv_max(&world),
            Vec2::ONE,
            "the whole image until its size is known"
        );
        sync_rigs_2d(&mut world, &mut res);
        assert_eq!(rebuilds(&res), 1);

        let mut assets = res.remove::<AssetServer>().unwrap();
        assets.pump(&mut res);
        res.insert(assets);
        assert!(res.get::<AssetServer>().unwrap().get(&handle).is_some());
        sync_rigs_2d(&mut world, &mut res);
        assert_eq!(rebuilds(&res), 2, "the image's arrival rebuilds the rig");
        assert_eq!(uv_max(&world), Vec2::splat(0.25));

        // A reload at another size rebuilds it again, and nothing else does.
        sync_rigs_2d(&mut world, &mut res);
        let before = rebuilds(&res);
        let handle = res
            .get::<Rig2dSyncState>()
            .unwrap()
            .built
            .values()
            .next()
            .unwrap()
            .image_sizes[0]
            .0
            .clone();
        *res.get_mut::<AssetServer>()
            .unwrap()
            .get_mut(&handle)
            .unwrap() = ImageAsset::solid(64, 64, [255; 4]);
        sync_rigs_2d(&mut world, &mut res);
        assert_eq!(rebuilds(&res), before + 1);
        assert_eq!(uv_max(&world), Vec2::splat(4.0 / 64.0));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
