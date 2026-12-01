//! Display-list & layout regression tests for `T-104` (`@claude` `#845` visual polish):
//! (a) `While You Were Away` digest panel background alpha `>= 235` (`>= 92.1%`),
//! (b) `"640x360 1x fit"` debug label absent from rendered UI and source,
//! (c) Section 5 (`"5. Resume"`) rendered as a unified card matching Sections 1-4 containing
//!     `"Back to where I left off"` inside `640x360` `1x` (`14 px` symmetric outer margins, `0` clipping),
//! (d) Start Screen template icon rects are exact `32.0 x 32.0` (`2x` whole-number integer scale)
//!     with all 8 `4x2` template cards completely above the status bar at `1440x900` and `1024x640`.

#![cfg(not(target_arch = "wasm32"))]

use egui::epaint::{RectShape, Shape, TextShape};
use egui::{Pos2, RawInput, Rect, TextureOptions, vec2};
use engine_editor::theme::install_studio_fonts;
use engine_editor::ui::{StudioUiInteraction, draw_studio_ui};
use engine_editor::viewport_gpu::StudioAtlasData;
use engine_editor::{StudioModal, StudioState};

type FrameShapes = (
    egui::TextureId,
    Vec<RectShape>,
    Vec<TextShape>,
    Vec<(egui::TextureId, Rect)>,
);

fn flatten_shapes(
    shapes: &[Shape],
    rects: &mut Vec<RectShape>,
    texts: &mut Vec<TextShape>,
    meshes: &mut Vec<(egui::TextureId, Rect)>,
) {
    for shape in shapes {
        match shape {
            Shape::Vec(inner) => flatten_shapes(inner, rects, texts, meshes),
            Shape::Rect(r) => rects.push(r.clone()),
            Shape::Text(t) => texts.push(t.clone()),
            Shape::Mesh(m) => meshes.push((m.texture_id, m.calc_bounds())),
            _ => {}
        }
    }
}

fn run_studio_frame(studio: &mut StudioState, width: f32, height: f32) -> FrameShapes {
    let ctx = egui::Context::default();
    install_studio_fonts(&ctx);
    ctx.set_pixels_per_point(1.0);

    let atlas = StudioAtlasData::build();
    let atlas_tex = ctx.load_texture(
        "test_studio_atlas",
        atlas.to_egui_color_image(),
        TextureOptions::NEAREST,
    );
    let vp_img = egui::ColorImage::filled([640, 360], egui::Color32::from_rgb(40, 70, 40));
    let vp_tex = ctx.load_texture("test_vp_tex", vp_img, TextureOptions::NEAREST);

    let mut ui_state = StudioUiInteraction::new();
    let mut rects = Vec::new();
    let mut texts = Vec::new();
    let mut meshes = Vec::new();

    // Run 2 frames so theme + font metrics settle deterministically.
    for frame in 0..2 {
        rects.clear();
        texts.clear();
        meshes.clear();
        let mut raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, height))),
            time: Some(f64::from(frame) / 60.0),
            predicted_dt: 1.0 / 60.0,
            ..Default::default()
        };
        raw.viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .native_pixels_per_point = Some(1.0);

        let mut out = ctx.run_ui(raw, |root_ui| {
            draw_studio_ui(
                root_ui,
                studio,
                &mut ui_state,
                vp_tex.id(),
                atlas_tex.id(),
                1.0 / 60.0,
            );
        });
        out.textures_delta.clear();
        let raw_shapes: Vec<Shape> = out.shapes.into_iter().map(|cs| cs.shape).collect();
        flatten_shapes(&raw_shapes, &mut rects, &mut texts, &mut meshes);
    }

    (atlas_tex.id(), rects, texts, meshes)
}

