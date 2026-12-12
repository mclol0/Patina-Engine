//! Read production World2d masks, packed height maps, and shaded sprite bytes
//! against the CPU mirror on the authored L0 reference objects and lighting rigs.
#![cfg(not(target_family = "wasm"))]

mod common;
mod lighting_fixture;

use engine_assets::{AssetServer, ImageAsset, PaletteAsset};
use engine_core::{Color, Resources, Transform, ViewportConfig, World};
use engine_render::lighting::cpu::{
    IRect,
    contact::{ContactGeometry, ContactMaskCpu, contact_from_footprint, footprint_x},
    occlusion::{CpuCaster, MapBuild, OcclusionMapCpu, SpriteAlpha, proxy_mask},
    receive::{
        CpuEmissive, ExitSets, LitFrameCpu, ReceiverMaskCpu, ReceiverMode, SpriteReceiver,
        light_sprite,
    },
    shade::{CpuLamp, CpuShadeSettings},
    srgb::{decode, unit_tint},
};
use engine_render::{
    Camera2d, DirectionalLight, ExternalTarget, LightHeight, LightProxy, LightReference, LitMode,
    LitSurface, LookQuality, LookSettings, PointLight2d, ReceiverMask, RenderTarget, Renderer,
    SkyLight, Sprite, extract_lighting, extract_look, extract_sprites, read_texture_r8,
};
use glam::{IVec2, UVec2, Vec2, Vec3};

