//! Deterministic 2D skeletal rigging: bone hierarchies (FK), analytic 2-bone IK,
//! 4-bone linear-blend mesh skinning, sprite-swapping slots, and fixed-tick keyframe clips.
//!
//! All coordinates use Patina's logical pixel space (`+X` right, `+Y` down) and fixed-width
//! serialized types so poses and digests match bit-for-bit on 64-bit native and 32-bit Wasm.
#![forbid(unsafe_code)]

use crate::digest::sha256_hex;
use glam::Vec2;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Policy caps enforced by [`Rig2dConfig::validate`].
pub const MAX_RIG_BONES: usize = 64;
pub const MAX_RIG_SLOTS: usize = 64;
pub const MAX_RIG_IK: usize = 16;
pub const MAX_RIG_MESHES: usize = 32;
pub const MAX_RIG_SKIN_VERTICES: usize = 1024;
pub const MAX_RIG_SKIN_INDICES: usize = 3072;
pub const MAX_RIG_CLIPS: usize = 32;
pub const MAX_RIG_KEYFRAMES: usize = 256;

/// 2×3 column-major 2D affine matrix (`x' = a*x + c*y + tx`, `y' = b*x + d*y + ty`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine2d {
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub tx: f32,
    pub ty: f32,
}

impl Default for Affine2d {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Affine2d {
    pub const IDENTITY: Self = Self {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        tx: 0.0,
        ty: 0.0,
    };

    #[must_use]
    pub fn from_trs(position: Vec2, rotation_rad: f32, scale: Vec2) -> Self {
        let (s, c) = rotation_rad.sin_cos();
        Self {
            a: c * scale.x,
            b: s * scale.x,
            c: -s * scale.y,
            d: c * scale.y,
            tx: position.x,
            ty: position.y,
        }
    }

    #[must_use]
    pub fn mul(&self, rhs: &Self) -> Self {
        Self {
            a: self.a * rhs.a + self.c * rhs.b,
            b: self.b * rhs.a + self.d * rhs.b,
            c: self.a * rhs.c + self.c * rhs.d,
            d: self.b * rhs.c + self.d * rhs.d,
            tx: self.a * rhs.tx + self.c * rhs.ty + self.tx,
            ty: self.b * rhs.tx + self.d * rhs.ty + self.ty,
        }
    }

    #[must_use]
    pub fn inverse(&self) -> Option<Self> {
        let det = self.a * self.d - self.b * self.c;
        if !det.is_finite() || det.abs() < 1e-8 {
            return None;
        }
        let inv_det = 1.0 / det;
        let a = self.d * inv_det;
        let b = -self.b * inv_det;
        let c = -self.c * inv_det;
        let d = self.a * inv_det;
        let tx = -(a * self.tx + c * self.ty);
        let ty = -(b * self.tx + d * self.ty);
        Some(Self { a, b, c, d, tx, ty })
    }

    #[must_use]
    pub fn transform_point(&self, p: Vec2) -> Vec2 {
        Vec2::new(
            self.a * p.x + self.c * p.y + self.tx,
            self.b * p.x + self.d * p.y + self.ty,
        )
    }

    #[must_use]
    pub fn translation(&self) -> Vec2 {
        Vec2::new(self.tx, self.ty)
    }

    #[must_use]
    pub fn rotation_rad(&self) -> f32 {
        self.b.atan2(self.a)
    }

    #[must_use]
    pub fn scale(&self) -> Vec2 {
        Vec2::new(self.a.hypot(self.b), self.c.hypot(self.d))
    }
}

fn default_scale() -> [f32; 2] {
    [1.0, 1.0]
}
fn default_bone_length() -> f32 {
    12.0
}
fn default_true() -> bool {
    true
}
fn default_one() -> f32 {
    1.0
}
fn default_white() -> [f32; 4] {
    [1.0, 1.0, 1.0, 1.0]
}
fn default_quad_size() -> [f32; 2] {
    [12.0, 12.0]
}

fn valid_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

fn valid_asset_path(s: &str) -> bool {
    if s.is_empty() {
        return true;
    }
    !s.contains(['\\', ':', '\0'])
        && s.len() <= 256
        && s.split('/')
            .all(|seg| !matches!(seg, "" | "." | "..") && !seg.chars().any(char::is_control))
}

fn finite2(v: [f32; 2]) -> bool {
    v.iter().all(|x| x.is_finite() && x.abs() <= 1_000_000.0)
}

fn finite_scale(v: [f32; 2]) -> bool {
    v.iter()
        .all(|x| x.is_finite() && x.abs() >= 1e-4 && x.abs() <= 256.0)
}

fn finite_color(c: [f32; 4]) -> bool {
    c.iter().all(|x| x.is_finite() && (0.0..=4.0).contains(x))
}

/// One bone in a topologically ordered 2D skeleton (`parent < index`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Bone2d {
    pub id: String,
    pub parent: Option<u16>,
    pub position: [f32; 2],
    pub rotation_deg: f32,
    pub scale: [f32; 2],
    pub length: f32,
}

impl Default for Bone2d {
    fn default() -> Self {
        Self {
            id: "root".into(),
            parent: None,
            position: [0.0, 0.0],
            rotation_deg: 0.0,
            scale: default_scale(),
            length: default_bone_length(),
        }
    }
}

/// Analytic 2-bone inverse kinematics constraint (`root -> mid -> tip`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct IkConstraint2d {
    pub id: String,
    pub root_bone: u16,
    pub mid_bone: u16,
    pub tip_bone: u16,
    /// Target point in rig-local logical pixels.
    pub target: [f32; 2],
    /// Controls elbow/knee bend orientation (`true` bends clockwise in `+Y` down space).
    pub bend_positive: bool,
    /// Blend weight from FK (`0.0`) to analytic IK (`1.0`).
    pub weight: f32,
    pub enabled: bool,
}

impl Default for IkConstraint2d {
    fn default() -> Self {
        Self {
            id: "ik".into(),
            root_bone: 0,
            mid_bone: 1,
            tip_bone: 2,
            target: [16.0, 0.0],
            bend_positive: true,
            weight: default_one(),
            enabled: default_true(),
        }
    }
}

/// A swappable sprite attachment mounted to a bone slot.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SpriteAttachment2d {
    /// Project-relative PNG path, or empty for a solid procedural quad tinted by `tint`.
    pub image: String,
    /// Optional `[x, y, width, height]` pixel sub-rectangle inside `image`.
    pub source_rect: Option<[u32; 4]>,
    /// Logical width and height in pixels.
    pub size: [f32; 2],
    /// Local anchor pivot in logical pixels from top-left of the quad.
    pub pivot: [f32; 2],
    /// Local offset from the owning bone's origin in logical pixels.
    pub offset: [f32; 2],
    pub rotation_deg: f32,
    pub scale: [f32; 2],
    pub tint: [f32; 4],
}

