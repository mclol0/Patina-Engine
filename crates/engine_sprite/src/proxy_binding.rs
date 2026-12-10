//! Runtime binding of a fitted v1 sidecar to existing sprite/prop entities.
use std::{collections::BTreeMap, sync::Arc};

use engine_assets::{Asset, AssetServer, Handle};
use engine_core::{Color, Entity, Resources, Transform, World};
use engine_render::{
    Sprite,
    lighting::{
        EmissiveRect, ExitGroup, LightProxy, LitMode, LitSurface, ReceiverMask, SpriteEmissive,
    },
};
use glam::{IVec2, Vec2};

use crate::proxy_sidecar::{Object, Receiver, Sidecar};

#[derive(Debug)]
struct Entry {
    authored: Object,
    proxy: LightProxy,
    mask: Option<(String, ExitGroup)>,
    emissive: Option<SpriteEmissive>,
}

/// A v1 `*.proxy.json` / `*.lighting.json` document. Every object must pass geometry
/// validation before any replacement is published. Art provenance and screen fit are checked
/// offline by `patina-proxy-fit check`; this loader binds the resulting data to in-game art.
#[derive(Debug)]
pub struct ProxySidecarAsset {
    objects: BTreeMap<String, Arc<Entry>>,
}

impl Asset for ProxySidecarAsset {}

impl ProxySidecarAsset {
    /// Loads through the manifest, the desktop watcher, or the browser fetch queue.
    pub fn load(server: &mut AssetServer, path: &str) -> Handle<Self> {
        server.load_with_decoder(path, None, |bytes, _, path| {
            let json = std::str::from_utf8(&bytes).map_err(|err| err.to_string())?;
            Self::decode(path, json)
        })
    }

    /// Parses and validates all objects. Mask paths resolve against this logical path
    /// before manifest lookup (content hashes can put the packed files elsewhere).
    pub fn decode(path: &str, json: &str) -> Result<Self, String> {
        let document = Sidecar::from_json(json).map_err(|err| err.to_string())?;
        let mut objects = BTreeMap::new();
        for (name, authored) in document.objects {
            let (proxy, group) = authored
                .unbound_proxy()
                .map_err(|err| format!("{name}: {err}"))?;
            let mask = authored
                .receiver_mask
                .as_ref()
                .zip(group)
                .map(|(mask, group)| mask_path(path, &mask.path).map(|path| (path, group)))
                .transpose()?;
            let emissive = if authored.emissive_rects.is_empty() {
                None
            } else {
                let strength = authored.emissive_strength as f32;
                if !strength.is_finite() || strength < 0.0 {
                    return Err(format!("{name}: invalid emissive strength"));
                }
                let mut rects = Vec::new();
                for &[x0, y0, x1, y1] in &authored.emissive_rects {
                    if x0 >= x1 || y0 >= y1 {
                        return Err(format!("{name}: empty or reversed emissive rectangle"));
                    }
                    rects.push(EmissiveRect::new(IVec2::new(x0, y0), IVec2::new(x1, y1)));
                }
                let mut value = SpriteEmissive::new(rects)
                    .with_texel_scale(proxy.texel_scale)
                    .with_strength(strength);
                if let Some([r, g, b]) = authored.emissive_tint {
                    value.tint = Some(Color::from_rgba8(r, g, b, 255));
                }
                Some(value)
            };
            objects.insert(
                name,
                Arc::new(Entry {
                    authored,
                    proxy,
                    mask,
                    emissive,
                }),
            );
        }
        Ok(Self { objects })
    }

    /// The authored object, including named light anchors for the game's preset table.
    pub fn object(&self, name: &str) -> Option<&Object> {
        self.objects.get(name).map(|entry| &entry.authored)
    }

    /// Registers a sprite frame at its authored foot and display density before spawning.
    /// Supply the cropped frame when the sidecar specifies `crop_to_bbox`. Position, rotation
    /// and any additional object scale are retained. Call once per spawn.
    pub fn register_sprite(
        &self,
        name: &str,
        sprite: &mut Sprite,
        transform: &mut Transform,
    ) -> bool {
        let Some(entry) = self.objects.get(name) else {
            return false;
        };
        let [x, y] = entry.authored.pivot_px;
        sprite.pivot = Vec2::new(x as f32, y as f32);
        transform.scale.x *= entry.proxy.texel_scale;
        transform.scale.y *= entry.proxy.texel_scale;
        true
    }
}

fn mask_path(sidecar: &str, relative: &str) -> Result<String, String> {
    let invalid = || format!("expected a relative receiver mask path, got {relative:?}");
    if relative.is_empty() || relative.starts_with('/') || relative.contains([':', '\\']) {
        return Err(invalid());
    }
    let mut parts: Vec<_> = sidecar
        .rsplit_once('/')
        .map(|(dir, _)| dir.split('/').collect())
        .unwrap_or_default();
    for part in relative.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop().ok_or_else(invalid)?;
            }
            _ => parts.push(part),
        }
    }
    if parts.is_empty() {
        return Err(invalid());
    }
    Ok(parts.join("/"))
}

/// Selects one object in a loaded sidecar. While attached, the binding owns the entity's
/// `LightProxy`, `LitSurface` and `SpriteEmissive` components. Transform, sprite animation
/// and any legacy `ShadowCaster` remain game-owned.
///
/// With the `scene` feature, an authored `engine.proxy_sidecar` prefab component works
/// directly. An explicit runtime binding takes precedence.
#[derive(Debug, Clone)]
pub struct SpriteProxyBinding {
    pub sidecar: Handle<ProxySidecarAsset>,
    pub object: String,
}

