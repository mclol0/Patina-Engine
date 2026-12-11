//! Textured oblique triangles for World2d. Positions are ground X, ground Y and
//! height H in world pixels, projected by [`crate::SceneView::view_proj_oblique`].
mod pass;
pub(crate) use pass::ObliquePass;

use crate::extract::interpolated_world_matrix;
use engine_assets::{Handle, ImageAsset};
use engine_core::{
    Color, Entity, GlobalTransform, InheritedVisibility, PreviousTransform, Resources, Time,
    Transform, Visibility, World,
};
use engine_ecs::Parent;
use glam::{Mat4, Vec2, Vec3};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ObliqueVertex {
    pub position: Vec3,
    pub uv: Vec2,
    pub tint: Color,
}

/// Local indexed triangle geometry shared across scene instances.
#[derive(Debug)]
pub struct ObliqueGeometry {
    min: Vec3,
    max: Vec3,
    vertices: Box<[ObliqueVertex]>,
    indices: Box<[u32]>,
}
impl ObliqueGeometry {
    pub fn new(vertices: Vec<ObliqueVertex>, indices: Vec<u32>) -> Result<Self, String> {
        if indices.is_empty()
            || !indices.len().is_multiple_of(3)
            || indices.len() > u32::MAX as usize
        {
            return Err("expected a nonempty triangle index list".into());
        }
        if indices.iter().any(|&i| i as usize >= vertices.len()) {
            return Err("oblique triangle index outside vertex array".into());
        }
        if !vertices
            .iter()
            .all(|v| v.position.is_finite() && v.uv.is_finite() && v.tint.to_vec4().is_finite())
        {
            return Err("non-finite oblique vertex".into());
        }
        let (min, max) = indices.iter().fold(
            (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
            |(min, max), &i| {
                let point = vertices[i as usize].position;
                (min.min(point), max.max(point))
            },
        );
        Ok(Self {
            min,
            max,
            vertices: vertices.into_boxed_slice(),
            indices: indices.into_boxed_slice(),
        })
    }

    /// The vertices, for tests and inspection.
    #[must_use]
    pub fn vertices(&self) -> &[ObliqueVertex] {
        &self.vertices
    }
}

/// Opaque or cutout textured geometry in a 2D scene. The entity's 2D affine transform
/// locates the ground footprint. H is explicit and independent of Transform Z and YSort.
/// Tile/sprite ground layers paint first; crossing actors compare their reconstructed
/// (Y+H) depth against these triangles.
#[derive(Debug, Clone)]
pub struct ObliqueMesh2d {
    pub geometry: Arc<ObliqueGeometry>,
    pub image: Handle<ImageAsset>,
    pub base_height: f32,
    pub height_scale: f32,
    /// Raw texture alpha times vertex alpha; values at or below this threshold are holes.
    pub alpha_cutoff: f32,
}
impl ObliqueMesh2d {
    pub fn new(geometry: Arc<ObliqueGeometry>, image: Handle<ImageAsset>) -> Self {
        Self {
            geometry,
            image,
            base_height: 0.0,
            height_scale: 1.0,
            alpha_cutoff: 0.5,
        }
    }
}
struct Draw {
    id: u64,
    mesh: ObliqueMesh2d,
    transform: Mat4,
    bounds: (Vec3, Vec3),
}
#[derive(Default)]
pub struct ExtractedObliqueMeshes(Vec<Draw>);
impl ExtractedObliqueMeshes {
    pub(crate) fn bounds(&self) -> impl Iterator<Item = (Vec3, Vec3)> + '_ {
        self.0.iter().map(|m| m.bounds)
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Extract before sprites so oblique frames receive proxy geometry even when lighting is off.
pub fn extract_oblique_meshes(world: &World, resources: &Resources, render_world: &mut Resources) {
    let mut extracted = render_world
        .remove::<ExtractedObliqueMeshes>()
        .unwrap_or_default();
    extracted.0.clear();
    let alpha = resources.get::<Time>().map_or(1.0, Time::fixed_alpha);
    for (e, mesh, t, prev, g, parent, vis, inherited) in world
        .query::<(
            Entity,
            &ObliqueMesh2d,
            Option<&Transform>,
            Option<&PreviousTransform>,
            Option<&GlobalTransform>,
            Option<&Parent>,
            Option<&Visibility>,
            Option<&InheritedVisibility>,
        )>()
        .iter()
    {
        if vis.is_some_and(|v| !v.visible)
            || inherited.is_some_and(|v| !v.0)
            || !mesh.height_scale.is_finite()
            || !mesh.base_height.is_finite()
            || !mesh.alpha_cutoff.is_finite()
        {
            continue;
        }
        let transform = interpolated_world_matrix(t, prev, g, parent, alpha);
        if transform.is_finite() {
            let (min, max) = (mesh.geometry.min, mesh.geometry.max);
            let mut lo = Vec2::splat(f32::INFINITY);
            let mut hi = Vec2::splat(f32::NEG_INFINITY);
            for x in [min.x, max.x] {
                for y in [min.y, max.y] {
                    let xy = transform.transform_point3(Vec3::new(x, y, 0.0)).truncate();
                    lo = lo.min(xy);
                    hi = hi.max(xy);
                }
            }
            let h0 = mesh.base_height + min.z * mesh.height_scale;
            let h1 = mesh.base_height + max.z * mesh.height_scale;
            if !lo.is_finite() || !hi.is_finite() || !h0.is_finite() || !h1.is_finite() {
                continue;
            }
            extracted.0.push(Draw {
                bounds: (lo.extend(h0.min(h1)), hi.extend(h0.max(h1))),
                id: e.to_bits().get(),
                mesh: mesh.clone(),
                transform,
            });
        }
    }
    if !extracted.is_empty() {
        extracted.0.sort_unstable_by_key(|m| m.id);
        render_world.insert(extracted);
    }
}