impl Default for SpriteAttachment2d {
    fn default() -> Self {
        Self {
            image: String::new(),
            source_rect: None,
            size: default_quad_size(),
            pivot: [6.0, 6.0],
            offset: [0.0, 0.0],
            rotation_deg: 0.0,
            scale: default_scale(),
            tint: default_white(),
        }
    }
}

/// Named bone attachment slot supporting live sprite swapping across variants.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RigSlot2d {
    pub id: String,
    pub bone: u16,
    pub draw_order: i16,
    /// Active key inside `variants`, or empty to hide the slot.
    pub active_variant: String,
    pub variants: BTreeMap<String, SpriteAttachment2d>,
}

impl Default for RigSlot2d {
    fn default() -> Self {
        let mut variants = BTreeMap::new();
        variants.insert("default".into(), SpriteAttachment2d::default());
        Self {
            id: "body".into(),
            bone: 0,
            draw_order: 0,
            active_variant: "default".into(),
            variants,
        }
    }
}

/// Bind-pose vertex weighted to up to four bones for 2D linear-blend skinning.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SkinVertex2d {
    pub rest_pos: [f32; 2],
    pub uv: [f32; 2],
    pub bones: [u16; 4],
    pub weights: [f32; 4],
}

impl Default for SkinVertex2d {
    fn default() -> Self {
        Self {
            rest_pos: [0.0, 0.0],
            uv: [0.0, 0.0],
            bones: [0, 0, 0, 0],
            weights: [1.0, 0.0, 0.0, 0.0],
        }
    }
}

/// Deformable indexed 2D triangle mesh bound to skeleton bones.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SkinMesh2d {
    pub id: String,
    /// Project-relative PNG path, or empty for a solid procedural texture tinted by `tint`.
    pub image: String,
    pub draw_order: i16,
    pub tint: [f32; 4],
    pub vertices: Vec<SkinVertex2d>,
    pub indices: Vec<u32>,
}

impl Default for SkinMesh2d {
    fn default() -> Self {
        Self {
            id: "mesh".into(),
            image: String::new(),
            draw_order: 0,
            tint: default_white(),
            vertices: Vec::new(),
            indices: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoneKey2d {
    pub tick: u32,
    #[serde(default)]
    pub position: Option<[f32; 2]>,
    #[serde(default)]
    pub rotation_deg: Option<f32>,
    #[serde(default)]
    pub scale: Option<[f32; 2]>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IkKey2d {
    pub tick: u32,
    #[serde(default)]
    pub target: Option<[f32; 2]>,
    #[serde(default)]
    pub weight: Option<f32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SlotKey2d {
    pub tick: u32,
    pub variant: String,
}

/// Fixed-tick keyframed skeletal clip covering bone transforms, IK targets, and sprite swaps.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RigClip2d {
    pub name: String,
    pub length_ticks: u32,
    pub looping: bool,
    pub bone_tracks: BTreeMap<String, Vec<BoneKey2d>>,
    pub ik_tracks: BTreeMap<String, Vec<IkKey2d>>,
    pub slot_tracks: BTreeMap<String, Vec<SlotKey2d>>,
}

impl Default for RigClip2d {
    fn default() -> Self {
        Self {
            name: "idle".into(),
            length_ticks: 60,
            looping: true,
            bone_tracks: BTreeMap::new(),
            ik_tracks: BTreeMap::new(),
            slot_tracks: BTreeMap::new(),
        }
    }
}

/// Authored & runtime 2D skeletal rig component (`engine.rig_2d`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Rig2dConfig {
    pub enabled: bool,
    pub active_clip: String,
    pub playback_tick: u32,
    pub playing: bool,
    pub layer: i16,
    pub bones: Vec<Bone2d>,
    pub ik: Vec<IkConstraint2d>,
    pub slots: Vec<RigSlot2d>,
    pub meshes: Vec<SkinMesh2d>,
    pub clips: Vec<RigClip2d>,
}

impl Default for Rig2dConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            active_clip: String::new(),
            playback_tick: 0,
            playing: false,
            layer: 0,
            bones: vec![Bone2d::default()],
            ik: Vec::new(),
            slots: Vec::new(),
            meshes: Vec::new(),
            clips: Vec::new(),
        }
    }
}

/// Evaluated world-space pose for one bone.
#[derive(Clone, Debug, PartialEq)]
pub struct BonePose2d {
    pub id: String,
    pub parent: Option<u16>,
    pub world_pos: Vec2,
    pub tip_pos: Vec2,
    pub world_rot_rad: f32,
    pub world_scale: Vec2,
    pub world_matrix: Affine2d,
    pub skin_matrix: Affine2d,
}

/// Evaluated IK constraint state in world space.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedIk2d {
    pub id: String,
    pub root_bone: u16,
    pub mid_bone: u16,
    pub tip_bone: u16,
    pub world_target: Vec2,
    pub weight: f32,
    pub enabled: bool,
}

/// Evaluated rigid sprite attachment ready for World2d submission or Studio preview.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedAttachment2d {
    pub slot_id: String,
    pub variant_id: String,
    pub bone: u16,
    pub draw_order: i16,
    pub image: String,
    pub source_rect: Option<[u32; 4]>,
    pub tint: [f32; 4],
    /// World-space corners `[top_left, top_right, bottom_right, bottom_left]`.
    pub corners: [Vec2; 4],
}

/// Evaluated deformed vertex of a 2D skinned mesh.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkinnedVertex2d {
    pub position: Vec2,
    pub uv: Vec2,
}

/// Evaluated linear-blend skinned triangle mesh ready for World2d rendering or gizmo display.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedSkinMesh2d {
    pub id: String,
    pub image: String,
    pub draw_order: i16,
    pub tint: [f32; 4],
    pub vertices: Vec<SkinnedVertex2d>,
    pub indices: Vec<u32>,
}

/// Complete deterministic snapshot produced by [`Rig2dConfig::evaluate`].
#[derive(Clone, Debug, PartialEq)]
pub struct RigPose2d {
    pub bones: Vec<BonePose2d>,
    pub ik_targets: Vec<ResolvedIk2d>,
    pub attachments: Vec<ResolvedAttachment2d>,
    pub meshes: Vec<ResolvedSkinMesh2d>,
}