// These tests create independent adapters and devices. Keep Mesa shader compilation
// and teardown serial within this process on software Vulkan runners.
static DEVICE: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
#[cfg_attr(not(engine_gpu_tests), ignore = "needs a GPU: set ENGINE_GPU_TESTS=1")]
fn world2d_mask_maps_and_lit_receivers_match_four_reference_rigs() {
    let _device = DEVICE.lock().unwrap_or_else(|e| e.into_inner());
    let logical = UVec2::new(400, 400);
    let vp = ViewportConfig {
        internal_size: logical,
        ..ViewportConfig::default()
    };
    let mut renderer = Renderer::new(common::gpu(), None, &vp);
    let dense_targets = [
        target(&renderer, logical * 2),
        target(&renderer, logical * 3),
    ];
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
    let camera = Vec2::new(-3.25, -60.125);
    let foot = IVec2::new(-7, 2);
    let mut res = Resources::new();
    let mut rw = Resources::new();
    res.insert(Camera2d::new(camera));
    res.insert(vp.clone());
    res.insert(look.clone());
    res.insert(AssetServer::new(""));
    let sun_for = |r: &lighting_fixture::Rig| {
        DirectionalLight::new(Vec3::from_array(r.rig.lights[0].l))
            .with_color(Vec3::from_array(r.color))
            .with_intensity(r.intensity)
    };
    let sky_for = |r: &lighting_fixture::Rig| {
        SkyLight::new(
            Vec3::from_array(r.rig.sky.sky),
            Vec3::from_array(r.rig.sky.bounce),
        )
    };
    res.insert(LightReference::new(&sun_for(&rigs[0]), sky_for(&rigs[0])));
    let mut neutral = 0;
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
        let mut proxy = LightProxy::new(o.parts.clone())
            .with_alpha_cutoff(o.cutoff)
            .with_wrap(o.wrap)
            .with_normal_strength(o.ns);
        if let Some(mask) = &o.rmask {
            let handle = res.get_mut::<AssetServer>().unwrap().insert(ImageAsset {
                width: o.w,
                height: o.h,
                rgba8: mask
                    .iter()
                    .flat_map(|v| if *v { [255; 4] } else { [0, 0, 0, 255] })
                    .collect(),
            });
            proxy = proxy.with_receiver_mask(ReceiverMask::new(handle, o.rmask_group.unwrap()));
        }
        let entity = world.spawn((
            Sprite::new(image).with_pivot(IVec2::from_array(o.pivot).as_vec2()),
            Transform::from_xy(foot.x as f32, foot.y as f32),
            proxy,
            LitSurface::new(if o.ground {
                LitMode::Ground
            } else {
                LitMode::Proxy
            })
            .with_readability_floor(o.floor),
        ));
        if let Some(emissive) = &o.emissive {
            world.insert_one(entity, emissive.clone()).unwrap();
        }
        let mut lamps = Vec::new();
        for lamp in &o.lights {
            let pos = [
                foot.x as f32 + lamp.pos[0],
                foot.y as f32 + lamp.pos[1],
                lamp.pos[2],
            ];
            let [r, g, b] = lamp.color;
            world.spawn((
                PointLight2d::new(Color::from_rgba8(r, g, b, 255), lamp.radius)
                    .with_intensity(lamp.intensity)
                    .with_bands(lamp.bands),
                Transform::from_xy(pos[0], pos[1]),
                LightHeight::ground(pos[2]),
            ));
            lamps.push(CpuLamp {
                pos,
                color: lamp.color.map(decode),
                intensity: lamp.intensity,
                radius: lamp.radius,
                bands: lamp.bands,
            });
        }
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
            *world.get::<&mut DirectionalLight>(light).unwrap() = sun_for(rig);
            res.insert(sky_for(rig));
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
            medium.lighting.exposure = rig.rig.exposure;
            medium.lights.intensity = rig.rig.lamp_scale;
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
            let specs: Vec<_> = footprint_x(&o.parts)
                .map(|x| contact_from_footprint(x, foot.to_array(), &ContactGeometry::REFERENCE))
                .into_iter()
                .collect();
            let contact = ContactMaskCpu::new(&specs, rect);
            let mut live = rig.rig.clone();
            live.lights[0].d = offset.to_array();
            let frame = LitFrameCpu {
                rig: &live,
                maps: &[Some(&mirror)],
                perturbed: &[],
                contact: &contact,
                lamps: &lamps,
                settings: &CpuShadeSettings::from_settings(&look.lighting),
            };
            let recv = SpriteReceiver {
                foot: foot.to_array(),
                pivot: o.pivot,
                width: o.w,
                height: o.h,
                group: 1,
                mode: if o.ground {
                    ReceiverMode::Ground
                } else {
                    ReceiverMode::Proxy
                },
                parts: &o.parts,
                exits: &ExitSets::new(&o.parts),
                mask: o.rmask.as_deref().map(|m| ReceiverMaskCpu {
                    inside: m,
                    group: o.rmask_group.unwrap(),
                }),
                normal_strength: o.ns,
                wrap: o.wrap,
                readability_floor: o.floor,
                emissive: o.emissive.as_ref().map(|e| CpuEmissive {
                    emissive: e,
                    tint_unit: o.tint.map(unit_tint),
                }),
            };
            let texels = light_sprite(&recv, &o.rgba, &frame);
            // Exercise reconstruction, receiver masks and emissive on fractional
            // cameras at D = 1 and on both HD grids.
            for (i, output) in [&target, &dense_targets[0], &dense_targets[1]]
                .into_iter()
                .enumerate()
            {
                let density = i as u32 + 1;
                if density > 1 && !matches!(o.name, "hut_y" | "gable_house" | "tree_drape") {
                    break;
                }
                let view = engine_render::SceneView::new(camera, density, logical * density);
                if density > 1 {
                    res.insert(ViewportConfig {
                        scene_density: density,
                        ..vp.clone()
                    });
                    extract_lighting(&world, &res, &mut rw);
                    extract_sprites(&world, &res, &mut rw);
                    renderer.render_frame(&rw, &res, output);
                }
                assert_eq!(renderer.scene_target().size(), view.target_size());
                let scene = engine_render::read_texture_rgba8(
                    renderer.gpu(),
                    renderer.scene_target().color_texture(),
                )
                .unwrap();
                let painted_frame = if rig.rig.is_reference {
                    let active = res.get::<LookSettings>().unwrap().clone();
                    let mut off = active.clone();
                    off.lighting.enabled = false;
                    res.insert(off);
                    extract_look(&world, &res, &mut rw);
                    extract_lighting(&world, &res, &mut rw);
                    extract_sprites(&world, &res, &mut rw);
                    renderer.render_frame(&rw, &res, output);
                    let bytes = engine_render::read_texture_rgba8(
                        renderer.gpu(),
                        renderer.scene_target().color_texture(),
                    )
                    .unwrap();
                    res.insert(active);
                    extract_look(&world, &res, &mut rw);
                    Some(bytes)
                } else {
                    None
                };
                neutral += compare_receivers(
                    &scene,
                    painted_frame.as_deref(),
                    &texels,
                    o,
                    rig.name,
                    view,
                    foot,
                    density,
                );
            }
            res.insert(vp.clone());
            res.insert(look.clone());
        }
    }
    assert!(
        neutral > 1000,
        "reference rig passthrough coverage: {neutral}"
    );
}