impl SpriteProxyBinding {
    pub fn new(sidecar: Handle<ProxySidecarAsset>, object: impl Into<String>) -> Self {
        Self {
            sidecar,
            object: object.into(),
        }
    }
}

/// Per-instance identity of the last resolved object and validated mask/frame.
struct Applied {
    entry: Arc<Entry>,
    mask_revision: Option<u64>,
    frame_size: Option<[u32; 2]>,
}

enum Change {
    Clear(Entity),
    Apply(Entity, Applied, Option<LightProxy>),
}

fn resolve(
    changes: &mut Vec<Change>,
    server: &mut AssetServer,
    entity: Entity,
    entry: Option<Arc<Entry>>,
    applied: Option<&Applied>,
    sprite: Option<&Sprite>,
) {
    let Some(entry) = entry else {
        if applied.is_some() {
            changes.push(Change::Clear(entity));
        }
        return;
    };
    let mask = entry
        .mask
        .as_ref()
        .map(|(path, group)| (server.load_image(path), *group));
    let mask_revision = mask
        .as_ref()
        .and_then(|(handle, _)| server.revision(handle));
    let frame_size = if mask.is_some() {
        sprite.and_then(|sprite| {
            sprite
                .source_rect
                .map(|r| [r.width, r.height])
                .or_else(|| server.get(&sprite.image).map(|img| [img.width, img.height]))
        })
    } else {
        None
    };
    if let Some(previous) = applied
        && Arc::ptr_eq(&previous.entry, &entry)
        && previous.mask_revision == mask_revision
        && previous.frame_size == frame_size
    {
        return;
    }
    let mut proxy = Some(entry.proxy.clone());
    if let Some((handle, group)) = mask {
        // Red must encode the same classification as the reviewer's greyscale mask.
        proxy = server
            .get(&handle)
            .filter(|img| {
                Some([img.width, img.height]) == frame_size
                    && img
                        .rgba8
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .all(|px| px[0] == px[1] && px[1] == px[2])
            })
            .map(|_| {
                entry
                    .proxy
                    .clone()
                    .with_receiver_mask(ReceiverMask::new(handle, group))
            });
    }
    changes.push(Change::Apply(
        entity,
        Applied {
            entry,
            mask_revision,
            frame_size,
        },
        proxy,
    ));
}

/// Resolves new entities, sidecar changes and mask replacements before render extraction.
/// Failed sidecar decodes keep the last valid asset. Removing an object or a binding clears
/// its derived components. A missing or invalid receiver mask suppresses that object's proxy.
pub fn sync_sprite_proxies(world: &mut World, res: &mut Resources) {
    let Some(server) = res.get_mut::<AssetServer>() else {
        return;
    };
    let mut changes = Vec::new();
    for (entity, binding, applied, sprite) in world
        .query::<(
            Entity,
            &SpriteProxyBinding,
            Option<&Applied>,
            Option<&Sprite>,
        )>()
        .iter()
    {
        let entry = server
            .get(&binding.sidecar)
            .and_then(|doc| doc.objects.get(&binding.object))
            .cloned();
        resolve(&mut changes, server, entity, entry, applied, sprite);
    }
    #[cfg(feature = "scene")]
    for (entity, source, applied, sprite) in world
        .query::<(
            Entity,
            &engine_scene::SceneProxySource,
            Option<&Applied>,
            Option<&Sprite>,
        )>()
        .without::<&SpriteProxyBinding>()
        .iter()
    {
        let entry = if source.sidecar.is_empty() || source.object.is_empty() {
            None
        } else {
            let handle = ProxySidecarAsset::load(server, &source.sidecar);
            server
                .get(&handle)
                .and_then(|doc| doc.objects.get(&source.object))
                .cloned()
        };
        resolve(&mut changes, server, entity, entry, applied, sprite);
    }
    {
        let unbound = world
            .query::<Entity>()
            .with::<&Applied>()
            .without::<&SpriteProxyBinding>();
        #[cfg(feature = "scene")]
        let unbound = unbound.without::<&engine_scene::SceneProxySource>();
        let mut unbound = unbound;
        changes.extend(unbound.iter().map(Change::Clear));
    }
    for change in changes {
        match change {
            Change::Clear(entity) => {
                let _ = world.remove_one::<Applied>(entity);
                let _ = world.remove_one::<LightProxy>(entity);
                let _ = world.remove_one::<LitSurface>(entity);
                let _ = world.remove_one::<SpriteEmissive>(entity);
            }
            Change::Apply(entity, state, proxy) => {
                let mode = match state.entry.authored.receiver {
                    Receiver::Ground => LitMode::Ground,
                    Receiver::Proxy => LitMode::Proxy,
                };
                let _ = world.insert_one(entity, LitSurface::new(mode));
                if let Some(proxy) = proxy {
                    let _ = world.insert_one(entity, proxy);
                } else {
                    let _ = world.remove_one::<LightProxy>(entity);
                }
                if let Some(emissive) = &state.entry.emissive {
                    let _ = world.insert_one(entity, emissive.clone());
                } else {
                    let _ = world.remove_one::<SpriteEmissive>(entity);
                }
                let _ = world.insert_one(entity, state);
            }
        }
    }
}
