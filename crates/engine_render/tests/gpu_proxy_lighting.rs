//! ADR-0007. Read the production World2d R8 mask and compare against the CPU
//! mirror on synthetic objects whose shapes and carve decisions are pinned to L0.
#![cfg(not(target_arch = "wasm32"))]

mod common;
mod lighting_fixture;

use engine_assets::{AssetServer, ImageAsset, PaletteAsset};
use engine_core::{Resources, Transform, ViewportConfig, World};
use engine_render::lighting::cpu::{
    IRect,
    contact::{ContactGeometry, ContactMaskCpu, contact_from_footprint, footprint_x},
    occlusion::{CpuCaster, MapBuild, OcclusionMapCpu, SpriteAlpha, proxy_mask},
};
use engine_render::{
    Camera2d, DirectionalLight, ExternalTarget, LightProxy, LookQuality, LookSettings,
    RenderTarget, Renderer, Sprite, extract_lighting, extract_look, extract_sprites,
    read_texture_r8,
};
use glam::{IVec2, UVec2, Vec2, Vec3};

#[test]
#[cfg_attr(not(engine_gpu_tests), ignore = "needs a GPU: set ENGINE_GPU_TESTS=1")]
fn proxy_mask_matches_reference_objects_and_all_four_shadow_directions() {
    let logical = UVec2::new(400, 300);
    let vp = ViewportConfig {
        internal_size: logical,
        ..ViewportConfig::default()
    };
    let mut renderer = Renderer::new(common::gpu(), None, &vp);
    let target = target(&renderer, logical);
    let rigs = lighting_fixture::load_rigs().0;
    let mut look = LookSettings {
        quality: LookQuality::Low,
        ..Default::default()
    };
    look.lighting.enabled = true;
    look.lighting.shadow_step_deg = 0.0;
    look.lighting.min_shadow_elevation_deg = 1.0;
    // Fractional camera and a negative pivot position exercise the world-grid origin.
    let camera = Vec2::new(-3.25, -20.125);
    let foot = IVec2::new(-7, 2);
    let mut res = Resources::new();
    let mut rw = Resources::new();
    res.insert(Camera2d::new(camera));
    res.insert(vp.clone());
    res.insert(look.clone());
    res.insert(AssetServer::new(""));
    for o in lighting_fixture::load_objects()
        .values()
        .filter(|o| !o.parts.is_empty())
    {
        let image = res.get_mut::<AssetServer>().unwrap().insert(ImageAsset {
            width: o.w,
            height: o.h,
            rgba8: o.rgba.clone(),
        });
        let mut world = World::new();
        world.spawn((
            Sprite::new(image).with_pivot(IVec2::from_array(o.pivot).as_vec2()),
            Transform::from_xy(foot.x as f32, foot.y as f32),
            LightProxy::new(o.parts.clone()).with_alpha_cutoff(o.cutoff),
        ));
        let light = world.spawn((DirectionalLight::new(Vec3::Z),));
        let alpha = o.alpha();
        let caster = CpuCaster {
            foot: foot.to_array(),
            group: 1,
            parts: &o.parts,
            alpha: SpriteAlpha {
                alpha: &alpha,
                width: o.w,
                height: o.h,
                pivot: o.pivot,
            },
            alpha_cutoff: o.cutoff,
        };
        for rig in &rigs {
            let l = rig.rig.lights[0];
            *world.get::<&mut DirectionalLight>(light).unwrap() =
                DirectionalLight::new(Vec3::from_array(l.l));
            extract_look(&world, &res, &mut rw);
            extract_lighting(&world, &res, &mut rw);
            extract_sprites(&world, &res, &mut rw);
            renderer.render_frame(&rw, &res, &target);
            let mask = renderer
                .shadow_mask()
                .expect("proxy with no ShadowCaster must create a mask");
            let actual = read_texture_r8(renderer.gpu(), mask).expect("R8 readback");
            let view = engine_render::SceneView::new(camera, 1, logical);
            let origin = view.target_origin_texels();
            let rect = IRect::new(
                origin.x,
                origin.y,
                origin.x + mask.width() as i32,
                origin.y + mask.height() as i32,
            );
            let mut predicted =
                proxy_mask(&[caster], l.d, rect, look.lighting.shadow_bias_px, [0.0; 2]);
            if let Some(footprint) = footprint_x(&o.parts) {
                let spec =
                    contact_from_footprint(footprint, foot.to_array(), &ContactGeometry::REFERENCE);
                for (cast, contact) in predicted
                    .iter_mut()
                    .zip(ContactMaskCpu::new(&[spec], rect).mask)
                {
                    *cast |= contact;
                }
            }
            assert!(predicted.iter().any(|&v| v), "{} {}", o.name, rig.name);
            for (i, (&got, &expected)) in actual.iter().zip(&predicted).enumerate() {
                assert_eq!(
                    got,
                    if expected { 255 } else { 0 },
                    "{} {} at world ({}, {})",
                    o.name,
                    rig.name,
                    origin.x + i as i32 % rect.width() as i32,
                    origin.y + i as i32 / rect.width() as i32
                );
            }
            // The same scene at Medium writes packed world-height and group texels.
            let mut medium = look.clone();
            medium.quality = LookQuality::Medium;
            res.insert(medium);
            extract_look(&world, &res, &mut rw);
            extract_lighting(&world, &res, &mut rw);
            extract_sprites(&world, &res, &mut rw);
            renderer.render_frame(&rw, &res, &target);
            let (map_rect, offset, light_id, texture) = renderer.proxy_occlusion_map(0).unwrap();
            assert_eq!(light_id, light.to_bits().get());
            let data = engine_render::read_texture_rgba8(renderer.gpu(), texture).unwrap();
            let mirror = OcclusionMapCpu::build(
                &[caster],
                offset.to_array(),
                map_rect,
                &MapBuild::default(),
            );
            let mut differences = 0;
            for (i, bytes) in data.as_chunks::<4>().0.iter().enumerate() {
                let z = u16::from_le_bytes([bytes[0], bytes[1]]);
                let id = u16::from_le_bytes([bytes[2], bytes[3]]);
                if (z, id) != (mirror.zq_bits(i), mirror.id[i]) {
                    let margin =
                        engine_render::lighting::cpu::occlusion::round_margin(mirror.raw[i]);
                    let eps = 1.0 / 1024.0;
                    let x = map_rect.x0 + i as i32 % map_rect.width() as i32;
                    let y = map_rect.y0 + i as i32 / map_rect.width() as i32;
                    let rounding =
                        z.abs_diff(mirror.zq_bits(i)) == 1 && id == mirror.id[i] && margin < eps;
                    let chord_boundary = || {
                        [[eps, 0.0], [-eps, 0.0], [0.0, eps], [0.0, -eps]]
                            .into_iter()
                            .any(|shift| {
                                let perturbed = OcclusionMapCpu::build(
                                    &[caster],
                                    offset.to_array(),
                                    IRect::new(x, y, x + 1, y + 1),
                                    &MapBuild {
                                        offset: shift,
                                        ..Default::default()
                                    },
                                );
                                perturbed.id[0] == id && perturbed.zq_bits(0).abs_diff(z) <= 1
                            })
                    };
                    assert!(
                        rounding || chord_boundary(),
                        "{} {} at ({x},{y}): GPU ({z},{id}) CPU ({},{}) margin {margin}",
                        o.name,
                        rig.name,
                        mirror.zq_bits(i),
                        mirror.id[i]
                    );
                    differences += 1;
                }
            }
            assert!(
                differences * 1000 <= mirror.zq.len(),
                "{} {}: too many rounding ties",
                o.name,
                rig.name
            );
            res.insert(look.clone());
        }
    }
}