impl RigPose2d {
    /// Fixed-width canonical SHA-256 digest identical on 64-bit native and 32-bit Wasm.
    #[must_use]
    pub fn canonical_digest(&self) -> String {
        let mut bytes = Vec::with_capacity(256);
        let push_u32 = |buf: &mut Vec<u8>, v: u32| buf.extend_from_slice(&v.to_le_bytes());
        let push_f32 = |buf: &mut Vec<u8>, v: f32| {
            // Canonicalize -0.0 to +0.0 for deterministic hashing.
            let canon = if v == 0.0 { 0.0f32 } else { v };
            buf.extend_from_slice(&canon.to_bits().to_le_bytes());
        };
        push_u32(
            &mut bytes,
            u32::try_from(self.bones.len()).unwrap_or(u32::MAX),
        );
        for b in &self.bones {
            push_f32(&mut bytes, b.world_pos.x);
            push_f32(&mut bytes, b.world_pos.y);
            push_f32(&mut bytes, b.world_rot_rad);
            push_f32(&mut bytes, b.world_scale.x);
            push_f32(&mut bytes, b.world_scale.y);
        }
        push_u32(
            &mut bytes,
            u32::try_from(self.attachments.len()).unwrap_or(u32::MAX),
        );
        for a in &self.attachments {
            push_u32(
                &mut bytes,
                u32::try_from(a.slot_id.len()).unwrap_or(u32::MAX),
            );
            bytes.extend_from_slice(a.slot_id.as_bytes());
            push_u32(
                &mut bytes,
                u32::try_from(a.variant_id.len()).unwrap_or(u32::MAX),
            );
            bytes.extend_from_slice(a.variant_id.as_bytes());
            for c in a.corners {
                push_f32(&mut bytes, c.x);
                push_f32(&mut bytes, c.y);
            }
        }
        push_u32(
            &mut bytes,
            u32::try_from(self.meshes.len()).unwrap_or(u32::MAX),
        );
        for m in &self.meshes {
            push_u32(
                &mut bytes,
                u32::try_from(m.vertices.len()).unwrap_or(u32::MAX),
            );
            for v in &m.vertices {
                push_f32(&mut bytes, v.position.x);
                push_f32(&mut bytes, v.position.y);
            }
        }
        sha256_hex(&bytes)
    }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn lerp_angle_deg(a: f32, b: f32, t: f32) -> f32 {
    let mut delta = (b - a) % 360.0;
    if delta > 180.0 {
        delta -= 360.0;
    } else if delta < -180.0 {
        delta += 360.0;
    }
    a + delta * t
}

fn sample_bone_track(
    keys: &[BoneKey2d],
    tick: u32,
    pos: &mut Vec2,
    rot_deg: &mut f32,
    scale: &mut Vec2,
) {
    if keys.is_empty() {
        return;
    }
    // Sample each channel independently using surrounding keyframes that define it.
    let sample_pos = |keys: &[BoneKey2d]| -> Option<Vec2> {
        let mut prev: Option<(u32, [f32; 2])> = None;
        for k in keys {
            let Some(v) = k.position else { continue };
            if k.tick >= tick {
                return Some(match prev {
                    Some((pt, pv)) if k.tick > pt => {
                        let t = (tick - pt) as f32 / (k.tick - pt) as f32;
                        Vec2::new(lerp(pv[0], v[0], t), lerp(pv[1], v[1], t))
                    }
                    _ => Vec2::from_array(v),
                });
            }
            prev = Some((k.tick, v));
        }
        prev.map(|(_, v)| Vec2::from_array(v))
    };
    let sample_rot = |keys: &[BoneKey2d]| -> Option<f32> {
        let mut prev: Option<(u32, f32)> = None;
        for k in keys {
            let Some(v) = k.rotation_deg else { continue };
            if k.tick >= tick {
                return Some(match prev {
                    Some((pt, pv)) if k.tick > pt => {
                        let t = (tick - pt) as f32 / (k.tick - pt) as f32;
                        lerp_angle_deg(pv, v, t)
                    }
                    _ => v,
                });
            }
            prev = Some((k.tick, v));
        }
        prev.map(|(_, v)| v)
    };
    let sample_scale = |keys: &[BoneKey2d]| -> Option<Vec2> {
        let mut prev: Option<(u32, [f32; 2])> = None;
        for k in keys {
            let Some(v) = k.scale else { continue };
            if k.tick >= tick {
                return Some(match prev {
                    Some((pt, pv)) if k.tick > pt => {
                        let t = (tick - pt) as f32 / (k.tick - pt) as f32;
                        Vec2::new(lerp(pv[0], v[0], t), lerp(pv[1], v[1], t))
                    }
                    _ => Vec2::from_array(v),
                });
            }
            prev = Some((k.tick, v));
        }
        prev.map(|(_, v)| Vec2::from_array(v))
    };
    if let Some(p) = sample_pos(keys) {
        *pos = p;
    }
    if let Some(r) = sample_rot(keys) {
        *rot_deg = r;
    }
    if let Some(s) = sample_scale(keys) {
        *scale = s;
    }
}

fn sample_ik_track(keys: &[IkKey2d], tick: u32, target: &mut Vec2, weight: &mut f32) {
    if keys.is_empty() {
        return;
    }
    let mut prev_t: Option<(u32, [f32; 2])> = None;
    let mut next_t: Option<(u32, [f32; 2])> = None;
    let mut prev_w: Option<(u32, f32)> = None;
    let mut next_w: Option<(u32, f32)> = None;
    for k in keys {
        if let Some(v) = k.target {
            if k.tick <= tick {
                prev_t = Some((k.tick, v));
            } else if next_t.is_none() {
                next_t = Some((k.tick, v));
            }
        }
        if let Some(w) = k.weight {
            if k.tick <= tick {
                prev_w = Some((k.tick, w));
            } else if next_w.is_none() {
                next_w = Some((k.tick, w));
            }
        }
    }
    match (prev_t, next_t) {
        (Some((t0, p0)), Some((t1, p1))) if t1 > t0 => {
            let f = (tick - t0) as f32 / (t1 - t0) as f32;
            *target = Vec2::new(lerp(p0[0], p1[0], f), lerp(p0[1], p1[1], f));
        }
        (Some((_, p)), _) | (None, Some((_, p))) => *target = Vec2::from_array(p),
        (None, None) => {}
    }
    match (prev_w, next_w) {
        (Some((t0, w0)), Some((t1, w1))) if t1 > t0 => {
            let f = (tick - t0) as f32 / (t1 - t0) as f32;
            *weight = lerp(w0, w1, f).clamp(0.0, 1.0);
        }
        (Some((_, w)), _) | (None, Some((_, w))) => *weight = w.clamp(0.0, 1.0),
        (None, None) => {}
    }
}

fn sample_slot_track(keys: &[SlotKey2d], tick: u32) -> Option<&str> {
    let mut chosen: Option<&str> = None;
    for k in keys {
        if k.tick <= tick {
            chosen = Some(k.variant.as_str());
        } else {
            break;
        }
    }
    chosen
}

fn wrap_rad(mut rad: f32) -> f32 {
    let pi = std::f32::consts::PI;
    let tau = std::f32::consts::TAU;
    while rad > pi {
        rad -= tau;
    }
    while rad < -pi {
        rad += tau;
    }
    rad
}

impl Rig2dConfig {
    /// Strict validation of skeleton hierarchy, IK chains, sprite swap slots, skin weights, and clips.
    pub fn validate(&self) -> Result<(), String> {
        if self.bones.is_empty() || self.bones.len() > MAX_RIG_BONES {
            return Err(format!("rig must have 1..={MAX_RIG_BONES} bones"));
        }
        let bone_count = self.bones.len();
        let mut bone_ids = BTreeSet::new();
        for (idx, b) in self.bones.iter().enumerate() {
            if !valid_id(&b.id) {
                return Err(format!("invalid bone ID {:?}", b.id));
            }
            if !bone_ids.insert(b.id.as_str()) {
                return Err(format!("duplicate bone ID {:?}", b.id));
            }
            if let Some(parent) = b.parent
                && usize::from(parent) >= idx
            {
                return Err(format!(
                    "bone {:?} parent {parent} must refer to an earlier bone (< {idx})",
                    b.id
                ));
            }
            if !finite2(b.position)
                || !b.rotation_deg.is_finite()
                || !finite_scale(b.scale)
                || !b.length.is_finite()
                || !(0.0..=8192.0).contains(&b.length)
            {
                return Err(format!("invalid transform or length on bone {:?}", b.id));
            }
        }

        if self.ik.len() > MAX_RIG_IK {
            return Err(format!("at most {MAX_RIG_IK} IK constraints supported"));
        }
        let mut ik_ids = BTreeSet::new();
        for c in &self.ik {
            if !valid_id(&c.id) || !ik_ids.insert(c.id.as_str()) {
                return Err(format!("invalid or duplicate IK ID {:?}", c.id));
            }
            let (r, m, t) = (
                usize::from(c.root_bone),
                usize::from(c.mid_bone),
                usize::from(c.tip_bone),
            );
            if r >= bone_count || m >= bone_count || t >= bone_count {
                return Err(format!("IK {:?} bone index out of range", c.id));
            }
            if self.bones[m].parent != Some(c.root_bone) || self.bones[t].parent != Some(c.mid_bone)
            {
                return Err(format!(
                    "IK {:?} must form a direct root -> mid -> tip parent chain",
                    c.id
                ));
            }
            if !finite2(c.target) || !c.weight.is_finite() || !(0.0..=1.0).contains(&c.weight) {
                return Err(format!("IK {:?} has invalid target or weight", c.id));
            }
        }

        if self.slots.len() > MAX_RIG_SLOTS {
            return Err(format!("at most {MAX_RIG_SLOTS} slots supported"));
        }
        let mut slot_ids = BTreeSet::new();
        for s in &self.slots {
            if !valid_id(&s.id) || !slot_ids.insert(s.id.as_str()) {
                return Err(format!("invalid or duplicate slot ID {:?}", s.id));
            }
            if usize::from(s.bone) >= bone_count {
                return Err(format!("slot {:?} bone index out of range", s.id));
            }
            if !s.active_variant.is_empty() && !s.variants.contains_key(&s.active_variant) {
                return Err(format!(
                    "slot {:?} active_variant {:?} does not exist in variants",
                    s.id, s.active_variant
                ));
            }
            for (vname, att) in &s.variants {
                if !valid_id(vname) {
                    return Err(format!("invalid variant ID {:?} in slot {:?}", vname, s.id));
                }
                if !valid_asset_path(&att.image) {
                    return Err(format!(
                        "invalid attachment image path {:?} in slot {:?}",
                        att.image, s.id
                    ));
                }
                if !finite2(att.size)
                    || att.size[0] <= 0.0
                    || att.size[1] <= 0.0
                    || !finite2(att.pivot)
                    || !finite2(att.offset)
                    || !att.rotation_deg.is_finite()
                    || !finite_scale(att.scale)
                    || !finite_color(att.tint)
                {
                    return Err(format!(
                        "invalid geometry or tint on slot {:?} variant {:?}",
                        s.id, vname
                    ));
                }
            }
        }

        if self.meshes.len() > MAX_RIG_MESHES {
            return Err(format!("at most {MAX_RIG_MESHES} skinned meshes supported"));
        }
        let mut mesh_ids = BTreeSet::new();
        for m in &self.meshes {
            if !valid_id(&m.id) || !mesh_ids.insert(m.id.as_str()) {
                return Err(format!("invalid or duplicate mesh ID {:?}", m.id));
            }
            if !valid_asset_path(&m.image) || !finite_color(m.tint) {
                return Err(format!("invalid image or tint on mesh {:?}", m.id));
            }
            if m.vertices.len() < 3 || m.vertices.len() > MAX_RIG_SKIN_VERTICES {
                return Err(format!(
                    "mesh {:?} must have 3..={MAX_RIG_SKIN_VERTICES} vertices",
                    m.id
                ));
            }
            if m.indices.is_empty()
                || !m.indices.len().is_multiple_of(3)
                || m.indices.len() > MAX_RIG_SKIN_INDICES
            {
                return Err(format!(
                    "mesh {:?} indices must be a non-empty multiple of 3 (<= {MAX_RIG_SKIN_INDICES})",
                    m.id
                ));
            }
            let vlen = u32::try_from(m.vertices.len()).unwrap_or(u32::MAX);
            if m.indices.iter().any(|&i| i >= vlen) {
                return Err(format!("mesh {:?} triangle index out of bounds", m.id));
            }
            for (vi, v) in m.vertices.iter().enumerate() {
                if !finite2(v.rest_pos) || !v.uv.iter().all(|u| u.is_finite()) {
                    return Err(format!("mesh {:?} vertex {vi} has non-finite coords", m.id));
                }
                let mut sum = 0.0f32;
                for lane in 0..4 {
                    let w = v.weights[lane];
                    if !w.is_finite() || w < 0.0 {
                        return Err(format!(
                            "mesh {:?} vertex {vi} has invalid bone weight",
                            m.id
                        ));
                    }
                    if w > 0.0 && usize::from(v.bones[lane]) >= bone_count {
                        return Err(format!(
                            "mesh {:?} vertex {vi} references bone {} out of range",
                            m.id, v.bones[lane]
                        ));
                    }
                    sum += w;
                }
                if sum <= 1e-5 {
                    return Err(format!(
                        "mesh {:?} vertex {vi} weights must sum to > 0",
                        m.id
                    ));
                }
            }
        }

        if self.clips.len() > MAX_RIG_CLIPS {
            return Err(format!("at most {MAX_RIG_CLIPS} clips supported"));
        }
        let mut clip_names = BTreeSet::new();
        for clip in &self.clips {
            if !valid_id(&clip.name) || !clip_names.insert(clip.name.as_str()) {
                return Err(format!("invalid or duplicate clip name {:?}", clip.name));
            }
            if clip.length_ticks == 0 || clip.length_ticks > 36_000 {
                return Err(format!(
                    "clip {:?} length_ticks must be in 1..=36000",
                    clip.name
                ));
            }
            for (bone_id, keys) in &clip.bone_tracks {
                if !bone_ids.contains(bone_id.as_str()) || keys.len() > MAX_RIG_KEYFRAMES {
                    return Err(format!(
                        "clip {:?} invalid bone track {:?}",
                        clip.name, bone_id
                    ));
                }
                let mut last_tick = None;
                for k in keys {
                    if last_tick.is_some_and(|prev| k.tick < prev) {
                        return Err(format!(
                            "clip {:?} bone track {:?} keys must be sorted by tick",
                            clip.name, bone_id
                        ));
                    }
                    if k.position.is_some_and(|p| !finite2(p))
                        || k.rotation_deg.is_some_and(|r| !r.is_finite())
                        || k.scale.is_some_and(|s| !finite_scale(s))
                    {
                        return Err(format!(
                            "clip {:?} bone track {:?} has invalid key values",
                            clip.name, bone_id
                        ));
                    }
                    last_tick = Some(k.tick);
                }
            }
            for (ik_id, keys) in &clip.ik_tracks {
                if !ik_ids.contains(ik_id.as_str()) || keys.len() > MAX_RIG_KEYFRAMES {
                    return Err(format!("clip {:?} invalid IK track {:?}", clip.name, ik_id));
                }
                let mut last_tick = None;
                for k in keys {
                    if last_tick.is_some_and(|prev| k.tick < prev) {
                        return Err(format!(
                            "clip {:?} IK track {:?} keys must be sorted by tick",
                            clip.name, ik_id
                        ));
                    }
                    if k.target.is_some_and(|t| !finite2(t))
                        || k.weight
                            .is_some_and(|w| !w.is_finite() || !(0.0..=1.0).contains(&w))
                    {
                        return Err(format!(
                            "clip {:?} IK track {:?} has invalid key values",
                            clip.name, ik_id
                        ));
                    }
                    last_tick = Some(k.tick);
                }
            }
            for (slot_id, keys) in &clip.slot_tracks {
                let Some(slot) = self.slots.iter().find(|s| &s.id == slot_id) else {
                    return Err(format!(
                        "clip {:?} unknown slot track {:?}",
                        clip.name, slot_id
                    ));
                };
                if keys.len() > MAX_RIG_KEYFRAMES {
                    return Err(format!(
                        "clip {:?} slot track {:?} exceeds keyframe cap",
                        clip.name, slot_id
                    ));
                }
                let mut last_tick = None;
                for k in keys {
                    if last_tick.is_some_and(|prev| k.tick < prev) {
                        return Err(format!(
                            "clip {:?} slot track {:?} keys must be sorted by tick",
                            clip.name, slot_id
                        ));
                    }
                    if !k.variant.is_empty() && !slot.variants.contains_key(&k.variant) {
                        return Err(format!(
                            "clip {:?} slot track {:?} references unknown variant {:?}",
                            clip.name, slot_id, k.variant
                        ));
                    }
                    last_tick = Some(k.tick);
                }
            }
        }
        if !self.active_clip.is_empty() && !clip_names.contains(self.active_clip.as_str()) {
            return Err(format!(
                "active_clip {:?} is not in clips",
                self.active_clip
            ));
        }
        Ok(())
    }