#[allow(clippy::too_many_arguments)]
fn compare_receivers(
    pixels: &[u8],
    baseline: Option<&[u8]>,
    texels: &[engine_render::lighting::cpu::receive::LitTexel],
    o: &lighting_fixture::Object,
    rig: &str,
    view: engine_render::SceneView,
    foot: IVec2,
    density: u32,
) -> usize {
    let origin = view.target_origin_texels();
    let size = view.target_size().as_ivec2();
    let mut neutral = 0;
    let mut ties = 0;
    let mut opaque = 0;
    for t in texels {
        let p = foot - IVec2::from_array(o.pivot) + IVec2::new(t.col as i32, t.row as i32);
        let painted = &o.rgba[(t.row * o.w + t.col) as usize * 4..][..4];
        for y in 0..density as i32 {
            for x in 0..density as i32 {
                let at = p * density as i32 - origin + IVec2::new(x, y);
                assert!(
                    at.min_element() >= 0 && at.cmplt(size).all(),
                    "entire {} fixture must fit at D={density}, pixel {at:?}",
                    o.name
                );
                let i = (at.y * size.x + at.x) as usize * 4;
                let got = &pixels[i..i + 3];
                if t.shade.passthrough {
                    let base = baseline.expect("passthrough only for the reference rig");
                    assert_eq!(
                        &pixels[i..i + 4],
                        &base[i..i + 4],
                        "{} {rig} D={density} neutral {p:?}",
                        o.name
                    );
                    neutral += 1;
                }
                if painted[3] != 255 {
                    continue;
                }
                if got != t.shade.out {
                    assert!(
                        t.margins.encode < engine_render::lighting::cpu::TIE_EPS_BAND
                            && got.iter().zip(t.shade.out).all(|(a, b)| a.abs_diff(b) <= 1),
                        "{} {rig} D={density} at {p:?} GPU {got:?} CPU {t:?}",
                        o.name
                    );
                    ties += 1;
                }
                opaque += 1;
            }
        }
    }
    assert!(
        opaque > 0 && ties * 1000 <= opaque,
        "{} {rig} D={density} {ties} ties in {opaque} opaque texels",
        o.name
    );
    neutral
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
    let _device = DEVICE.lock().unwrap_or_else(|e| e.into_inner());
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
    let _device = DEVICE.lock().unwrap_or_else(|e| e.into_inner());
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
    assert!(
        renderer.proxy_occlusion_texture_bytes() > 0,
        "Lit retains packed color and depth attachments"
    );
    // Freeze the projected sun when accessibility preferences change. Live
    // intensities may still hand the map to a second sun; each keeps its own angle.
    res.get_mut::<ViewportConfig>().unwrap().reduced_motion = true;
    res.insert(engine_render::LightingPeriod(7));
    render(&mut renderer, &world, &res, &mut rw);
    let frozen = renderer.proxy_occlusion_map(0).unwrap().1;
    *world.get::<&mut DirectionalLight>(strongest).unwrap() =
        DirectionalLight::from_angles(110.0, 65.0).with_intensity(3.0);
    render(&mut renderer, &world, &res, &mut rw);
    assert_eq!(renderer.proxy_occlusion_map(0).unwrap().1, frozen);
    world.get::<&mut DirectionalLight>(next).unwrap().intensity = 4.0;
    render(&mut renderer, &world, &res, &mut rw);
    assert_eq!(
        renderer.proxy_occlusion_map(0).unwrap().2,
        next.to_bits().get()
    );
    world.get::<&mut DirectionalLight>(next).unwrap().intensity = 1.5;
    render(&mut renderer, &world, &res, &mut rw);
    assert_eq!(renderer.proxy_occlusion_map(0).unwrap().1, frozen);
    res.insert(engine_render::LightingPeriod(8));
    render(&mut renderer, &world, &res, &mut rw);
    let second = renderer.proxy_occlusion_map(0).unwrap().1;
    assert_ne!(second, frozen);
    res.get_mut::<ViewportConfig>().unwrap().reduced_motion = false;
    *world.get::<&mut DirectionalLight>(strongest).unwrap() =
        DirectionalLight::new(Vec3::Z).with_intensity(3.0);
    render(&mut renderer, &world, &res, &mut rw);
    assert_eq!(renderer.proxy_occlusion_map(0).unwrap().1, frozen);
    look.lighting.enabled = false;
    res.insert(look);
    render(&mut renderer, &world, &res, &mut rw);
    assert!(renderer.proxy_occlusion_map(0).is_none());
    assert_eq!(
        renderer.proxy_occlusion_texture_bytes(),
        0,
        "switching Off releases both cached height maps and depth attachments"
    );
    let mut low = res.get::<LookSettings>().unwrap().clone();
    low.lighting.enabled = true;
    low.quality = LookQuality::Low;
    res.insert(low);
    render(&mut renderer, &world, &res, &mut rw);
    assert_eq!(
        renderer.proxy_occlusion_texture_bytes(),
        0,
        "Low uses the existing R8 shadow mask"
    );
}

