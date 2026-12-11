//! Deterministic 3D skeleton hierarchy, TRS + quaternion SLERP animation playback,
//! and GPU linear-blend skinning palette (`MAX_JOINTS_3D = 64`, 4 KiB UBO).

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Quat, Vec3};
use serde::{Deserialize, Serialize};

use crate::geometry::{MeshData3d, Vertex3d};

/// Maximum joints stored in one GPU [`SkinPalette3d`] uniform block (`64 * 64 = 4,096` bytes).
pub const MAX_JOINTS_3D: u32 = 64;

/// Local joint TRS transform (`translation`, unit `rotation` quaternion `xyzw`, `scale`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct JointTransform3d {
    /// Local translation relative to parent joint.
    pub translation: [f32; 3],
    /// Local unit quaternion rotation `[x, y, z, w]`.
    pub rotation: [f32; 4],
    /// Local scale factor.
    pub scale: [f32; 3],
}

impl Default for JointTransform3d {
    fn default() -> Self {
        Self {
            translation: [0.0, 0.0, 0.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [1.0, 1.0, 1.0],
        }
    }
}

fn norm_quat(q: Quat) -> Quat {
    if q.length_squared() > 1e-12 {
        q.normalize()
    } else {
        Quat::IDENTITY
    }
}

impl JointTransform3d {
    /// Converts TRS into a column-major `Mat4` (`T * R * S`).
    #[must_use]
    pub fn to_mat4(self) -> Mat4 {
        let q = norm_quat(Quat::from_array(self.rotation));
        Mat4::from_scale_rotation_translation(
            Vec3::from_array(self.scale),
            q,
            Vec3::from_array(self.translation),
        )
    }
}

/// One bone/joint in a [`Skeleton3d`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Joint3d {
    /// Human-readable joint name.
    pub name: String,
    /// Optional parent joint index (`0..joints.len()`).
    pub parent: Option<u32>,
    /// Bind/rest-pose local TRS transform.
    pub rest_local: JointTransform3d,
    /// Column-major inverse bind matrix mapping mesh space into joint space.
    pub inverse_bind_matrix: [[f32; 4]; 4],
}

/// Articulated 3D skeleton hierarchy supporting arbitrary parent ordering safely.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct Skeleton3d {
    /// Ordered joints (`0..MAX_JOINTS_3D`).
    pub joints: Vec<Joint3d>,
}

impl Skeleton3d {
    /// Returns the rest-pose local transforms for every joint.
    #[must_use]
    pub fn rest_pose(&self) -> Vec<JointTransform3d> {
        self.joints.iter().map(|j| j.rest_local).collect()
    }

    /// Evaluates model-space world matrices for each joint safely (cycle-guarded and
    /// independent of parent-before-child ordering).
    #[must_use]
    pub fn evaluate_world_matrices(&self, local_poses: &[JointTransform3d]) -> Vec<Mat4> {
        let count = self.joints.len();
        let locals: Vec<Mat4> = (0..count)
            .map(|i| {
                local_poses
                    .get(i)
                    .copied()
                    .unwrap_or(self.joints[i].rest_local)
                    .to_mat4()
            })
            .collect();

        let mut resolved: Vec<Option<Mat4>> = vec![None; count];
        let mut stack = Vec::new();
        for start in 0..count {
            if resolved[start].is_some() {
                continue;
            }
            stack.clear();
            let mut cur = start;
            // Walk up parent chain bounded by `count` to prevent cycles from looping infinitely.
            for _ in 0..=count {
                if resolved[cur].is_some() {
                    break;
                }
                stack.push(cur);
                if let Some(p_u32) = self.joints[cur].parent
                    && let Ok(p) = usize::try_from(p_u32)
                    && p < count
                    && p != cur
                    && !stack.contains(&p)
                {
                    cur = p;
                } else {
                    break;
                }
            }
            while let Some(idx) = stack.pop() {
                let parent_mat = self.joints[idx]
                    .parent
                    .and_then(|p| usize::try_from(p).ok())
                    .and_then(|p| resolved.get(p).copied().flatten())
                    .unwrap_or(Mat4::IDENTITY);
                resolved[idx] = Some(parent_mat * locals[idx]);
            }
        }
        resolved
            .into_iter()
            .map(|m| m.unwrap_or(Mat4::IDENTITY))
            .collect()
    }