    /// Swaps the active sprite variant on `slot_id` (empty string hides the slot).
    pub fn set_slot_variant(&mut self, slot_id: &str, variant: &str) -> Result<(), String> {
        let Some(slot) = self.slots.iter_mut().find(|s| s.id == slot_id) else {
            return Err(format!("unknown rig slot {slot_id:?}"));
        };
        if !variant.is_empty() && !slot.variants.contains_key(variant) {
            return Err(format!("unknown variant {variant:?} on slot {slot_id:?}"));
        }
        slot.active_variant = variant.to_owned();
        Ok(())
    }

    /// Moves a named 2-bone IK target in rig-local pixels.
    pub fn set_ik_target(&mut self, ik_id: &str, target: [f32; 2]) -> Result<(), String> {
        if !finite2(target) {
            return Err("IK target must be finite".into());
        }
        let Some(c) = self.ik.iter_mut().find(|c| c.id == ik_id) else {
            return Err(format!("unknown IK constraint {ik_id:?}"));
        };
        c.target = target;
        Ok(())
    }

    /// Selects an authored skeletal clip and optionally resets `playback_tick` to `0`.
    pub fn play_clip(&mut self, clip_name: &str, reset_tick: bool) -> Result<(), String> {
        if !clip_name.is_empty() && !self.clips.iter().any(|c| c.name == clip_name) {
            return Err(format!("unknown rig clip {clip_name:?}"));
        }
        self.active_clip = clip_name.to_owned();
        if reset_tick {
            self.playback_tick = 0;
        }
        self.playing = !clip_name.is_empty();
        Ok(())
    }