#[test]
#[cfg_attr(not(engine_gpu_tests), ignore = "needs a GPU: set ENGINE_GPU_TESTS=1")]
fn snapped_ground_lamp_spot_cone_and_absolute_reference_match_shading() {
    use engine_render::{
        SpotLight,
        lighting::cpu::{
            CARD_NORMAL, UP,
            shade::{ShadeIn, shade},
        },
    };
    let _device = DEVICE.lock().unwrap_or_else(|e| e.into_inner());
    let size = UVec2::new(36, 24);
    let vp = ViewportConfig {
        internal_size: size,
        ..Default::default()
    };
    let mut renderer = Renderer::new(common::gpu(), None, &vp);
    let out = target(&renderer, size);
    let mut res = Resources::new();
    let mut rw = Resources::new();
    let mut world = World::new();
    let mut assets = AssetServer::new("");
    let albedo = [95, 114, 151];
    let img = assets.insert(ImageAsset::solid(
        size.x,
        size.y,
        [albedo[0], albedo[1], albedo[2], 255],
    ));
    let sprite = world.spawn((
        Sprite::new(img).with_pivot(Vec2::ZERO),
        LitSurface::new(LitMode::Ground),
        Transform::from_xy(0.0, 0.0),
    ));
    let reference = lighting_fixture::load_rigs().0.remove(0);
    let sun = DirectionalLight::new(Vec3::from_array(reference.rig.lights[0].l))
        .with_color(Vec3::from_array(reference.color))
        .with_intensity(reference.intensity)
        .with_shadows(false);
    world.spawn((sun,));
    let sky = SkyLight::new(
        Vec3::from_array(reference.rig.sky.sky),
        Vec3::from_array(reference.rig.sky.bounce),
    );
    res.insert(LightReference::new(&sun, sky));
    res.insert(sky);
    let lamp_color = Color::from_rgba8(252, 105, 65, 255);
    let light = PointLight2d::new(lamp_color, 8.0).with_intensity(2.0);
    world.spawn((
        light,
        LightHeight::ground(0.0),
        Transform::from_xy(6.35, 8.125),
    ));
    let spot = SpotLight::new(lamp_color, 9.0, Vec3::X)
        .with_intensity(2.0)
        .with_cone(10.0, 25.0);
    world.spawn((
        spot,
        LightHeight::ground(0.0),
        Transform::from_xy(20.6, 8.125),
    ));
    let mut look = LookSettings {
        quality: LookQuality::High,
        gl_quality_cap: LookQuality::High,
        ..Default::default()
    };
    look.lighting.enabled = true;
    look.lights.intensity = 1.0;
    let black = assets.insert(engine_render::grade_lut_from_fn(4, |_| [0; 3]));
    look.grade.lut = Some(black);
    let settings = CpuShadeSettings::from_settings(&look.lighting);
    res.insert(assets);
    res.insert(look);
    res.insert(vp);
    res.insert(Camera2d::new(size.as_vec2() * 0.5));
    let mut rig = reference.rig.clone();
    rig.lamp_scale = 1.0;
    let lamp = CpuLamp {
        pos: [6.0, 8.0, 0.0],
        color: [252, 105, 65].map(decode),
        intensity: 2.0,
        radius: 8.0,
        bands: 4,
    };
    let origin =
        engine_render::SceneView::new(size.as_vec2() * 0.5, 1, size).target_origin_texels();
    for mode in [LitMode::Ground, LitMode::Absolute, LitMode::Unlit] {
        *world.get::<&mut LitSurface>(sprite).unwrap() = LitSurface::new(mode);
        extract_look(&world, &res, &mut rw);
        extract_lighting(&world, &res, &mut rw);
        extract_sprites(&world, &res, &mut rw);
        renderer.render_frame(&rw, &res, &out);
        let data = engine_render::read_texture_rgba8(
            renderer.gpu(),
            renderer.scene_target().color_texture(),
        )
        .unwrap();
        res.get_mut::<LookSettings>().unwrap().grade.enabled = true;
        extract_look(&world, &res, &mut rw);
        renderer.render_frame(&rw, &res, &out);
        let graded = engine_render::read_texture_rgba8(
            renderer.gpu(),
            renderer.scene_target().color_texture(),
        )
        .unwrap();
        res.get_mut::<LookSettings>().unwrap().grade.enabled = false;
        let mut reached = 0;
        for y in 0..size.y {
            for x in 0..size.x {
                let p = Vec3::new(x as f32 + 0.5, y as f32 + 0.5, 0.0);
                let cone_ray = p - Vec3::new(21.0, 8.0, 0.0);
                let lo = 25f32.to_radians().cos();
                let hi = 10f32.to_radians().cos();
                let u = ((cone_ray.normalize().x - lo) / (hi - lo)).clamp(0.0, 1.0);
                let spot_lamp = CpuLamp {
                    pos: [21.0, 8.0, 0.0],
                    radius: 9.0,
                    intensity: 2.0 * u * u * (3.0 - 2.0 * u),
                    ..lamp
                };
                let lights = if u > 0.0 {
                    [lamp, spot_lamp].to_vec()
                } else {
                    vec![lamp]
                };
                let expected = shade(
                    &ShadeIn {
                        albedo,
                        n: if mode == LitMode::Ground {
                            UP
                        } else {
                            CARD_NORMAL
                        },
                        p: p.to_array(),
                        h: 0.0,
                        vis: &[1.0],
                        ao_contact: false,
                        wrap: settings.ground_wrap,
                        emissive: 0.0,
                        floor: 0.0,
                        relative: mode != LitMode::Absolute,
                        tint_unit: None,
                    },
                    &rig,
                    &lights,
                    &settings,
                );
                let idx = ((y as i32 - origin.y) * renderer.scene_target().size().x as i32
                    + x as i32
                    - origin.x) as usize
                    * 4;
                let want = if mode == LitMode::Unlit {
                    albedo
                } else {
                    expected.out
                };
                assert_eq!(&data[idx..idx + 3], want, "{mode:?} at {p:?}");
                let share = if mode == LitMode::Unlit {
                    0
                } else {
                    expected.share
                };
                let want_graded =
                    want.map(|c| ((u16::from(c) * u16::from(share) + 127) / 255) as u8);
                assert_eq!(
                    &graded[idx..idx + 3],
                    want_graded,
                    "{mode:?} bypass at {p:?}, lamp share {share}"
                );
                reached += usize::from(want != albedo);
            }
        }
        if mode != LitMode::Unlit {
            assert!(reached > 10);
        }
    }
    // An opaque, unlit particle over a lamp pool must receive the ordinary
    // LUT. It clears the share beneath its footprint in the same render pass.
    use engine_render::particles::{
        ParticleEmitter2d, ParticleStyle, extract_particles, step_particles,
    };
    *world.get::<&mut LitSurface>(sprite).unwrap() = LitSurface::new(LitMode::Ground);
    res.get_mut::<LookSettings>().unwrap().grade.enabled = true;
    let white = res
        .get_mut::<AssetServer>()
        .unwrap()
        .insert(ImageAsset::solid(1, 1, [255; 4]));
    let mut emitter = ParticleEmitter2d::new(
        std::sync::Arc::new(ParticleStyle::new(white, Vec2::splat(4.0))),
        42,
    );
    emitter.burst(1);
    world.spawn((emitter, Transform::from_xy(6.0, 8.0)));
    extract_look(&world, &res, &mut rw);
    extract_lighting(&world, &res, &mut rw);
    extract_sprites(&world, &res, &mut rw);
    let probe = |renderer: &Renderer| {
        let data = engine_render::read_texture_rgba8(
            renderer.gpu(),
            renderer.scene_target().color_texture(),
        )
        .unwrap();
        let i =
            ((8 - origin.y) * renderer.scene_target().size().x as i32 + 6 - origin.x) as usize * 4;
        [data[i], data[i + 1], data[i + 2]]
    };
    renderer.render_frame(&rw, &res, &out);
    assert_ne!(
        probe(&renderer),
        [0; 3],
        "lamp must contribute before the particle covers it"
    );
    step_particles(&mut world, &mut res);
    extract_particles(&world, &res, &mut rw);
    renderer.render_frame(&rw, &res, &out);
    assert_eq!(
        probe(&renderer),
        [0; 3],
        "opaque unlit particle gets full black LUT"
    );
}