#[test]
fn t104_digest_banner_640x360_unified_section_5_card_high_opacity_and_no_debug_label() {
    let ui_source = include_str!("../src/ui.rs");
    assert!(
        !ui_source.contains("640x360 1x fit"),
        "(b) shipping ui.rs must not contain the `640x360 1x fit` debug label"
    );

    let mut studio = StudioState::new_with_sample();
    studio.apply_digest_banner_preview_showcase();

    let (_atlas_id, rects, texts, _meshes) = run_studio_frame(&mut studio, 640.0, 360.0);

    // (b) Verify zero rendered text galleys contain `"640x360 1x fit"`
    let rendered_strings: Vec<String> = texts.iter().map(|t| t.galley.text().to_owned()).collect();
    assert!(
        !rendered_strings
            .iter()
            .any(|s| s.contains("640x360 1x fit")),
        "(b) rendered UI must not contain `640x360 1x fit`: {rendered_strings:?}"
    );

    // (a) Verify top banner & main 5-section container fill alpha >= 235 (>= 92.1%) and symmetric 14px margins
    let banner_rect = rects
        .iter()
        .find(|r| {
            (r.rect.min.x - 14.0).abs() < 0.5
                && (r.rect.max.x - 626.0).abs() < 0.5
                && (r.rect.height() - 32.0).abs() < 0.5
                && r.fill.a() > 0
        })
        .expect("top While You Were Away banner rect present with 14px symmetric margins");
    assert!(
        banner_rect.fill.a() >= 235,
        "(a) top banner alpha must be >= 235 (>= 92%), got {}",
        banner_rect.fill.a()
    );

    let panel_rect = rects
        .iter()
        .find(|r| {
            (r.rect.min.x - 14.0).abs() < 0.5
                && (r.rect.max.x - 626.0).abs() < 0.5
                && r.rect.height() >= 280.0
                && r.fill.a() > 0
        })
        .expect("main digest container rect present with 14px symmetric margins");
    assert!(
        panel_rect.fill.a() >= 235,
        "(a) digest panel background alpha must be >= 235 (>= 92%), got {}",
        panel_rect.fill.a()
    );
    assert!(
        panel_rect.rect.min.y >= 0.0 && panel_rect.rect.max.y <= 360.0,
        "(c) digest panel must fit completely inside 640x360 without vertical clipping: {:?}",
        panel_rect.rect
    );

    // (c) Verify all 5 section cards (`x: 24..616`) form one unified 5-card stack, and Section 5 encloses `"Back to where I left off"`!
    let mut section_cards: Vec<Rect> = rects
        .iter()
        .filter(|r| {
            (r.rect.min.x - 24.0).abs() < 0.5
                && (r.rect.max.x - 616.0).abs() < 0.5
                && r.rect.height() >= 40.0
                && r.rect.height() <= 55.0
                && r.fill.a() > 0
        })
        .map(|r| r.rect)
        .collect();
    section_cards.sort_by(|a, b| a.min.y.partial_cmp(&b.min.y).unwrap());
    section_cards.dedup_by(|a, b| (a.min.y - b.min.y).abs() < 0.5);
    assert_eq!(
        section_cards.len(),
        5,
        "(c) expected unified stack of 5 section cards (1..=5), found {}: {section_cards:?}",
        section_cards.len()
    );
    for pair in section_cards.windows(2) {
        let gap = pair[1].min.y - pair[0].max.y;
        assert!(
            (gap - 6.0).abs() < 0.5,
            "(c) expected uniform 6px vertical gap between unified section cards, got {gap}"
        );
    }

    let sec5_card = section_cards[4];
    assert!(
        panel_rect.rect.contains_rect(sec5_card),
        "(c) Section 5 card must sit inside main digest panel without clipping"
    );

    let resume_text = texts
        .iter()
        .find(|t| t.galley.text() == "Back to where I left off")
        .expect("Resume button label `Back to where I left off` rendered");
    let resume_bounds = Rect::from_min_size(resume_text.pos, resume_text.galley.size());
    assert!(
        sec5_card.contains_rect(resume_bounds),
        "(c) Section 5 card ({sec5_card:?}) must enclose `Back to where I left off` ({resume_bounds:?})"
    );

    let sec5_title = texts
        .iter()
        .find(|t| t.galley.text() == "5. Resume")
        .expect("Section 5 header `5. Resume` rendered");
    assert!(
        sec5_card.contains(sec5_title.pos),
        "(c) Section 5 card must enclose `5. Resume` header"
    );
}

