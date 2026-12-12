//! Side-view destruction in a game: the runtime Studio's Play and MCP's `debug_session` run,
//! drawn with the game's own art.
//!
//! Add [`DynamicsPlugin`](crate::dynamics::DynamicsPlugin), then [`Destruction2dPlugin`], then
//! [`DestructionSpritesPlugin`]; after instantiating the scene, call [`start`]. Each
//! destructible's sprite is then drawn piece by piece: every standing piece, falling section
//! and piece of rubble is a crop of that sprite, at the solver's pose, lowered as its joint
//! sags. Drawing never feeds the simulation.
use crate::assets::{AssetServer, ImageAsset};
use crate::core::{App, Entity, Plugin, RenderLayer, Resources, Stage, Transform, World};
use crate::dynamics::DynamicsWorld;
use crate::render::{Sprite, SpriteRect};
use engine_destruction::{Issue, PieceId, StructureId};
pub use engine_destruction_2d::runtime::{
    Destruction2d, Destruction2dPlugin, DestructionEvents, Skipped, StructureSummary,
};
pub use engine_destruction_2d::{DrawBody, PieceState};
use glam::{Quat, Vec2, Vec3};
use std::collections::BTreeMap;
use std::path::Path;

/// The source art of each standing destructible, and the piece sprites drawn from it.
#[derive(Default)]
pub struct DestructionSprites {
    sources: BTreeMap<StructureId, Source>,
    drawn: BTreeMap<(StructureId, PieceId), Entity>,
    /// Destructibles whose art cannot be cut into pieces (rotated, scaled or flipped
    /// sprites); they keep their whole sprite and are simulated as usual.
    pub issues: Vec<Issue>,
}

struct Source {
    sprite: Sprite,
    /// The sprite's frame in its image: `source_rect`, or the whole image.
    frame: SpriteRect,
    z: f32,
    layer: Option<RenderLayer>,
}

impl DestructionSprites {
    /// Piece sprites drawn now, by structure and piece.
    #[must_use]
    pub fn drawn(&self) -> &BTreeMap<(StructureId, PieceId), Entity> {
        &self.drawn
    }
}

/// Start destruction for an instantiated scene ([`engine_destruction_2d::runtime::start`])
/// and take each standing destructible's sprite to draw it piece by piece. `ids` maps scene
/// entity IDs to live entities, as instantiating gives it.
pub fn start(
    world: &mut World,
    res: &mut Resources,
    ids: &BTreeMap<u64, Entity>,
    root: Option<&Path>,
) -> Result<Vec<Skipped>, Issue> {
    let skipped = engine_destruction_2d::runtime::start(world, res, ids, root)?;
    let mut sprites = DestructionSprites::default();
    for (&id, &e) in ids {
        let structure = StructureId(id);
        let standing = res
            .get::<Destruction2d>()
            .is_some_and(|d| d.view(structure).is_some());
        if !standing {
            continue;
        }
        let sprite = world.get::<&Sprite>(e).ok().map(|s| (*s).clone());
        let tf = world.get::<&Transform>(e).ok().map(|t| *t);
        let (Some(sprite), Some(tf)) = (sprite, tf) else {
            continue;
        };
        let uncut =
            tf.rotation_2d() != 0.0 || tf.scale != Vec3::ONE || sprite.flip_x || sprite.flip_y;
        if uncut {
            sprites.issues.push(Issue {
                code: "destruction.sprite_not_cut",
                path: format!("entities[{id}].engine.sprite"),
                expected: "an unrotated, unscaled, unflipped sprite".into(),
                got: format!(
                    "rotation {} rad, scale {:?}, flip ({}, {})",
                    tf.rotation_2d(),
                    tf.scale,
                    sprite.flip_x,
                    sprite.flip_y
                ),
                hint: "Author the art upright at scale 1; the whole sprite stays drawn.".into(),
            });
            continue;
        }
        let frame = match sprite.source_rect {
            Some(r) => r,
            None => {
                let Some(image) = res
                    .get::<AssetServer>()
                    .and_then(|a| a.get::<ImageAsset>(&sprite.image))
                else {
                    sprites.issues.push(Issue {
                        code: "destruction.sprite_not_loaded",
                        path: format!("entities[{id}].engine.sprite.image"),
                        expected: "an image loaded before destruction starts".into(),
                        got: "no image yet".into(),
                        hint: "Start destruction once the destructible's image has loaded.".into(),
                    });
                    continue;
                };
                SpriteRect {
                    x: 0,
                    y: 0,
                    width: image.width,
                    height: image.height,
                }
            }
        };
        let layer = world.get::<&RenderLayer>(e).ok().map(|l| *l);
        // From now on the destructible is drawn piece by piece.
        let _ = world.remove_one::<Sprite>(e);
        sprites.sources.insert(
            structure,
            Source {
                sprite,
                frame,
                z: tf.position.z,
                layer,
            },
        );
    }
    res.insert(sprites);
    Ok(skipped)
}