#[test]
#[cfg_attr(not(engine_gpu_tests), ignore = "needs a GPU: set ENGINE_GPU_TESTS=1")]
fn hd_indexed_card_shades_each_source_texel_at_its_rendered_center() {
    use engine_render::{
        SpriteRect,
        lighting::cpu::{
            CARD_NORMAL,
            shade::{ShadeIn, shade},
        },
    };
    let _device = DEVICE.lock().unwrap_or_else(|e| e.into_inner());
    let logical = UVec2::splat(20);
    let vp = ViewportConfig {
        internal_size: logical,
        scene_density: 2,
        ..Default::default()
    };
    let mut renderer = Renderer::new(common::gpu(), None, &vp);
    let output = target(&renderer, logical * 2);
    let mut res = Resources::new();
    let mut rw = Resources::new();
    let mut world = World::new();
    let mut assets = AssetServer::new("");
    let img = assets.insert(ImageAsset::solid(24, 24, [1, 0, 0, 255]));
    let albedo = [89, 144, 101];
    let pal = assets.insert(PaletteAsset {
        colors_per_row: 2,
        row_count: 1,
        rgba8: vec![12, 19, 33, 255, albedo[0], albedo[1], albedo[2], 255],
    });
    // A 16x16 source frame covers eight world pixels, offset half a pixel.
    let sprite = Sprite::indexed(img, pal, 0)
        .with_source_rect(SpriteRect::new(3, 2, 16, 16))
        .with_pivot(Vec2::new(8., 16.))
        .with_flip(true, false);
    world.spawn((
        sprite,
        LitSurface::new(LitMode::Card),
        Transform {
            position: Vec3::new(0.5, 4.5, 0.),
            scale: Vec3::new(0.5, 0.5, 1.),
            ..Default::default()
        },
    ));
    let r = lighting_fixture::load_rigs().0.remove(0);
    let sun = DirectionalLight::new(Vec3::from_array(r.rig.lights[0].l))
        .with_color(Vec3::from_array(r.color))
        .with_intensity(r.intensity)
        .with_shadows(false);
    let sky = SkyLight::new(
        Vec3::from_array(r.rig.sky.sky),
        Vec3::from_array(r.rig.sky.bounce),
    );
    let mut rig = r.rig;
    rig.lamp_scale = 1.0;
    world.spawn((sun,));
    res.insert(LightReference::new(&sun, sky));
    res.insert(sky);
    let color = [255, 191, 217];
    let lamp = CpuLamp {
        pos: [-2.5, 2.5, 4.],
        color: color.map(decode),
        radius: 4.25,
        intensity: 2.0,
        bands: 8,
    };
    world.spawn((
        PointLight2d::new(
            Color::from_rgba8(color[0], color[1], color[2], 255),
            lamp.radius,
        )
        .with_intensity(lamp.intensity)
        .with_bands(lamp.bands),
        LightHeight::ground(4.0),
        Transform::from_xy(lamp.pos[0], lamp.pos[1]),
    ));
    let mut look = LookSettings {
        quality: LookQuality::Medium,
        ..Default::default()
    };
    look.lighting.enabled = true;
    look.lights.intensity = 1.0;
    let settings = CpuShadeSettings::from_settings(&look.lighting);
    res.insert(look);
    res.insert(vp);
    res.insert(assets);
    extract_look(&world, &res, &mut rw);
    extract_lighting(&world, &res, &mut rw);
    extract_sprites(&world, &res, &mut rw);
    renderer.render_frame(&rw, &res, &output);
    let data =
        engine_render::read_texture_rgba8(renderer.gpu(), renderer.scene_target().color_texture())
            .unwrap();
    let view = engine_render::SceneView::new(Vec2::ZERO, 2, logical * 2);
    let oracle = |plane: Vec2| {
        let h = (4.5 - plane.y).max(0.);
        shade(
            &ShadeIn {
                albedo,
                n: CARD_NORMAL,
                p: [plane.x, plane.y + h, h],
                h,
                vis: &[1.0],
                ao_contact: false,
                wrap: settings.ground_wrap,
                emissive: 0.0,
                floor: 0.0,
                relative: true,
                tint_unit: None,
            },
            &rig,
            &[lamp],
            &settings,
        )
        .out
    };
    let mut distinguish = 0;
    for y in 0..16 {
        for x in 0..16 {
            let texel = IVec2::new(-7 + x, -7 + y);
            let p = (texel.as_vec2() + Vec2::splat(0.5)) / 2.;
            let sample = texel - view.target_origin_texels();
            let i = (sample.y * renderer.scene_target().size().x as i32 + sample.x) as usize * 4;
            let correct = oracle(p);
            assert_eq!(&data[i..i + 3], correct, "HD sample at {p:?}");
            distinguish += usize::from(correct != oracle(p.floor() + Vec2::splat(0.5)));
        }
    }
    assert!(
        distinguish > 10,
        "fixture distinguishes neighboring HD texels"
    );
}