fn target(renderer: &Renderer, logical: UVec2) -> RenderTarget {
    let tex = renderer
        .gpu()
        .device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("proxy_test_output"),
            size: wgpu::Extent3d {
                width: logical.x,
                height: logical.y,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
    RenderTarget::External(ExternalTarget {
        view: tex.create_view(&Default::default()),
        size: logical,
        format: tex.format(),
    })
}

#[test]
#[cfg_attr(not(engine_gpu_tests), ignore = "needs a GPU: set ENGINE_GPU_TESTS=1")]
fn flipped_hd_atlas_palette_carving_under_scene_density_three() {
    use engine_render::{ShadowCaster, SpriteRect};
    let logical = UVec2::new(84, 64);
    let vp = ViewportConfig {
        internal_size: logical,
        scene_density: 3,
        ..Default::default()
    };
    let mut renderer = Renderer::new(common::gpu(), None, &vp);
    let target = target(&renderer, logical * 3);
    let object = lighting_fixture::load_objects()
        .remove("post_slab")
        .unwrap();
    let mut world = World::new();
    let mut assets = AssetServer::new("");
    let mut rgba = vec![255; ((object.w * 2 + 6) * (object.h * 2 + 4) * 4) as usize];
    // Red holds palette slots. Opaque padding makes a missing atlas clip observable.
    for y in 0..object.h * 2 {
        for x in 0..object.w * 2 {
            let i = ((y + 2) * (object.w * 2 + 6) + x + 3) as usize * 4;
            let a = object.rgba[((y / 2 * object.w + x / 2) * 4 + 3) as usize];
            rgba[i] = u8::from(f32::from(a) / 255.0 > object.cutoff);
        }
    }
    let img = assets.insert(ImageAsset {
        width: object.w * 2 + 6,
        height: object.h * 2 + 4,
        rgba8: rgba,
    });
    let pal = assets.insert(PaletteAsset {
        colors_per_row: 2,
        row_count: 2,
        rgba8: [
            255, 255, 255, 255, 0, 0, 0, 0, 0, 0, 0, 0, 255, 255, 255, 255,
        ]
        .to_vec(),
    });
    let slot = Sprite::indexed(img, pal, 1)
        .with_source_rect(SpriteRect::new(3, 2, object.w * 2, object.h * 2))
        .with_pivot(IVec2::from_array(object.pivot).as_vec2() * 2.0)
        .with_flip(true, false);
    let entity = world.spawn((
        slot,
        Transform {
            scale: Vec3::new(0.5, 0.5, 1.0),
            ..Default::default()
        },
        LightProxy::new(object.parts.clone())
            .with_texel_scale(0.5)
            .with_alpha_cutoff(object.cutoff),
    ));
    let l = DirectionalLight::from_shadow_screen_angle(166.0, 60.0);
    world.spawn((l,));
    let offset = l.shadow_offset_per_height().unwrap();
    let mut look = LookSettings {
        quality: LookQuality::Low,
        ..Default::default()
    };
    look.lighting.enabled = true;
    look.lighting.shadow_step_deg = 0.0;
    let camera = Vec2::new(-0.25, -3.125);
    let mut res = Resources::new();
    res.insert(Camera2d::new(camera));
    res.insert(vp);
    res.insert(assets);
    res.insert(look.clone());
    let mut rw = Resources::new();
    let read = |renderer: &mut Renderer, world: &World, rw: &mut Resources| {
        extract_look(world, &res, rw);
        extract_lighting(world, &res, rw);
        extract_sprites(world, &res, rw);
        renderer.render_frame(rw, &res, &target);
        let mask = renderer.shadow_mask().unwrap();
        read_texture_r8(renderer.gpu(), mask).unwrap()
    };
    let pixels = read(&mut renderer, &world, &mut rw);
    // Mirror the light and world-grid X coordinate to compare in authored space.
    let rect = IRect::new(-64, -48, 64, 48);
    let alpha = object.alpha();
    let caster = CpuCaster {
        foot: [0, 0],
        group: 1,
        parts: &object.parts,
        alpha: SpriteAlpha {
            alpha: &alpha,
            width: object.w,
            height: object.h,
            pivot: object.pivot,
        },
        alpha_cutoff: object.cutoff,
    };
    let expected = proxy_mask(
        &[caster],
        [-offset.x, offset.y],
        rect,
        look.lighting.shadow_bias_px,
        [0.0; 2],
    );
    let fp = footprint_x(&object.parts).unwrap();
    let contact = ContactMaskCpu::new(
        &[contact_from_footprint(
            (-fp.1, -fp.0),
            [0, 0],
            &ContactGeometry::REFERENCE,
        )],
        rect,
    );
    let size = renderer.scene_target().size();
    let origin = engine_render::SceneView::new(camera, 3, logical * 3).target_origin_texels();
    for (i, &got) in pixels.iter().enumerate() {
        let x = (origin.x + (i as u32 % size.x) as i32).div_euclid(3);
        let y = (origin.y + (i as u32 / size.x) as i32).div_euclid(3);
        let want = expected[rect.index(i64::from(-1 - x), i64::from(y)).unwrap()]
            || contact.get(i64::from(x), i64::from(y)).unwrap();
        assert_eq!(got, if want { 255 } else { 0 }, "world ({x},{y})");
    }
    world.remove_one::<LightProxy>(entity).unwrap();
    world.insert_one(entity, ShadowCaster::new(1.0)).unwrap();
    let implicit = read(&mut renderer, &world, &mut rw);
    assert!(implicit.iter().any(|&p| p != 0));
    assert_ne!(implicit, pixels);
}

#[test]
#[cfg_attr(not(engine_gpu_tests), ignore = "needs a GPU: set ENGINE_GPU_TESTS=1")]
fn high_maps_follow_two_brightest_suns_and_share_ids_across_equal_height_ties() {
    use engine_render::{LightGroup, PartShape, ProxyPart};
    let size = UVec2::new(32, 24);
    let vp = ViewportConfig {
        internal_size: size,
        ..Default::default()
    };
    let mut renderer = Renderer::new(common::gpu(), None, &vp);
    let target = target(&renderer, size);
    let mut world = World::new();
    let mut assets = AssetServer::new("");
    let image = assets.insert(ImageAsset::solid(4, 4, [255; 4]));
    let cube = |height| {
        LightProxy::new([ProxyPart::new(PartShape::Box {
            min: Vec3::new(-2.0, -2.0, 0.0),
            max: Vec3::new(2.0, 0.0, height),
        })])
    };
    world.spawn((
        Sprite::new(image.clone()),
        Transform::from_xy(0.0, 0.0),
        cube(2.84),
        LightGroup(99),
    ));
    let later = world.spawn((
        Sprite::new(image.clone()),
        Transform::from_xy(0.0, 0.0),
        cube(2.84),
        LightGroup(6),
    ));
    world.spawn((
        Sprite::new(image),
        Transform::from_xy(7.0, 0.0),
        cube(2.84),
        LightGroup(99),
    ));
    let strongest = world.spawn((DirectionalLight::new(Vec3::Z).with_intensity(3.0),));
    let next = world.spawn((DirectionalLight::from_angles(32.0, 70.0).with_intensity(1.5),));
    world.spawn((DirectionalLight::new(Vec3::Z),));
    let mut res = Resources::new();
    res.insert(assets);
    res.insert(vp);
    let mut look = LookSettings {
        quality: LookQuality::High,
        gl_quality_cap: LookQuality::High,
        ..Default::default()
    };
    look.lighting.enabled = true;
    res.insert(look.clone());
    let mut rw = Resources::new();
    let render = |renderer: &mut Renderer, world: &World, res: &Resources, rw: &mut Resources| {
        extract_look(world, res, rw);
        extract_lighting(world, res, rw);
        extract_sprites(world, res, rw);
        renderer.render_frame(rw, res, &target);
    };
    let id_at = |renderer: &Renderer, x| {
        let (rect, _, _, tex) = renderer.proxy_occlusion_map(0).unwrap();
        let data = engine_render::read_texture_rgba8(renderer.gpu(), tex).unwrap();
        let i = rect.index(x, -1).unwrap() * 4;
        (
            u16::from_le_bytes([data[i], data[i + 1]]),
            u16::from_le_bytes([data[i + 2], data[i + 3]]),
        )
    };
    render(&mut renderer, &world, &res, &mut rw);
    assert_eq!(
        renderer.proxy_occlusion_map(0).unwrap().2,
        strongest.to_bits().get()
    );
    assert_eq!(
        renderer.proxy_occlusion_map(1).unwrap().2,
        next.to_bits().get()
    );
    assert!(renderer.proxy_occlusion_map(2).is_none());
    let first = id_at(&renderer, 0);
    assert!(first.1 > 0);
    assert_eq!(id_at(&renderer, 7), first);
    // The later box's extra height still rounds to the same packed height. Raw depth wins.
    *world.get::<&mut LightProxy>(later).unwrap() = cube(2.841);
    look.quality = LookQuality::Medium;
    res.insert(look.clone());
    render(&mut renderer, &world, &res, &mut rw);
    let raised = id_at(&renderer, 0);
    assert_eq!(raised.0, first.0);
    assert_ne!(raised.1, first.1);
    assert!(renderer.proxy_occlusion_map(1).is_none());
    look.lighting.enabled = false;
    res.insert(look);
    render(&mut renderer, &world, &res, &mut rw);
    assert!(renderer.proxy_occlusion_map(0).is_none());
}