#[test]
fn t104_start_screen_template_icons_are_exact_32x32_2x_integer_and_zero_clipped_at_1440x900_and_1024x640()
 {
    for (w, h, expected_card_h) in [
        (1440.0_f32, 900.0_f32, 122.0_f32),
        (1024.0_f32, 640.0_f32, 88.0_f32),
    ] {
        let mut studio = StudioState::new_with_sample();
        studio.open_modal(StudioModal::StartScreen);

        let (atlas_id, rects, texts, meshes) = run_studio_frame(&mut studio, w, h);

        // Verify all 8 template titles including Slot 8 `"Import LDtk level"` render
        let rendered_strings: Vec<String> =
            texts.iter().map(|t| t.galley.text().to_owned()).collect();
        for title in [
            "Top-down adventure",
            "Gated 3v3 trial",
            "Approach road",
            "Supply counter",
            "Party / Roster gate",
            "Reconnect digest",
            "Empty map",
            "Import LDtk level",
        ] {
            assert!(
                rendered_strings.iter().any(|s| s == title),
                "({w}x{h}) missing Start Screen template card `{title}`"
            );
        }

        // Locate status bar top (`Ready` text sits inside the bottom status bar)
        let ready_text = texts
            .iter()
            .find(|t| t.galley.text().contains("Patina Studio 0.1.0"))
            .expect("bottom status bar present");
        let status_bar_top_y = ready_text.pos.y - 6.0;

        // Collect the 8 `New from template` card background rects (`height == expected_card_h`, `x > 210.0`)
        let mut tpl_card_rects: Vec<Rect> = rects
            .iter()
            .filter(|r| {
                r.rect.min.x > 210.0
                    && r.rect.min.y > 250.0
                    && (r.rect.height() - expected_card_h).abs() < 0.5
                    && r.rect.width() >= 155.0
                    && r.rect.width() <= 220.0
                    && r.fill.a() > 0
            })
            .map(|r| r.rect)
            .collect();
        tpl_card_rects
            .dedup_by(|a, b| (a.min.x - b.min.x).abs() < 0.5 && (a.min.y - b.min.y).abs() < 0.5);
        assert_eq!(
            tpl_card_rects.len(),
            8,
            "({w}x{h}) expected 8 `New from template` cards in 4x2 grid, found {}: {tpl_card_rects:?}",
            tpl_card_rects.len()
        );

        for (idx, crect) in tpl_card_rects.iter().enumerate() {
            assert!(
                crect.max.y <= status_bar_top_y,
                "({w}x{h}) template card #{idx} ({crect:?}) clips into bottom status bar (top={status_bar_top_y})"
            );

            // Find the atlas icon mesh painted inside this template card's green header
            let icon_bounds = meshes
                .iter()
                .filter(|(tid, b)| *tid == atlas_id && crect.contains(b.center()))
                .map(|(_, b)| *b)
                .next()
                .unwrap_or_else(|| {
                    panic!(
                        "({w}x{h}) missing atlas icon mesh inside template card #{idx} ({crect:?})"
                    )
                });

            if matches!(idx, 1 | 2 | 4 | 5 | 6 | 7) {
                assert!(
                    (icon_bounds.width() - 32.0).abs() < 1e-3
                        && (icon_bounds.height() - 32.0).abs() < 1e-3,
                    "(d) ({w}x{h}) 16px-base template card #{idx} icon must be exact 32.0x32.0 (2x integer scale), got {}x{}",
                    icon_bounds.width(),
                    icon_bounds.height()
                );
            } else {
                assert!(
                    icon_bounds.height() >= 34.0,
                    "(d) ({w}x{h}) character/cottage template card #{idx} must fit crisply (>= 34px tall), got {}x{}",
                    icon_bounds.width(),
                    icon_bounds.height()
                );
            }
            assert!(
                icon_bounds.min.x.fract().abs() < 1e-3 && icon_bounds.min.y.fract().abs() < 1e-3,
                "(d) ({w}x{h}) template card #{idx} icon min ({:?}) must snap to whole-pixel coordinates",
                icon_bounds.min
            );
        }
    }
}