#[test]
#[cfg_attr(not(engine_gpu_tests), ignore = "needs a GPU: set ENGINE_GPU_TESTS=1")]
fn fractional_hd_caster_and_sprite_share_the_same_snapped_origin() {
    use engine_render::{PartShape, ProxyPart};
    let _device = DEVICE.lock().unwrap_or_else(|e| e.into_inner());
    let size = UVec2::splat(24);
    let vp = ViewportConfig {
        internal_size: size,
        scene_density: 2,
        ..Default::default()
    };
    let mut renderer = Renderer::new(common::gpu(), None, &vp);
    let output = target(&renderer, size * 2);
    let mut assets = AssetServer::new("");
    let image = assets.insert(ImageAsset::solid(2, 2, [255; 4]));
    let mut world = World::new();
    // Only the column centred at 4.5 intersects this narrow upright. Snapping the
    // source to 5.0 at D=2 loses the entire caster from both maps.
    world.spawn((
        Sprite::new(image),
        Transform::from_xy(4.5, 1.0),
        LightProxy::new([ProxyPart::new(PartShape::Box {
            min: Vec3::new(0., -1., 0.),
            max: Vec3::new(0.25, 1., 2.),
        })]),
    ));
    world.spawn((DirectionalLight::new(Vec3::Z),));
    let mut res = Resources::new();
    res.insert(assets);
    res.insert(vp);
    let mut look = LookSettings {
        quality: LookQuality::Low,
        ..Default::default()
    };
    look.lighting.enabled = true;
    look.shadows.contact_height = 0.0;
    let mut rw = Resources::new();
    for quality in [LookQuality::Low, LookQuality::Medium] {
        look.quality = quality;
        res.insert(look.clone());
        extract_look(&world, &res, &mut rw);
        extract_lighting(&world, &res, &mut rw);
        extract_sprites(&world, &res, &mut rw);
        renderer.render_frame(&rw, &res, &output);
        if quality == LookQuality::Low {
            let tex = renderer.shadow_mask().unwrap();
            let bytes = read_texture_r8(renderer.gpu(), tex).unwrap();
            let origin =
                engine_render::SceneView::new(Vec2::ZERO, 2, size * 2).target_origin_texels();
            let p = IVec2::new(8, 2) - origin;
            assert_eq!(bytes[(p.y * tex.width() as i32 + p.x) as usize], 255);
        } else {
            let (bounds, _, _, tex) = renderer.proxy_occlusion_map(0).unwrap();
            let bytes = engine_render::read_texture_rgba8(renderer.gpu(), tex).unwrap();
            let i = bounds.index(4, 1).unwrap() * 4;
            assert_eq!(&bytes[i..i + 4], &[32, 0, 1, 0]);
        }
    }
}
