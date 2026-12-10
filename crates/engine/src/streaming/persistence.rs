//! Persistent scene ownership for the optional save feature. Capture the *normalized* baseline
//! from live descriptors so prefab inheritance, integer-to-float conversion and defaults do
//! not manufacture edits. Tile meshes, cameras and other transient entities have no stable ID.
use super::{AreaState, AreaStreamer, Region};
use engine_core::{Entity, World};
use engine_save::{AreaDelta, AreaDeltas};
use engine_scene::{ComponentRegistry, SceneEntityId};
use std::collections::BTreeMap;

impl Region {
    pub(super) fn capture(
        &self,
        world: &World,
        registry: &ComponentRegistry,
        previous: Option<&BTreeMap<String, AreaDelta>>,
    ) -> Result<BTreeMap<String, AreaDelta>, String> {
        // A scene temporarily absent from the current bundle keeps its last delta.
        let mut all = previous.cloned().unwrap_or_default();
        for (key, scene) in &self.scenes {
            let delta = scene
                .capture(world, registry)
                .map_err(|e| format!("{key}: {e}"))?;
            if delta.entities.is_empty() {
                all.remove(key);
            } else {
                all.insert(key.clone(), delta);
            }
        }
        Ok(all)
    }
}

impl AreaStreamer {
    /// Captures live registered components at the caller's fixed tick along with the last
    /// recorded changes to unloaded scenes. The result is the `areas` field of a WorldSnapshot.
    pub fn capture_areas(
        &self,
        world: &World,
        registry: &ComponentRegistry,
    ) -> Result<AreaDeltas, String> {
        let mut areas = self.saved.clone();
        for (name, region) in &self.regions {
            if region.state == AreaState::Active {
                let captured = region.capture(world, registry, self.saved.get(name))?;
                if captured.is_empty() {
                    areas.remove(name);
                } else {
                    areas.insert(name.clone(), captured);
                }
            }
        }
        Ok(areas)
    }

    /// Seeds a fresh game session before its first streaming frame. In-flight and active
    /// sessions retain their state if this precondition fails.
    pub fn restore_areas(&mut self, areas: AreaDeltas) -> Result<(), String> {
        if self.regions.values().any(|r| r.state != AreaState::Dormant) {
            return Err(
                "restore area deltas before the first streaming frame of the new session".into(),
            );
        }
        self.saved = areas;
        Ok(())
    }

    /// Resolves a persistent ID while its scene is resident. The handle may have been
    /// despawned by game systems since the last tick; check World::contains before use.
    pub fn persistent_entity(&self, area: &str, scene: &str, id: SceneEntityId) -> Option<Entity> {
        self.regions
            .get(area)?
            .scenes
            .get(scene)?
            .bindings()
            .get(&id)
            .copied()
    }

    /// Gives a runtime-spawned entity a game-assigned persistent ID and transfers eviction
    /// ownership to this active scene. Unadopted gameplay and renderer entities stay transient.
    pub fn adopt_entity(
        &mut self,
        area: &str,
        scene: &str,
        id: SceneEntityId,
        entity: Entity,
        world: &World,
    ) -> Result<(), String> {
        if self.regions.values().any(|r| r.entities.contains(&entity)) {
            return Err("entity already belongs to a streaming region".into());
        }
        let region = self
            .regions
            .get_mut(area)
            .ok_or_else(|| format!("unknown area {area}"))?;
        let tracked = region
            .scenes
            .get_mut(scene)
            .ok_or_else(|| format!("scene {scene} is not active in {area}"))?;
        tracked.adopt(id, entity, world)?;
        region.entities.push(entity);
        Ok(())
    }

    /// The last failed pre-eviction capture, if any. A failed capture keeps the world
    /// resident; repairing its invalid component allows eviction on the next update.
    pub fn persistence_error(&self, area: &str) -> Option<&str> {
        self.regions.get(area)?.save_error.as_deref()
    }
}