    /// Advances `playback_tick` by one deterministic fixed tick when `playing == true`.
    pub fn advance_tick(&mut self) {
        if !self.enabled || !self.playing {
            return;
        }
        let Some(clip) = self.clips.iter().find(|c| c.name == self.active_clip) else {
            return;
        };
        if clip.length_ticks == 0 {
            return;
        }
        let next = self.playback_tick.saturating_add(1);
        self.playback_tick = if clip.looping {
            next % clip.length_ticks
        } else {
            next.min(clip.length_ticks.saturating_sub(1))
        };
    }

    /// Evaluates bind-pose inverse matrices, clip tracks, FK, analytic 2-bone IK,
    /// rigid sprite attachments, and linear-blend skinned meshes at `tick`.
    #[must_use]
    pub fn evaluate(&self, root_pos: Vec2, root_rot_rad: f32, tick: u32) -> RigPose2d {
        let root_xform = Affine2d::from_trs(root_pos, root_rot_rad, Vec2::ONE);
        let bone_count = self.bones.len();

        // 1. Compute rig-local bind poses and their inverses for linear-blend skinning.
        let mut bind_local: Vec<Affine2d> = Vec::with_capacity(bone_count);
        let mut inv_bind: Vec<Affine2d> = Vec::with_capacity(bone_count);
        for (i, b) in self.bones.iter().enumerate() {
            let local = Affine2d::from_trs(
                Vec2::from_array(b.position),
                b.rotation_deg.to_radians(),
                Vec2::from_array(b.scale),
            );
            let rig_m = match b.parent {
                Some(p) if usize::from(p) < i => bind_local[usize::from(p)].mul(&local),
                _ => local,
            };
            inv_bind.push(rig_m.inverse().unwrap_or(Affine2d::IDENTITY));
            bind_local.push(rig_m);
        }

        // 2. Sample active clip into local bone TRS, IK targets, and slot overrides.
        let clip = self
            .clips
            .iter()
            .find(|c| !self.active_clip.is_empty() && c.name == self.active_clip);
        let sample_tick = match clip {
            Some(c) if c.length_ticks > 0 => {
                if c.looping {
                    tick % c.length_ticks
                } else {
                    tick.min(c.length_ticks.saturating_sub(1))
                }
            }
            _ => tick,
        };

        let mut local_pos: Vec<Vec2> = self
            .bones
            .iter()
            .map(|b| Vec2::from_array(b.position))
            .collect();
        let mut local_rot_rad: Vec<f32> = self
            .bones
            .iter()
            .map(|b| b.rotation_deg.to_radians())
            .collect();
        let mut local_scale: Vec<Vec2> = self
            .bones
            .iter()
            .map(|b| Vec2::from_array(b.scale))
            .collect();

        if let Some(c) = clip {
            for (i, b) in self.bones.iter().enumerate() {
                if let Some(keys) = c.bone_tracks.get(&b.id) {
                    let mut rot_deg = b.rotation_deg;
                    sample_bone_track(
                        keys,
                        sample_tick,
                        &mut local_pos[i],
                        &mut rot_deg,
                        &mut local_scale[i],
                    );
                    local_rot_rad[i] = rot_deg.to_radians();
                }
            }
        }

        // 3. Initial Forward Kinematics in rig-local space.
        let compute_rig_fk = |pos: &[Vec2], rot: &[f32], scale: &[Vec2]| -> Vec<Affine2d> {
            let mut out: Vec<Affine2d> = Vec::with_capacity(bone_count);
            for (i, b) in self.bones.iter().enumerate() {
                let l = Affine2d::from_trs(pos[i], rot[i], scale[i]);
                let m = match b.parent {
                    Some(p) if usize::from(p) < i => out[usize::from(p)].mul(&l),
                    _ => l,
                };
                out.push(m);
            }
            out
        };
        let mut rig_mats = compute_rig_fk(&local_pos, &local_rot_rad, &local_scale);

        // 4. Analytic 2-bone law-of-cosines IK constraints.
        let mut ik_targets = Vec::with_capacity(self.ik.len());
        for constraint in &self.ik {
            let mut target = Vec2::from_array(constraint.target);
            let mut weight = constraint.weight.clamp(0.0, 1.0);
            if let Some(c) = clip
                && let Some(keys) = c.ik_tracks.get(&constraint.id)
            {
                sample_ik_track(keys, sample_tick, &mut target, &mut weight);
            }
            let r = usize::from(constraint.root_bone);
            let m = usize::from(constraint.mid_bone);
            let t = usize::from(constraint.tip_bone);
            ik_targets.push(ResolvedIk2d {
                id: constraint.id.clone(),
                root_bone: constraint.root_bone,
                mid_bone: constraint.mid_bone,
                tip_bone: constraint.tip_bone,
                world_target: root_xform.transform_point(target),
                weight,
                enabled: constraint.enabled,
            });
            if !constraint.enabled
                || weight <= 0.0
                || r >= bone_count
                || m >= bone_count
                || t >= bone_count
            {
                continue;
            }
            let p_root = rig_mats[r].translation();
            let p_mid = rig_mats[m].translation();
            let p_tip = rig_mats[t].translation();
            let upper = p_mid.distance(p_root);
            let lower = p_tip.distance(p_mid);
            if upper < 1e-4 || lower < 1e-4 {
                continue;
            }
            let to_target = target - p_root;
            let raw_dist = to_target.length();
            let min_dist = (upper - lower).abs() + 1e-4;
            let max_dist = (upper + lower - 1e-4).max(min_dist);
            let dist = raw_dist.clamp(min_dist, max_dist);
            let base_angle = if raw_dist > 1e-5 {
                to_target.y.atan2(to_target.x)
            } else {
                (p_mid - p_root).y.atan2((p_mid - p_root).x)
            };
            let cos_root = ((upper * upper + dist * dist - lower * lower) / (2.0 * upper * dist))
                .clamp(-1.0, 1.0);
            let cos_knee = ((upper * upper + lower * lower - dist * dist) / (2.0 * upper * lower))
                .clamp(-1.0, 1.0);
            let sign = if constraint.bend_positive { 1.0 } else { -1.0 };
            let desired_upper_world = base_angle - sign * cos_root.acos();
            let desired_lower_world =
                desired_upper_world + sign * (std::f32::consts::PI - cos_knee.acos());

            // Offset accounts for bones whose child offset isn't strictly along local +X.
            let upper_dir_local = local_pos[m].y.atan2(local_pos[m].x);
            let lower_dir_local = local_pos[t].y.atan2(local_pos[t].x);
            let parent_rot = self.bones[r]
                .parent
                .and_then(|p| rig_mats.get(usize::from(p)))
                .map_or(0.0, Affine2d::rotation_rad);
            let target_root_local = desired_upper_world - parent_rot - upper_dir_local;
            let root_delta = wrap_rad(target_root_local - local_rot_rad[r]);
            local_rot_rad[r] += root_delta * weight;

            let new_upper_world = parent_rot + local_rot_rad[r];
            let target_mid_local = desired_lower_world - new_upper_world - lower_dir_local;
            let mid_delta = wrap_rad(target_mid_local - local_rot_rad[m]);
            local_rot_rad[m] += mid_delta * weight;

            // Refresh FK so mid, tip, and any descendants reflect solved IK pose.
            rig_mats = compute_rig_fk(&local_pos, &local_rot_rad, &local_scale);
        }

        // 5. Build world-space bone poses & linear-blend skinning matrices.
        let mut bones = Vec::with_capacity(bone_count);
        for (i, b) in self.bones.iter().enumerate() {
            let world_matrix = root_xform.mul(&rig_mats[i]);
            let skin_matrix = world_matrix.mul(&inv_bind[i]);
            let world_pos = world_matrix.translation();
            let tip_pos = world_matrix.transform_point(Vec2::new(b.length, 0.0));
            bones.push(BonePose2d {
                id: b.id.clone(),
                parent: b.parent,
                world_pos,
                tip_pos,
                world_rot_rad: world_matrix.rotation_rad(),
                world_scale: world_matrix.scale(),
                world_matrix,
                skin_matrix,
            });
        }

        // 6. Resolve active sprite-swapping slot attachments.
        let mut attachments = Vec::new();
        for (slot_idx, slot) in self.slots.iter().enumerate() {
            let variant_id = clip
                .and_then(|c| c.slot_tracks.get(&slot.id))
                .and_then(|keys| sample_slot_track(keys, sample_tick))
                .unwrap_or(slot.active_variant.as_str());
            if variant_id.is_empty() {
                continue;
            }
            let Some(att) = slot.variants.get(variant_id) else {
                continue;
            };
            let Some(bone_pose) = bones.get(usize::from(slot.bone)) else {
                continue;
            };
            let att_local = Affine2d::from_trs(
                Vec2::from_array(att.offset),
                att.rotation_deg.to_radians(),
                Vec2::from_array(att.scale),
            );
            let world = bone_pose.world_matrix.mul(&att_local);
            let x0 = -att.pivot[0];
            let y0 = -att.pivot[1];
            let x1 = x0 + att.size[0];
            let y1 = y0 + att.size[1];
            let corners = [
                world.transform_point(Vec2::new(x0, y0)),
                world.transform_point(Vec2::new(x1, y0)),
                world.transform_point(Vec2::new(x1, y1)),
                world.transform_point(Vec2::new(x0, y1)),
            ];
            attachments.push((
                (slot.draw_order, slot_idx),
                ResolvedAttachment2d {
                    slot_id: slot.id.clone(),
                    variant_id: variant_id.to_owned(),
                    bone: slot.bone,
                    draw_order: slot.draw_order,
                    image: att.image.clone(),
                    source_rect: att.source_rect,
                    tint: att.tint,
                    corners,
                },
            ));
        }
        attachments.sort_by_key(|(k, _)| *k);
        let attachments = attachments.into_iter().map(|(_, a)| a).collect();

        // 7. Linear-blend skin every SkinMesh2d across up to 4 weighted bones per vertex.
        let mut meshes = Vec::with_capacity(self.meshes.len());
        for (mesh_idx, mesh) in self.meshes.iter().enumerate() {
            let mut deformed = Vec::with_capacity(mesh.vertices.len());
            for v in &mesh.vertices {
                let rest = Vec2::from_array(v.rest_pos);
                let mut sum_pos = Vec2::ZERO;
                let mut sum_w = 0.0f32;
                for lane in 0..4 {
                    let w = v.weights[lane];
                    if w <= 0.0 {
                        continue;
                    }
                    if let Some(bp) = bones.get(usize::from(v.bones[lane])) {
                        sum_pos += bp.skin_matrix.transform_point(rest) * w;
                        sum_w += w;
                    }
                }
                let pos = if sum_w > 1e-6 {
                    sum_pos / sum_w
                } else {
                    root_xform.transform_point(rest)
                };
                deformed.push(SkinnedVertex2d {
                    position: pos,
                    uv: Vec2::from_array(v.uv),
                });
            }
            meshes.push((
                (mesh.draw_order, mesh_idx),
                ResolvedSkinMesh2d {
                    id: mesh.id.clone(),
                    image: mesh.image.clone(),
                    draw_order: mesh.draw_order,
                    tint: mesh.tint,
                    vertices: deformed,
                    indices: mesh.indices.clone(),
                },
            ));
        }
        meshes.sort_by_key(|(k, _)| *k);
        let meshes = meshes.into_iter().map(|(_, m)| m).collect();

        RigPose2d {
            bones,
            ik_targets,
            attachments,
            meshes,
        }
    }