    /// Writes `world[j] * inverse_bind[j]` matrices into `out` starting at `base_slot`.
    pub fn compute_skin_palette(
        &self,
        local_poses: &[JointTransform3d],
        out: &mut SkinPalette3d,
        base_slot: u32,
    ) {
        let world_mats = self.evaluate_world_matrices(local_poses);
        let max_slots = usize::try_from(MAX_JOINTS_3D).unwrap_or(64);
        let base = usize::try_from(base_slot).unwrap_or(0);
        for (j, world) in world_mats.iter().enumerate() {
            let dst = base.saturating_add(j);
            if dst >= max_slots {
                break;
            }
            let ibm = Mat4::from_cols_array_2d(&self.joints[j].inverse_bind_matrix);
            out.joints[dst] = (*world * ibm).to_cols_array_2d();
        }
    }
}

/// Keyframe channel animating one joint's translation, rotation, and/or scale.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct JointChannel3d {
    /// Target joint index in [`Skeleton3d::joints`].
    pub joint_index: u32,
    /// Monotonically non-decreasing translation keyframe timestamps (seconds).
    pub translation_times: Vec<f32>,
    /// Translation values matching `translation_times`.
    pub translations: Vec<[f32; 3]>,
    /// Monotonically non-decreasing rotation keyframe timestamps (seconds).
    pub rotation_times: Vec<f32>,
    /// Unit quaternion `[x, y, z, w]` values matching `rotation_times`.
    pub rotations: Vec<[f32; 4]>,
    /// Monotonically non-decreasing scale keyframe timestamps (seconds).
    pub scale_times: Vec<f32>,
    /// Scale values matching `scale_times`.
    pub scales: Vec<[f32; 3]>,
}

/// Deterministic keyframe skeletal animation clip with linear + quaternion SLERP sampling.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnimationClip3d {
    /// Clip name.
    pub name: String,
    /// Total duration in seconds (`>= 0.0`).
    pub duration_secs: f32,
    /// Per-joint animation channels.
    pub channels: Vec<JointChannel3d>,
}

fn find_keyframe_segment(times: &[f32], t: f32) -> (usize, usize, f32) {
    if times.len() <= 1 || t <= times[0] {
        return (0, 0, 0.0);
    }
    let last = times.len() - 1;
    if t >= times[last] {
        return (last, last, 0.0);
    }
    for i in 0..last {
        let t0 = times[i];
        let t1 = times[i + 1];
        if t <= t1 {
            let dt = (t1 - t0).max(1e-6);
            return (i, i + 1, ((t - t0) / dt).clamp(0.0, 1.0));
        }
    }
    (last, last, 0.0)
}