/// Draws destruction bodies each frame from the solver's poses ([`sync_destruction_sprites`]).
#[derive(Debug, Default, Clone, Copy)]
pub struct DestructionSpritesPlugin;

impl Plugin for DestructionSpritesPlugin {
    fn build(&self, app: &mut App) {
        app.add_named_system(
            Stage::Update,
            "destruction.sprites",
            sync_destruction_sprites,
        );
    }
}

/// The crop of `source` for a piece whose intact centre is `centre` and half size `half`,
/// pixels from the structure origin, and the pivot that puts the piece centre at the
/// transform. `None` if the piece lies outside the art.
fn crop(source: &Source, centre: [f32; 2], half: [f32; 2]) -> Option<(SpriteRect, Vec2)> {
    let f = source.frame;
    // The piece centre in frame pixels.
    let c = source.sprite.pivot + Vec2::from(centre);
    let lo = (c - Vec2::from(half)).round().max(Vec2::ZERO);
    #[allow(
        clippy::cast_precision_loss,
        reason = "frame sizes are image sizes, far below 2^24"
    )]
    let size = Vec2::new(f.width as f32, f.height as f32);
    let hi = (c + Vec2::from(half)).round().min(size);
    if hi.x <= lo.x || hi.y <= lo.y {
        return None;
    }
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to 0..=frame size above, whole pixels"
    )]
    let (x, y, w, h) = (
        lo.x as u32,
        lo.y as u32,
        (hi.x - lo.x) as u32,
        (hi.y - lo.y) as u32,
    );
    Some((
        SpriteRect {
            x: f.x.checked_add(x)?,
            y: f.y.checked_add(y)?,
            width: w,
            height: h,
        },
        c - lo,
    ))
}

