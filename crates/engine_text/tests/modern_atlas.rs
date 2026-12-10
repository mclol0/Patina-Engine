//! Atlas placement, colour fallback and lifetime regressions using supplied font bytes.
#![cfg(feature = "modern-text")]
use engine_assets::{AssetServer, GlyphImageKind};
use engine_core::{Color, Resources, Transform, Visibility, World};
use engine_render::ExtractedSprites;
use engine_text::modern::{FontStack, ShapeStyle};
use engine_text::modern_atlas::{
    AtlasGlyph, AtlasLayout, GlyphAtlas, GlyphMode, ModernText2d, extract_modern_text2d,
};
use glam::Vec2;

fn fonts() -> FontStack {
    FontStack::new(
        "en",
        &["Patina Demo Latin", "Patina Signal Test"],
        [
            include_bytes!("../../../testdata/fonts/modern/latin.ttf").to_vec(),
            // Original test font: a rectangular red signal with a green centre, two COLR layers.
            include_bytes!("fixtures/signal-colr.ttf").to_vec(),
        ],
    )
    .unwrap()
}
fn prepare(
    text: &str,
    size: f32,
    mode: GlyphMode,
    atlas: &mut GlyphAtlas,
    fonts: &mut FontStack,
    assets: &mut AssetServer,
) -> Result<AtlasLayout, String> {
    let shaped = fonts.shape(
        text,
        ShapeStyle {
            font_size: size,
            line_height: size * 1.25,
            ..Default::default()
        },
    )?;
    atlas.prepare(fonts, &shaped, mode, assets)
}
fn pixels(g: &AtlasGlyph, assets: &AssetServer) -> Vec<[u8; 4]> {
    let image = assets.get(&g.image).unwrap();
    let r = g.source;
    (r.y..r.y + r.height)
        .flat_map(|y| {
            (r.x..r.x + r.width).map(move |x| {
                let i = ((y * image.width + x) * 4) as usize;
                image.rgba8[i..i + 4].try_into().unwrap()
            })
        })
        .collect()
}
#[test]
fn msdf_is_multichannel_reused_across_sizes_and_namespaced() {
    let mut f = fonts();
    let mut a = GlyphAtlas::new(128, 2).unwrap();
    let mut assets = AssetServer::new("");
    let one = prepare("A A", 24., GlyphMode::Msdf, &mut a, &mut f, &mut assets).unwrap();
    assert_eq!(one.glyphs.len(), 2);
    let g = &one.glyphs[0];
    assert_eq!(g.source, one.glyphs[1].source);
    assert_eq!(g.cluster, 0..1);
    assert_eq!(one.glyphs[1].cluster, 2..3);
    let p = pixels(g, &assets);
    assert!(p.iter().any(|c| c[0].abs_diff(c[1]) > 24));
    assert!(
        p.iter()
            .any(|c| c[0].min(c[1]).max(c[0].max(c[1]).min(c[2])) > 160)
    );
    assert_eq!(p[0], [0, 0, 0, 255]);
    assert_eq!(assets.glyph_page_kind(&g.image), Some(GlyphImageKind::Msdf));
    let rev = assets.revision(&g.image);
    let bigger = prepare("A", 48., GlyphMode::Msdf, &mut a, &mut f, &mut assets).unwrap();
    assert_eq!(bigger.glyphs[0].source, g.source);
    assert_eq!(bigger.glyphs[0].size, 2. * g.size);
    assert_eq!(assets.revision(&g.image), rev);
    let mut other = fonts();
    let original = f.shape("A", ShapeStyle::default()).unwrap();
    assert!(
        a.prepare(&mut other, &original, GlyphMode::Msdf, &mut assets)
            .unwrap_err()
            .contains("different font stack")
    );
    let distinct = prepare("A", 24., GlyphMode::Msdf, &mut a, &mut other, &mut assets).unwrap();
    assert_ne!(distinct.glyphs[0].source, g.source);
    assert_eq!(a.page_count(), 1);
}

#[test]
fn colour_font_falls_back_and_both_page_kinds_draw_in_world_and_ui() {
    let mut f = fonts();
    let mut a = GlyphAtlas::new(128, 3).unwrap();
    let mut assets = AssetServer::new("");
    let layout = prepare(
        "A\u{e000}",
        24.,
        GlyphMode::Msdf,
        &mut a,
        &mut f,
        &mut assets,
    )
    .unwrap();
    assert_eq!(a.page_count(), 2);
    let [msdf, colour] = layout.glyphs.as_slice() else {
        panic!("expected two visible glyphs");
    };
    assert_eq!(msdf.mode, GlyphMode::Msdf);
    assert_eq!(colour.mode, GlyphMode::Raster);
    let p = pixels(colour, &assets);
    assert!(p.iter().any(|c| c[0] > 180 && c[1] < 60 && c[3] > 225));
    assert!(p.iter().any(|c| c[1] > 180 && c[0] < 70 && c[3] > 225));
    let mut quads = Vec::new();
    layout.push_ui(&mut quads, Vec2::new(11., 13.), 2., Color::WHITE);
    assert_eq!(quads.len(), 2);
    assert_eq!(quads[1].source, Some(colour.source));
    assert_eq!(quads[1].size, colour.source.size() * 2);
    let text = ModernText2d {
        layout: layout.clone(),
        scale: 2.,
        tint: Color::WHITE,
    };
    let mut world = World::new();
    let transform = Transform::from_xy(50., 25.).with_scale_2d(2.);
    world.spawn((text.clone(), transform));
    world.spawn((text, Visibility { visible: false }));
    let mut render = Resources::new();
    extract_modern_text2d(&world, &Resources::new(), &mut render);
    let sprites = &render.get::<ExtractedSprites>().unwrap().sprites;
    assert_eq!(sprites.len(), 2);
    assert_eq!(
        sprites[0].translation.truncate(),
        transform.xy() + msdf.position * 4.
    );
    assert_eq!(sprites[1].image, colour.image);
}

#[test]
fn full_cache_and_clear_preserve_live_layouts() {
    let mut f = fonts();
    let mut a = GlyphAtlas::new(38, 1).unwrap();
    let mut assets = AssetServer::new("");
    // The canonical outline plus padding is taller than this page. The hinted raster fits.
    let old = prepare("A", 18., GlyphMode::Msdf, &mut a, &mut f, &mut assets).unwrap();
    assert_eq!(old.glyphs[0].mode, GlyphMode::Raster);
    let before = pixels(&old.glyphs[0], &assets);
    let error = prepare(
        "ABCDEFGHIJKLMNOPQRSTUVWXYZ",
        21.,
        GlyphMode::Raster,
        &mut a,
        &mut f,
        &mut assets,
    )
    .unwrap_err();
    assert!(error.contains("1-page budget"));
    assert_eq!(a.page_count(), 1);
    assert_eq!(before, pixels(&old.glyphs[0], &assets));
    a.clear();
    assert_eq!(a.page_count(), 0);
    let next = prepare("C", 18., GlyphMode::Raster, &mut a, &mut f, &mut assets).unwrap();
    assert_ne!(old.glyphs[0].image, next.glyphs[0].image);
    assets.pump(&mut Resources::new());
    assert_eq!(before, pixels(&old.glyphs[0], &assets));
    assert!(GlyphAtlas::new(2048, 5).is_err());
}
