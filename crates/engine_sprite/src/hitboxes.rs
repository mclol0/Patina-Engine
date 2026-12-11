//! Animated collision shapes share the source frame, pivot and flip used by the renderer.
use crate::AnimationPlayer;
use engine_assets::AssetServer;
use engine_core::{Entity, Resources, Transform, World, sprite_hitboxes::Hitbox};
use engine_ecs::physics2d::{Aabb2d, Collider2d, ColliderParts2d, CollisionKind};
use engine_render::Sprite;
use glam::Vec2;
use std::{collections::BTreeMap, sync::Arc};

#[derive(Debug, Clone, Default)]
pub(crate) struct Tracks {
    frames: Vec<Option<Arc<[Hitbox]>>>,
    clips: BTreeMap<String, Arc<[Hitbox]>>,
}

impl Tracks {
    pub(crate) fn is_empty(&self) -> bool {
        self.frames.is_empty() && self.clips.is_empty()
    }

    #[cfg(any(feature = "sprite-import", feature = "aseprite-native"))]
    pub(crate) fn prepare<'a>(
        def: &engine_core::sprite_hitboxes::Hitboxes,
        frames: impl Iterator<Item = String>,
        clips: impl Iterator<Item = (&'a str, &'a str)>,
    ) -> Self {
        if def.is_empty() {
            return Self::default();
        }
        let by_key = def
            .frames
            .iter()
            .map(|(k, r)| (k.as_str(), Arc::<[Hitbox]>::from(r.clone())))
            .collect::<BTreeMap<_, _>>();
        Self {
            frames: frames.map(|k| by_key.get(k.as_str()).cloned()).collect(),
            clips: clips
                .filter_map(|(id, name)| Some((name.into(), Arc::from(def.clips.get(id)?.clone()))))
                .collect(),
        }
    }

    fn rects(&self, index: usize, clip: &str) -> &[Hitbox] {
        self.frames
            .get(index)
            .and_then(Option::as_deref)
            .or_else(|| self.clips.get(clip).map(AsRef::as_ref))
            .unwrap_or_default()
    }
}

struct Animated;

fn part(r: &Hitbox, pivot: Vec2, sprite: &Sprite, tf: &Transform) -> Option<Collider2d> {
    let [x, y, w, h] = r.rect;
    let flip = Vec2::new(
        if sprite.flip_x { -1.0 } else { 1.0 },
        if sprite.flip_y { -1.0 } else { 1.0 },
    );
    let transform = |px: i32, py: i32| {
        (tf.rotation
            * ((Vec2::new(px as f32, py as f32) - pivot) * flip * tf.scale.truncate()).extend(0.0))
        .truncate()
    };
    let corners = [
        transform(x, y),
        transform(x + w, y),
        transform(x, y + h),
        transform(x + w, y + h),
    ];
    let min = corners
        .into_iter()
        .fold(Vec2::splat(f32::INFINITY), Vec2::min);
    let max = corners
        .into_iter()
        .fold(Vec2::splat(f32::NEG_INFINITY), Vec2::max);
    Some(Collider2d {
        bounds: Aabb2d::new(min, max)?,
        kind: if r.sensor {
            CollisionKind::Sensor
        } else {
            CollisionKind::Solid
        },
    })
}

/// Mirror active sprite hitboxes into [`ColliderParts2d`] in `Stage::FixedUpdate` before physics.
pub fn sync_hitboxes(world: &mut World, res: &mut Resources) {
    let Some(assets) = res.get::<AssetServer>() else {
        return;
    };
    let mut add = Vec::new();
    let mut remove = Vec::new();
    for (id, player, sprite, tf, marked, parts) in world
        .query::<(
            Entity,
            &AnimationPlayer,
            &Sprite,
            &Transform,
            Option<&Animated>,
            Option<&mut ColliderParts2d>,
        )>()
        .iter()
    {
        if parts.is_some() && marked.is_none() {
            continue;
        }
        let active = assets.get(&player.set).and_then(|set| {
            let index = player.current_frame()?;
            if set.hitboxes.is_empty() {
                return None;
            }
            Some((
                set.frame(index)?.trim_offset,
                set.hitboxes.rects(index, player.resolved_clip()?),
            ))
        });
        let Some((trim, rects)) = active else {
            if marked.is_some() {
                remove.push(id);
            }
            continue;
        };
        let pivot = sprite.pivot + trim;
        let mapped = rects
            .iter()
            .filter_map(|r| Some((r.id, part(r, pivot, sprite, tf)?)));
        if let Some(out) = parts {
            out.0.clear();
            out.0.extend(mapped);
        } else if !rects.is_empty() {
            add.push((id, ColliderParts2d(mapped.collect())));
        }
    }
    for (id, _, player, sprite, tf) in world
        .query::<(
            Entity,
            &Animated,
            Option<&AnimationPlayer>,
            Option<&Sprite>,
            Option<&Transform>,
        )>()
        .iter()
    {
        if player.is_none() || sprite.is_none() || tf.is_none() {
            remove.push(id);
        }
    }
    for id in remove {
        let _ = world.remove_one::<ColliderParts2d>(id);
        let _ = world.remove_one::<Animated>(id);
    }
    for (id, parts) in add {
        let _ = world.insert(id, (parts, Animated));
    }
}