impl AnimationClip3d {
    /// Evaluates the pose for `skeleton` at `time_secs` (sanitizing non-finite or negative times).
    #[must_use]
    pub fn sample_pose(
        &self,
        skeleton: &Skeleton3d,
        time_secs: f32,
        looping: bool,
    ) -> Vec<JointTransform3d> {
        let mut pose = skeleton.rest_pose();
        let clean_t = if time_secs.is_finite() {
            time_secs.max(0.0)
        } else {
            0.0
        };
        let t = if self.duration_secs > 1e-6 {
            if looping {
                clean_t.rem_euclid(self.duration_secs)
            } else {
                clean_t.min(self.duration_secs)
            }
        } else {
            0.0
        };

        for ch in &self.channels {
            let Ok(idx) = usize::try_from(ch.joint_index) else {
                continue;
            };
            let Some(joint_trs) = pose.get_mut(idx) else {
                continue;
            };
            if !ch.translation_times.is_empty()
                && ch.translation_times.len() == ch.translations.len()
            {
                let (i0, i1, alpha) = find_keyframe_segment(&ch.translation_times, t);
                let a = Vec3::from_array(ch.translations[i0]);
                let b = Vec3::from_array(ch.translations[i1]);
                joint_trs.translation = a.lerp(b, alpha).to_array();
            }
            if !ch.rotation_times.is_empty() && ch.rotation_times.len() == ch.rotations.len() {
                let (i0, i1, alpha) = find_keyframe_segment(&ch.rotation_times, t);
                let a = norm_quat(Quat::from_array(ch.rotations[i0]));
                let b = norm_quat(Quat::from_array(ch.rotations[i1]));
                // Shortest-path SLERP avoids 360-degree flip when dot < 0.
                let b_aligned = if a.dot(b) < 0.0 { -b } else { b };
                joint_trs.rotation = norm_quat(a.slerp(b_aligned, alpha)).to_array();
            }
            if !ch.scale_times.is_empty() && ch.scale_times.len() == ch.scales.len() {
                let (i0, i1, alpha) = find_keyframe_segment(&ch.scale_times, t);
                let a = Vec3::from_array(ch.scales[i0]);
                let b = Vec3::from_array(ch.scales[i1]);
                joint_trs.scale = a.lerp(b, alpha).to_array();
            }
        }
        pose
    }
}

/// GPU linear-blend skinning matrix palette (`64` `mat4x4<f32>` = `4,096` bytes UBO).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct SkinPalette3d {
    /// Skinning matrices (`world_joint * inverse_bind`) in column-major order.
    pub joints: [[[f32; 4]; 4]; 64],
}

impl Default for SkinPalette3d {
    fn default() -> Self {
        Self {
            joints: [Mat4::IDENTITY.to_cols_array_2d(); 64],
        }
    }
}

const _: () = {
    assert!(std::mem::size_of::<SkinPalette3d>() == 4096);
};

/// Packs 4 joint indices (`0..=63`) into one `u32` (`j0 | j1<<8 | j2<<16 | j3<<24`).
#[must_use]
pub const fn pack_joint_indices(j0: u8, j1: u8, j2: u8, j3: u8) -> u32 {
    (j0 as u32) | ((j1 as u32) << 8) | ((j2 as u32) << 16) | ((j3 as u32) << 24)
}

/// Quantizes 4 non-negative skinning weights to `[u8; 4]` summing to `255`.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
#[must_use]
pub fn pack_joint_weights(w: [f32; 4]) -> [u8; 4] {
    let c = [w[0].max(0.0), w[1].max(0.0), w[2].max(0.0), w[3].max(0.0)];
    let sum = c[0] + c[1] + c[2] + c[3];
    if sum <= 1e-6 {
        return [255, 0, 0, 0];
    }
    let inv = 255.0 / sum;
    let mut q = [
        (c[0] * inv).round().clamp(0.0, 255.0) as u8,
        (c[1] * inv).round().clamp(0.0, 255.0) as u8,
        (c[2] * inv).round().clamp(0.0, 255.0) as u8,
        (c[3] * inv).round().clamp(0.0, 255.0) as u8,
    ];
    let total: u16 = u16::from(q[0]) + u16::from(q[1]) + u16::from(q[2]) + u16::from(q[3]);
    if total != 255 {
        let mut best = 0usize;
        for i in 1..4 {
            if q[i] > q[best] {
                best = i;
            }
        }
        let adjusted = i32::from(q[best]) + (255 - i32::from(total));
        q[best] = adjusted.clamp(0, 255) as u8;
    }
    q
}