#[test]
fn t105_start_screen_1440x900_learn_cards_share_uniform_column_width_matching_whats_new() {
    let mut studio = StudioState::new_with_sample();
    studio.open_modal(StudioModal::StartScreen);

    let (_atlas_id, rects, texts, _meshes) = run_studio_frame(&mut studio, 1440.0, 900.0);

    let ready_text = texts
        .iter()
        .find(|t| t.galley.text().contains("Patina Studio 0.1.0"))
        .expect("bottom status bar present");
    let status_bar_top_y = ready_text.pos.y - 6.0;

    let learn_titles = [
        "Paint your first path",
        "Make a character talk",
        "Build a gated 3v3 trial",
        "Tease a future road",
        "Price a supply counter",
        "Swap a party roster",
        "Build a reconnect digest",
        "Play, test and fix a problem",
    ];

    let mut learn_card_rects: Vec<Rect> = Vec::with_capacity(learn_titles.len());
    for title in learn_titles {
        let title_shape = texts
            .iter()
            .find(|t| t.galley.text() == title && t.pos.x > 1100.0)
            .unwrap_or_else(|| {
                panic!("missing right-column learn card title `{title}` at 1440x900")
            });
        let probe = title_shape.pos + vec2(4.0, 4.0);
        let card_rect = rects
            .iter()
            .filter(|r| {
                r.fill.a() > 0
                    && r.rect.min.x > 1100.0
                    && r.rect.height() >= 28.0
                    && r.rect.height() <= 64.0
                    && r.rect.contains(probe)
            })
            .map(|r| r.rect)
            .min_by(|a, b| a.height().partial_cmp(&b.height()).unwrap())
            .unwrap_or_else(|| panic!("missing card frame rect enclosing `{title}` at 1440x900"));
        learn_card_rects.push(card_rect);
    }

    let whats_new_title = texts
        .iter()
        .find(|t| t.galley.text() == "What's new in 0.1" && t.pos.x > 1100.0)
        .expect("missing `What's new in 0.1` card title at 1440x900");
    let whats_new_probe = whats_new_title.pos + vec2(4.0, 4.0);
    let whats_new_rect = rects
        .iter()
        .filter(|r| {
            r.fill.a() > 0
                && r.rect.min.x > 1100.0
                && r.rect.height() >= 70.0
                && r.rect.height() <= 220.0
                && r.rect.contains(whats_new_probe)
        })
        .map(|r| r.rect)
        .min_by(|a, b| a.height().partial_cmp(&b.height()).unwrap())
        .expect("missing `What's new in 0.1` frame rect at 1440x900");

    assert!(
        whats_new_rect.width() >= 240.0,
        "expected `What's new in 0.1` card to fill 1440x900 right column (>= 240px), got {} ({whats_new_rect:?})",
        whats_new_rect.width()
    );
    assert!(
        whats_new_rect.max.x <= 1440.0 - 10.0,
        "`What's new in 0.1` card overflows 1440px right margin: {whats_new_rect:?}"
    );
    assert!(
        whats_new_rect.max.y <= status_bar_top_y,
        "`What's new in 0.1` card ({whats_new_rect:?}) clips into bottom status bar (top={status_bar_top_y})"
    );

    let ref_w = learn_card_rects[0].width();
    for (idx, crect) in learn_card_rects.iter().enumerate() {
        assert!(
            (crect.width() - ref_w).abs() <= 0.5,
            "learn card #{idx} width {} differs from card #0 width {ref_w} ({crect:?})",
            crect.width()
        );
        assert!(
            (crect.width() - whats_new_rect.width()).abs() <= 0.5
                && (crect.min.x - whats_new_rect.min.x).abs() <= 0.5
                && (crect.max.x - whats_new_rect.max.x).abs() <= 0.5,
            "learn card #{idx} ({crect:?}) must match `What's new in 0.1` x-span ({whats_new_rect:?})"
        );
        assert!(
            crect.max.y <= whats_new_rect.min.y + 0.5 && crect.max.y <= status_bar_top_y,
            "learn card #{idx} ({crect:?}) overlaps `What's new` or status bar"
        );
        if idx > 0 {
            assert!(
                crect.min.y >= learn_card_rects[idx - 1].max.y - 0.5,
                "learn card #{idx} overlaps previous card"
            );
        }
    }

    // Verify 1024x640 compact `Tutorials` filter also renders uniform-width cards with 0 overflow.
    let mut studio_compact = StudioState::new_with_sample();
    studio_compact.open_modal(StudioModal::StartScreen);
    studio_compact.start_category_filter = "Tutorials".to_owned();
    let (_aid2, rects_compact, texts_compact, _m2) =
        run_studio_frame(&mut studio_compact, 1024.0, 640.0);
    let mut compact_widths = Vec::new();
    for title in ["Paint your first path", "Build a reconnect digest"] {
        let tshape = texts_compact
            .iter()
            .find(|t| t.galley.text() == title)
            .unwrap_or_else(|| panic!("missing `{title}` in 1024x640 Tutorials view"));
        let probe = tshape.pos + vec2(4.0, 4.0);
        let crect = rects_compact
            .iter()
            .filter(|r| {
                r.fill.a() > 0
                    && r.rect.min.x > 210.0
                    && r.rect.height() >= 28.0
                    && r.rect.height() <= 64.0
                    && r.rect.contains(probe)
            })
            .map(|r| r.rect)
            .min_by(|a, b| a.height().partial_cmp(&b.height()).unwrap())
            .unwrap_or_else(|| panic!("missing compact learn card frame for `{title}`"));
        assert!(
            crect.max.x <= 1024.0 - 10.0,
            "compact 1024x640 learn card overflows right margin: {crect:?}"
        );
        compact_widths.push(crect.width());
    }
    assert!(
        (compact_widths[0] - compact_widths[1]).abs() <= 0.5,
        "compact 1024x640 learn cards must also share uniform width, got {compact_widths:?}"
    );
}