/// Draw every destruction body: spawn, move or remove one sprite per piece so each is where
/// the solver has it.
pub fn sync_destruction_sprites(world: &mut World, res: &mut Resources) {
    let (Some(d), Some(sim)) = (res.get::<Destruction2d>(), res.get::<DynamicsWorld>()) else {
        return;
    };
    let Some(sprites) = res.get::<DestructionSprites>() else {
        return;
    };
    let mut want: BTreeMap<(StructureId, PieceId), (Sprite, Transform, Option<RenderLayer>)> =
        BTreeMap::new();
    for (&structure, source) in &sprites.sources {
        let Some(view) = d.view(structure) else {
            continue;
        };
        for body in d.bodies_of(structure, sim) {
            let rotate = Quat::from_rotation_z(body.rotation);
            let at = Vec2::from(body.position) + Vec2::new(0.0, body.sag_px);
            for b in &body.boxes {
                let Some((centre, half)) = view.piece_frame_px(b.piece) else {
                    continue;
                };
                let Some((rect, pivot)) = crop(source, centre, half) else {
                    continue;
                };
                let offset = rotate.mul_vec3(Vec3::new(b.offset[0], b.offset[1], 0.0));
                let mut sprite = source.sprite.clone();
                sprite.source_rect = Some(rect);
                sprite.pivot = pivot;
                let tf = Transform::from_xyz(at.x + offset.x, at.y + offset.y, source.z)
                    .with_rotation_2d(body.rotation);
                want.insert((structure, b.piece), (sprite, tf, source.layer));
            }
        }
    }
    let Some(mut sprites) = res.remove::<DestructionSprites>() else {
        return;
    };
    let gone: Vec<_> = sprites
        .drawn
        .keys()
        .filter(|k| !want.contains_key(k))
        .copied()
        .collect();
    for k in gone {
        if let Some(e) = sprites.drawn.remove(&k) {
            let _ = world.despawn(e);
        }
    }
    for (k, (sprite, tf, layer)) in want {
        match sprites.drawn.get(&k) {
            Some(&e) if world.contains(e) => {
                if let Ok(mut s) = world.get::<&mut Sprite>(e) {
                    *s = sprite;
                }
                if let Ok(mut t) = world.get::<&mut Transform>(e) {
                    *t = tf;
                }
            }
            _ => {
                let e = match layer {
                    Some(l) => world.spawn((sprite, tf, l)),
                    None => world.spawn((sprite, tf)),
                };
                sprites.drawn.insert(k, e);
            }
        }
    }
    res.insert(sprites);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dynamics::Settings;
    use crate::scene_sdk::{ComponentRegistry, EntityRecord, PrefabRegistry, SceneDocument};

    fn source(pivot: Vec2, frame: SpriteRect) -> Source {
        Source {
            sprite: Sprite::new(AssetServer::default().insert(ImageAsset {
                width: 1,
                height: 1,
                rgba8: vec![0; 4],
            }))
            .with_pivot(pivot),
            frame,
            z: 0.0,
            layer: None,
        }
    }

    #[test]
    fn a_piece_crops_its_own_part_of_the_frame_and_is_centred_on_its_transform() {
        let frame = SpriteRect {
            x: 10,
            y: 20,
            width: 128,
            height: 64,
        };
        // Pivot at the foot centre, like a structure origin.
        let s = source(Vec2::new(64.0, 64.0), frame);
        // The bottom-left brick: centre 56 px left of and 4 px above the origin.
        let (rect, pivot) = crop(&s, [-56.0, -4.0], [8.0, 4.0]).unwrap();
        assert_eq!(
            rect,
            SpriteRect {
                x: 10,
                y: 76,
                width: 16,
                height: 8
            }
        );
        assert_eq!(pivot, Vec2::new(8.0, 4.0));
        // A piece hanging past the art keeps only the part on the art, still centred.
        let (rect, pivot) = crop(&s, [-64.0, -4.0], [8.0, 4.0]).unwrap();
        assert_eq!((rect.x, rect.width), (10, 8));
        assert_eq!(pivot, Vec2::new(0.0, 4.0));
        // A piece wholly off the art is not drawn.
        assert!(crop(&s, [-200.0, -4.0], [8.0, 4.0]).is_none());
    }

    fn wall(rotation: f32) -> (World, Resources, BTreeMap<u64, Entity>, Entity) {
        let mut doc = SceneDocument::new_template("wall", 16);
        let id = doc.allocate_entity_id();
        let mut components = BTreeMap::new();
        components.insert(
            "engine.transform".to_owned(),
            serde_json::json!({"xy": [160.0, 160.0], "rotation_deg": rotation}),
        );
        components.insert(
            "engine.destructible".to_owned(),
            serde_json::json!({"preset":"structural","material":"brick","structure":"",
                "recipe":{"shape":"brick_wall","size_m":[2.0,1.0,0.2],"brick_m":[0.5,0.25]}}),
        );
        doc.entities.insert(
            id,
            EntityRecord {
                id,
                prefab: None,
                components,
            },
        );
        let mut world = World::new();
        let mut res = Resources::default();
        let map = doc
            .instantiate(
                &mut world,
                &ComponentRegistry::with_engine_defaults(),
                &PrefabRegistry::default(),
            )
            .unwrap();
        let e = map.scene_to_ecs[&id];
        let mut assets = AssetServer::default();
        let image = assets.insert(ImageAsset {
            width: 64,
            height: 32,
            rgba8: vec![255; 64 * 32 * 4],
        });
        world
            .insert_one(e, Sprite::new(image).with_pivot(Vec2::new(32.0, 32.0)))
            .unwrap();
        res.insert(assets);
        res.insert(DynamicsWorld::new(Settings::default()).unwrap());
        let ids = map.scene_to_ecs.iter().map(|(k, v)| (k.0, *v)).collect();
        (world, res, ids, e)
    }

    #[test]
    fn an_upright_destructible_is_drawn_piece_by_piece_and_a_rotated_one_keeps_its_sprite() {
        let (mut world, mut res, ids, e) = wall(0.0);
        assert!(start(&mut world, &mut res, &ids, None).unwrap().is_empty());
        assert!(world.get::<&Sprite>(e).is_err(), "pieces draw it now");
        sync_destruction_sprites(&mut world, &mut res);
        let sprites = res.get::<DestructionSprites>().unwrap();
        let pieces = res.get::<Destruction2d>().unwrap().summary()[0].intact;
        assert_eq!(u32::try_from(sprites.drawn().len()).unwrap(), pieces);
        assert!(sprites.issues.is_empty());

        let (mut world, mut res, ids, e) = wall(30.0);
        assert!(start(&mut world, &mut res, &ids, None).unwrap().is_empty());
        let sprites = res.get::<DestructionSprites>().unwrap();
        assert_eq!(sprites.issues.len(), 1);
        assert_eq!(sprites.issues[0].code, "destruction.sprite_not_cut");
        assert!(
            world.get::<&Sprite>(e).is_ok(),
            "the whole sprite stays drawn"
        );
        sync_destruction_sprites(&mut world, &mut res);
        assert!(res.get::<DestructionSprites>().unwrap().drawn().is_empty());
    }

    #[test]
    fn starting_without_dynamics_is_refused() {
        let (mut world, mut res, ids, _) = wall(0.0);
        res.remove::<DynamicsWorld>();
        let err = start(&mut world, &mut res, &ids, None).unwrap_err();
        assert_eq!(err.code, "destruction.no_dynamics");
    }
}
