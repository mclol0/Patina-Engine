//! Facade smoke test: lighting v1 (ADR-0007) is reachable through `engine::render`, re-exports
//! the ADR-0008 direction helpers instead of duplicating them, and is off by default.
#![cfg(feature = "render")]

use engine::core::{Resources, World, world_space};
use engine::glam::{Vec2, Vec3};
use engine::render::lighting::{self, LightingTier, cpu};
use engine::render::{
    ActiveLook, DirectionalLight, ExtractedLighting, ExtractedLook, LightProxy, LightingSettings,
    LookSettings, PartShape, ProxyPart, extract_lighting, extract_look,
};

#[test]
fn lighting_types_are_reachable_through_the_facade() {
    let settings = LookSettings::default();
    assert!(!settings.lighting.enabled);
    assert_eq!(settings.lighting, LightingSettings::default());

    // The P0 helpers are re-exported at both paths, never re-implemented.
    assert_eq!(
        engine::render::light_direction(90.0, 30.0),
        world_space::light_direction(90.0, 30.0)
    );
    let sun = DirectionalLight::from_shadow_screen_angle(14.0, 60.0);
    assert_eq!(
        sun.shadow_offset_per_height(),
        lighting::shadow_offset_per_height(sun.direction)
    );

    let proxy = LightProxy::new(vec![ProxyPart::new(PartShape::Cylinder {
        center: Vec2::new(0.0, -2.0),
        radii: Vec2::new(2.0, 2.0),
        h: [0.0, 12.0],
    })]);
    assert!(proxy.validate().is_ok());
    assert_eq!(cpu::MAX_PROXY_PARTS, 8);

    let mut world = World::new();
    world.spawn((sun,));
    let mut res = Resources::new();
    let mut look = LookSettings::default();
    look.lighting.enabled = true;
    res.insert(look);
    let mut rw = Resources::new();
    extract_look(&world, &res, &mut rw);
    extract_lighting(&world, &res, &mut rw);
    let active = ActiveLook::resolve(rw.get::<ExtractedLook>().unwrap(), None);
    assert_eq!(active.lighting, LightingTier::Lit);
    let extracted = rw.get::<ExtractedLighting>().unwrap();
    assert_eq!(extracted.directionals.len(), 1);
    assert_eq!(extracted.directionals[0].direction, sun.direction);
    assert_eq!(extracted.sky.sky, Vec3::ZERO);
}
