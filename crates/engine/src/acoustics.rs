//! Acoustic queries use the same fixed-step collision snapshot as characters.
use crate::{
    audio::adaptive::VoiceAcoustics,
    physics2d::{CollisionKind, CollisionWorld2d},
};
use glam::Vec2;
pub fn voice_profile(
    world: &CollisionWorld2d,
    emitter: [f32; 3],
    listener: [f32; 3],
    priority: i16,
) -> VoiceAcoustics {
    VoiceAcoustics::between(emitter, listener, priority, |a, b| {
        world
            .raycast(
                Vec2::from_array(a),
                Vec2::from_array(b),
                Some(CollisionKind::Solid),
                None,
            )
            .is_some()
    })
}
#[cfg(feature = "tilemap")]
pub fn footstep_surfaces(
    tileset: &crate::tilemap::Tileset,
) -> Result<std::collections::BTreeMap<i32, String>, String> {
    let mut result = std::collections::BTreeMap::new();
    for (&id, text) in &tileset.custom_data {
        if let Some(surface) =
            crate::audio::adaptive::footstep_surface(text).map_err(|e| format!("tile {id}: {e}"))?
        {
            result.insert(id, surface);
        }
    }
    Ok(result)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::physics2d::CollisionTiles;
    use glam::IVec2;
    #[test]
    fn solid_walls_muffle_but_sensors_do_not() {
        let mut grid = CollisionTiles::new(Vec2::ZERO, 8).unwrap();
        grid.set(IVec2::new(1, 0), Some(CollisionKind::Sensor));
        let mut world = CollisionWorld2d::default();
        world.tiles.insert(0, grid);
        let query = |w: &CollisionWorld2d| voice_profile(w, [20., 4., 0.], [0., 4., 0.], 3);
        assert_eq!(query(&world).occlusion, 0.);
        world
            .tiles
            .get_mut(&0)
            .unwrap()
            .set(IVec2::new(1, 0), Some(CollisionKind::Solid));
        assert_eq!(query(&world).occlusion, 1.);
    }
}