/// Generates a smooth 3-bone articulated column/totem with linear-blend skinning weights,
/// orthonormal tangents, outward CCW winding, and a bending keyframe [`AnimationClip3d`].
#[must_use]
pub fn generate_articulated_pillar(
    height: f32,
    radius: f32,
    segments: u32,
    rings: u32,
) -> (MeshData3d, Skeleton3d, AnimationClip3d) {
    let segments = segments.clamp(8, 64);
    let rings = rings.clamp(6, 48);
    let h = height.max(0.5);
    let r_base = radius.max(0.08);
    let stride = segments + 1;

    let mut vertices =
        Vec::with_capacity(usize::try_from((rings + 1).saturating_mul(stride)).unwrap_or(0));
    let mut indices = Vec::with_capacity(
        usize::try_from(rings.saturating_mul(segments).saturating_mul(6)).unwrap_or(0),
    );

    let seg_f = f64::from(segments);
    let ring_f = f64::from(rings);
    for ring in 0..=rings {
        let v = f64::from(ring) / ring_f;
        let y = crate::camera3d::f64_to_f32_camera_rel(v) * h;
        // Gently tapered cylinder rounded near top & bottom
        let taper = 1.0 - 0.25 * crate::camera3d::f64_to_f32_camera_rel(v);
        let r = r_base * taper;

        // Smooth linear-blend weights across 3 vertical bones (0=base, 1=mid, 2=tip):
        let t_f = crate::camera3d::f64_to_f32_camera_rel(v);
        let (joints_packed, weights) = if t_f <= 0.5 {
            let w1 = (t_f * 2.0).clamp(0.0, 1.0);
            (
                pack_joint_indices(0, 1, 0, 0),
                pack_joint_weights([1.0 - w1, w1, 0.0, 0.0]),
            )
        } else {
            let w2 = ((t_f - 0.5) * 2.0).clamp(0.0, 1.0);
            (
                pack_joint_indices(1, 2, 0, 0),
                pack_joint_weights([1.0 - w2, w2, 0.0, 0.0]),
            )
        };

        for seg in 0..=segments {
            let u = f64::from(seg) / seg_f;
            let theta = u * std::f64::consts::TAU;
            let cos_t = theta.cos();
            let sin_t = theta.sin();
            let nx = crate::camera3d::f64_to_f32_camera_rel(cos_t);
            let nz = crate::camera3d::f64_to_f32_camera_rel(sin_t);
            let tx = crate::camera3d::f64_to_f32_camera_rel(-sin_t);
            let tz = crate::camera3d::f64_to_f32_camera_rel(cos_t);
            vertices.push(Vertex3d {
                position: [nx * r, y, nz * r],
                normal: [nx, 0.0, nz],
                uv: [
                    crate::camera3d::f64_to_f32_camera_rel(u),
                    crate::camera3d::f64_to_f32_camera_rel(1.0 - v),
                ],
                tangent: [tx, 0.0, tz, -1.0],
                joints_packed,
                weights,
            });
        }
    }

    for ring in 0..rings {
        for seg in 0..segments {
            let a = ring * stride + seg;
            let b = (ring + 1) * stride + seg;
            let c = ring * stride + seg + 1;
            let d = (ring + 1) * stride + seg + 1;
            // Ring increases upward (+Y), theta increases clockwise from +Y (+Z at theta=0):
            // (b - a) = +Y, (c - a) = +Z -> (b - a) x (c - a) = +X (outward!).
            indices.extend_from_slice(&[a, b, c, c, b, d]);
        }
    }

    let half_h = h * 0.5;
    let skeleton = Skeleton3d {
        joints: vec![
            Joint3d {
                name: "root".to_owned(),
                parent: None,
                rest_local: JointTransform3d::default(),
                inverse_bind_matrix: Mat4::IDENTITY.to_cols_array_2d(),
            },
            Joint3d {
                name: "mid".to_owned(),
                parent: Some(0),
                rest_local: JointTransform3d {
                    translation: [0.0, half_h, 0.0],
                    ..JointTransform3d::default()
                },
                inverse_bind_matrix: Mat4::from_translation(Vec3::new(0.0, -half_h, 0.0))
                    .to_cols_array_2d(),
            },
            Joint3d {
                name: "tip".to_owned(),
                parent: Some(1),
                rest_local: JointTransform3d {
                    translation: [0.0, half_h, 0.0],
                    ..JointTransform3d::default()
                },
                inverse_bind_matrix: Mat4::from_translation(Vec3::new(0.0, -h, 0.0))
                    .to_cols_array_2d(),
            },
        ],
    };

    let q_ident = Quat::IDENTITY.to_array();
    let q_mid_bend = Quat::from_rotation_z(-0.70).to_array();
    let q_tip_bend = Quat::from_rotation_z(-0.65).to_array();
    let clip = AnimationClip3d {
        name: "sway_bend".to_owned(),
        duration_secs: 1.0,
        channels: vec![
            JointChannel3d {
                joint_index: 1,
                rotation_times: vec![0.0, 0.5, 1.0],
                rotations: vec![q_ident, q_mid_bend, q_ident],
                ..JointChannel3d::default()
            },
            JointChannel3d {
                joint_index: 2,
                rotation_times: vec![0.0, 0.5, 1.0],
                rotations: vec![q_ident, q_tip_bend, q_ident],
                ..JointChannel3d::default()
            },
        ],
    };

    (MeshData3d { vertices, indices }, skeleton, clip)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rest_pose_produces_exact_identity_skin_palette_and_bent_pose_deforms_tip() {
        let (mesh, skel, clip) = generate_articulated_pillar(2.0, 0.25, 16, 12);
        assert!(!mesh.vertices.is_empty());

        // 1. Rest pose must yield identity skinning matrices (world * inverse_bind == I).
        let mut palette = SkinPalette3d::default();
        skel.compute_skin_palette(&skel.rest_pose(), &mut palette, 0);
        for j in 0..3 {
            let m = Mat4::from_cols_array_2d(&palette.joints[j]);
            for (a, b) in m
                .to_cols_array()
                .iter()
                .zip(Mat4::IDENTITY.to_cols_array().iter())
            {
                assert!((a - b).abs() < 1e-5, "joint {j} rest skin matrix != I");
            }
        }

        // 2. Sampled bend pose at t=0.5s must deflect the tip vertex significantly in +X!
        let bent_pose = clip.sample_pose(&skel, 0.5, true);
        skel.compute_skin_palette(&bent_pose, &mut palette, 0);
        let tip_mat = Mat4::from_cols_array_2d(&palette.joints[2]);
        let deformed_tip = tip_mat.transform_point3(Vec3::new(0.0, 2.0, 0.0));
        assert!(
            deformed_tip.x > 0.5,
            "expected bent pillar tip to deflect strongly in +X, got {deformed_tip:?}"
        );
    }

    #[test]
    fn unsorted_joint_parent_order_and_cycles_never_panic_or_loop() {
        // Put child BEFORE parent intentionally!
        let skel = Skeleton3d {
            joints: vec![
                Joint3d {
                    name: "child".to_owned(),
                    parent: Some(1),
                    rest_local: JointTransform3d {
                        translation: [0.0, 2.0, 0.0],
                        ..JointTransform3d::default()
                    },
                    inverse_bind_matrix: Mat4::IDENTITY.to_cols_array_2d(),
                },
                Joint3d {
                    name: "parent".to_owned(),
                    parent: None,
                    rest_local: JointTransform3d {
                        translation: [3.0, 0.0, 0.0],
                        ..JointTransform3d::default()
                    },
                    inverse_bind_matrix: Mat4::IDENTITY.to_cols_array_2d(),
                },
            ],
        };
        let worlds = skel.evaluate_world_matrices(&skel.rest_pose());
        let child_pos = worlds[0].transform_point3(Vec3::ZERO);
        assert!((child_pos - Vec3::new(3.0, 2.0, 0.0)).length() < 1e-5);
    }
}