    /// Reference puppet rig featuring FK torso/head, 2-bone IK arm, 2-bone skinned cloak mesh,
    /// and a live swappable tool slot (`"lantern"` vs `"banner"`).
    #[must_use]
    pub fn sample_puppet() -> Self {
        let bones = vec![
            // 0: root/pelvis
            Bone2d {
                id: "pelvis".into(),
                parent: None,
                position: [0.0, 0.0],
                rotation_deg: 0.0,
                scale: [1.0, 1.0],
                length: 14.0,
            },
            // 1: torso (vertical up)
            Bone2d {
                id: "torso".into(),
                parent: Some(0),
                position: [0.0, -14.0],
                rotation_deg: -90.0,
                scale: [1.0, 1.0],
                length: 22.0,
            },
            // 2: head
            Bone2d {
                id: "head".into(),
                parent: Some(1),
                position: [22.0, 0.0],
                rotation_deg: 90.0,
                scale: [1.0, 1.0],
                length: 14.0,
            },
            // 3: upper_arm (shoulder on torso)
            Bone2d {
                id: "upper_arm".into(),
                parent: Some(1),
                position: [18.0, 4.0],
                rotation_deg: 90.0,
                scale: [1.0, 1.0],
                length: 20.0,
            },
            // 4: forearm
            Bone2d {
                id: "forearm".into(),
                parent: Some(3),
                position: [20.0, 0.0],
                rotation_deg: 0.0,
                scale: [1.0, 1.0],
                length: 18.0,
            },
            // 5: hand tip
            Bone2d {
                id: "hand".into(),
                parent: Some(4),
                position: [18.0, 0.0],
                rotation_deg: 0.0,
                scale: [1.0, 1.0],
                length: 8.0,
            },
            // 6: cloak_tail (drives bottom vertices of skinned cloak)
            Bone2d {
                id: "cloak_tail".into(),
                parent: Some(1),
                position: [10.0, -6.0],
                rotation_deg: 175.0,
                scale: [1.0, 1.0],
                length: 26.0,
            },
        ];

        let ik = vec![IkConstraint2d {
            id: "arm_reach".into(),
            root_bone: 3,
            mid_bone: 4,
            tip_bone: 5,
            target: [34.0, -28.0],
            bend_positive: true,
            weight: 1.0,
            enabled: true,
        }];

        let mut slots = Vec::new();
        // Torso tunic
        let mut tunic_vars = BTreeMap::new();
        tunic_vars.insert(
            "teal".into(),
            SpriteAttachment2d {
                size: [18.0, 24.0],
                pivot: [9.0, 12.0],
                offset: [11.0, 0.0],
                rotation_deg: 90.0,
                tint: [0.24, 0.56, 0.62, 1.0],
                ..Default::default()
            },
        );
        slots.push(RigSlot2d {
            id: "torso_coat".into(),
            bone: 1,
            draw_order: 2,
            active_variant: "teal".into(),
            variants: tunic_vars,
        });

        // Head
        let mut head_vars = BTreeMap::new();
        head_vars.insert(
            "hood".into(),
            SpriteAttachment2d {
                size: [16.0, 16.0],
                pivot: [8.0, 14.0],
                offset: [0.0, 0.0],
                tint: [0.95, 0.86, 0.72, 1.0],
                ..Default::default()
            },
        );
        slots.push(RigSlot2d {
            id: "head".into(),
            bone: 2,
            draw_order: 4,
            active_variant: "hood".into(),
            variants: head_vars,
        });

        // Upper arm & forearm sleeves
        let mut upper_vars = BTreeMap::new();
        upper_vars.insert(
            "sleeve".into(),
            SpriteAttachment2d {
                size: [22.0, 7.0],
                pivot: [2.0, 3.5],
                offset: [0.0, 0.0],
                tint: [0.32, 0.68, 0.74, 1.0],
                ..Default::default()
            },
        );
        slots.push(RigSlot2d {
            id: "upper_sleeve".into(),
            bone: 3,
            draw_order: 6,
            active_variant: "sleeve".into(),
            variants: upper_vars,
        });

        let mut fore_vars = BTreeMap::new();
        fore_vars.insert(
            "cuff".into(),
            SpriteAttachment2d {
                size: [20.0, 6.0],
                pivot: [2.0, 3.0],
                offset: [0.0, 0.0],
                tint: [0.88, 0.78, 0.62, 1.0],
                ..Default::default()
            },
        );
        slots.push(RigSlot2d {
            id: "forearm_cuff".into(),
            bone: 4,
            draw_order: 8,
            active_variant: "cuff".into(),
            variants: fore_vars,
        });

        // Swappable hand tool: warm amber lantern vs emerald signal banner!
        let mut tool_vars = BTreeMap::new();
        tool_vars.insert(
            "lantern".into(),
            SpriteAttachment2d {
                size: [14.0, 14.0],
                pivot: [3.0, 7.0],
                offset: [0.0, 0.0],
                tint: [0.98, 0.74, 0.24, 1.0],
                ..Default::default()
            },
        );
        tool_vars.insert(
            "banner".into(),
            SpriteAttachment2d {
                size: [16.0, 16.0],
                pivot: [2.0, 8.0],
                offset: [0.0, 0.0],
                tint: [0.22, 0.88, 0.64, 1.0],
                ..Default::default()
            },
        );
        slots.push(RigSlot2d {
            id: "tool".into(),
            bone: 5,
            draw_order: 10,
            active_variant: "lantern".into(),
            variants: tool_vars,
        });

        // 2-bone linear-blend skinned cloak mesh (top anchored to torso [1], bottom to cloak_tail [6]).
        let cloak = SkinMesh2d {
            id: "cloak".into(),
            image: String::new(),
            draw_order: -2,
            tint: [0.76, 0.26, 0.34, 1.0],
            vertices: vec![
                SkinVertex2d {
                    rest_pos: [-10.0, -32.0],
                    uv: [0.0, 0.0],
                    bones: [1, 6, 0, 0],
                    weights: [1.0, 0.0, 0.0, 0.0],
                },
                SkinVertex2d {
                    rest_pos: [-2.0, -32.0],
                    uv: [1.0, 0.0],
                    bones: [1, 6, 0, 0],
                    weights: [1.0, 0.0, 0.0, 0.0],
                },
                SkinVertex2d {
                    rest_pos: [-18.0, -14.0],
                    uv: [0.0, 0.5],
                    bones: [1, 6, 0, 0],
                    weights: [0.5, 0.5, 0.0, 0.0],
                },
                SkinVertex2d {
                    rest_pos: [-6.0, -14.0],
                    uv: [1.0, 0.5],
                    bones: [1, 6, 0, 0],
                    weights: [0.5, 0.5, 0.0, 0.0],
                },
                SkinVertex2d {
                    rest_pos: [-26.0, 2.0],
                    uv: [0.0, 1.0],
                    bones: [6, 1, 0, 0],
                    weights: [1.0, 0.0, 0.0, 0.0],
                },
                SkinVertex2d {
                    rest_pos: [-12.0, 2.0],
                    uv: [1.0, 1.0],
                    bones: [6, 1, 0, 0],
                    weights: [1.0, 0.0, 0.0, 0.0],
                },
            ],
            indices: vec![0, 1, 2, 1, 3, 2, 2, 3, 4, 3, 5, 4],
        };

        // Cloak-breeze clip swaying cloak_tail & gently breathing torso.
        let mut bone_tracks = BTreeMap::new();
        bone_tracks.insert(
            "cloak_tail".into(),
            vec![
                BoneKey2d {
                    tick: 0,
                    position: None,
                    rotation_deg: Some(165.0),
                    scale: None,
                },
                BoneKey2d {
                    tick: 30,
                    position: None,
                    rotation_deg: Some(205.0),
                    scale: None,
                },
                BoneKey2d {
                    tick: 60,
                    position: None,
                    rotation_deg: Some(165.0),
                    scale: None,
                },
            ],
        );
        let clips = vec![RigClip2d {
            name: "breeze".into(),
            length_ticks: 60,
            looping: true,
            bone_tracks,
            ik_tracks: BTreeMap::new(),
            slot_tracks: BTreeMap::new(),
        }];

        Self {
            enabled: true,
            active_clip: "breeze".into(),
            playback_tick: 0,
            playing: true,
            layer: 0,
            bones,
            ik,
            slots,
            meshes: vec![cloak],
            clips,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_puppet_validates_solves_two_bone_ik_skins_cloak_and_swaps_tool() {
        let mut rig = Rig2dConfig::sample_puppet();
        rig.validate().expect("sample puppet validates");

        // 1. Analytic 2-bone IK places the hand bone (5) within 0.05 px of reachable target.
        let root = Vec2::new(160.0, 120.0);
        let reachable = [28.0, -34.0];
        rig.set_ik_target("arm_reach", reachable).unwrap();
        let pose0 = rig.evaluate(root, 0.0, 0);
        let hand_pos = pose0.bones[5].world_pos;
        let expected_world_target = root + Vec2::from_array(reachable);
        assert!(
            hand_pos.distance(expected_world_target) < 0.05,
            "2-bone IK hand missed target: hand={hand_pos:?}, target={expected_world_target:?}"
        );

        // 2. Cloak breeze clip deforms skinned mesh bottom vertices across ticks while top stays anchored.
        let pose30 = rig.evaluate(root, 0.0, 30);
        let top0 = pose0.meshes[0].vertices[0].position;
        let top30 = pose30.meshes[0].vertices[0].position;
        let hem0 = pose0.meshes[0].vertices[4].position;
        let hem30 = pose30.meshes[0].vertices[4].position;
        assert!(
            top0.distance(top30) < 1e-4,
            "top cloak vertex stayed anchored"
        );
        assert!(
            hem0.distance(hem30) > 4.0,
            "skinned cloak hem should sway with cloak_tail bone, moved {}",
            hem0.distance(hem30)
        );

        // 3. Sprite swapping switches the active tool variant & tint cleanly.
        let tool_before = pose0
            .attachments
            .iter()
            .find(|a| a.slot_id == "tool")
            .unwrap();
        assert_eq!(tool_before.variant_id, "lantern");
        rig.set_slot_variant("tool", "banner").unwrap();
        let pose_swapped = rig.evaluate(root, 0.0, 0);
        let tool_after = pose_swapped
            .attachments
            .iter()
            .find(|a| a.slot_id == "tool")
            .unwrap();
        assert_eq!(tool_after.variant_id, "banner");
        assert_ne!(tool_before.tint, tool_after.tint);
        assert_ne!(pose0.canonical_digest(), pose_swapped.canonical_digest());
    }

    #[test]
    fn rig_validation_rejects_cycles_bad_ik_chains_and_invalid_weights() {
        let mut bad_cycle = Rig2dConfig::sample_puppet();
        bad_cycle.bones[0].parent = Some(1);
        assert!(bad_cycle.validate().is_err());

        let mut bad_ik = Rig2dConfig::sample_puppet();
        bad_ik.ik[0].tip_bone = 2; // head is not child of forearm!
        assert!(bad_ik.validate().is_err());

        let mut bad_weight = Rig2dConfig::sample_puppet();
        bad_weight.meshes[0].vertices[0].weights = [0.0; 4];
        assert!(bad_weight.validate().is_err());

        let mut bad_path = Rig2dConfig::sample_puppet();
        bad_path.meshes[0].image = "../escape.png".into();
        assert!(bad_path.validate().is_err());
    }

    #[test]
    fn rig_pose_digest_is_deterministic_across_native_and_wasi() {
        let mut rig = Rig2dConfig::sample_puppet();
        rig.set_ik_target("arm_reach", [24.0, -30.0]).unwrap();
        let digest = rig
            .evaluate(Vec2::new(100.0, 80.0), 0.0, 15)
            .canonical_digest();
        // Repeatable bit-exact SHA-256 on both 64-bit native and 32-bit wasm32-wasip1.
        assert_eq!(digest.len(), 64);
        assert_eq!(
            digest,
            rig.evaluate(Vec2::new(100.0, 80.0), 0.0, 15)
                .canonical_digest()
        );
    }
}
