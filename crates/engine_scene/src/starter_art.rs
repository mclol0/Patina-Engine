//! The starter art atlas: Studio's PixelLab-provenanced starter tiles and sprites
//! (`docs/studio-design/mockups/assets`, `assets/starter/provenance.json`) composed into one
//! `512 × 256` RGBA image laid out as [`crate::starter`] describes.
//!
//! Studio draws starter scenes from it, and export writes it beside a game that uses starter
//! tiles or props, so both show the same pixels.
#![forbid(unsafe_code)]

use crate::starter::STARTER_ATLAS_SIZE;

const ATLAS_W: u32 = STARTER_ATLAS_SIZE[0];
const ATLAS_H: u32 = STARTER_ATLAS_SIZE[1];

/// The composed atlas as RGBA8, `512 × 256`.
#[must_use]
pub fn compose_atlas() -> Vec<u8> {
    // 512 × 256 × 4 bytes: a fixed 512 KiB.
    let mut rgba = vec![0u8; 512 * 256 * 4];

    let path_pngs: [&[u8]; 16] = [
        include_bytes!("../../../docs/studio-design/mockups/assets/tile_path_00.png"),
        include_bytes!("../../../docs/studio-design/mockups/assets/tile_path_01.png"),
        include_bytes!("../../../docs/studio-design/mockups/assets/tile_path_02.png"),
        include_bytes!("../../../docs/studio-design/mockups/assets/tile_path_03.png"),
        include_bytes!("../../../docs/studio-design/mockups/assets/tile_path_04.png"),
        include_bytes!("../../../docs/studio-design/mockups/assets/tile_path_05.png"),
        include_bytes!("../../../docs/studio-design/mockups/assets/tile_path_06.png"),
        include_bytes!("../../../docs/studio-design/mockups/assets/tile_path_07.png"),
        include_bytes!("../../../docs/studio-design/mockups/assets/tile_path_08.png"),
        include_bytes!("../../../docs/studio-design/mockups/assets/tile_path_09.png"),
        include_bytes!("../../../docs/studio-design/mockups/assets/tile_path_10.png"),
        include_bytes!("../../../docs/studio-design/mockups/assets/tile_path_11.png"),
        include_bytes!("../../../docs/studio-design/mockups/assets/tile_path_12.png"),
        include_bytes!("../../../docs/studio-design/mockups/assets/tile_path_13.png"),
        include_bytes!("../../../docs/studio-design/mockups/assets/tile_path_14.png"),
        include_bytes!("../../../docs/studio-design/mockups/assets/tile_path_15.png"),
    ];
    for (col, bytes) in (0u32..).zip(path_pngs) {
        blit_png(&mut rgba, bytes, col * 32, 0, false);
    }

    let tall_pngs: [&[u8]; 16] = [
        include_bytes!("../../../docs/studio-design/mockups/assets/tile_tall_00.png"),
        include_bytes!("../../../docs/studio-design/mockups/assets/tile_tall_01.png"),
        include_bytes!("../../../docs/studio-design/mockups/assets/tile_tall_02.png"),
        include_bytes!("../../../docs/studio-design/mockups/assets/tile_tall_03.png"),
        include_bytes!("../../../docs/studio-design/mockups/assets/tile_tall_04.png"),
        include_bytes!("../../../docs/studio-design/mockups/assets/tile_tall_05.png"),
        include_bytes!("../../../docs/studio-design/mockups/assets/tile_tall_06.png"),
        include_bytes!("../../../docs/studio-design/mockups/assets/tile_tall_07.png"),
        include_bytes!("../../../docs/studio-design/mockups/assets/tile_tall_08.png"),
        include_bytes!("../../../docs/studio-design/mockups/assets/tile_tall_09.png"),
        include_bytes!("../../../docs/studio-design/mockups/assets/tile_tall_10.png"),
        include_bytes!("../../../docs/studio-design/mockups/assets/tile_tall_11.png"),
        include_bytes!("../../../docs/studio-design/mockups/assets/tile_tall_12.png"),
        include_bytes!("../../../docs/studio-design/mockups/assets/tile_tall_13.png"),
        include_bytes!("../../../docs/studio-design/mockups/assets/tile_tall_14.png"),
        include_bytes!("../../../docs/studio-design/mockups/assets/tile_tall_15.png"),
    ];
    for (col, bytes) in (0u32..).zip(tall_pngs) {
        blit_png(&mut rgba, bytes, col * 32, 32, false);
        blit_png(&mut rgba, bytes, col * 32, 224, true);
    }

    // Row y = 64: PixelLab-provenanced 32×32 starter terrain & props (`assets/starter/provenance.json`).
    blit_png(
        &mut rgba,
        include_bytes!("../assets/starter/creek_shore.png"),
        0,
        64,
        false,
    );
    blit_png(
        &mut rgba,
        include_bytes!("../assets/starter/creek_water.png"),
        32,
        64,
        false,
    );
    blit_png(
        &mut rgba,
        include_bytes!("../assets/starter/wildflowers.png"),
        64,
        64,
        false,
    );
    blit_png(
        &mut rgba,
        include_bytes!("../assets/starter/timber_planks.png"),
        96,
        64,
        false,
    );
    blit_png(
        &mut rgba,
        include_bytes!("../assets/starter/signpost.png"),
        160,
        64,
        false,
    );
    blit_png(
        &mut rgba,
        include_bytes!("../assets/starter/boulder.png"),
        192,
        64,
        false,
    );
    blit_png(
        &mut rgba,
        include_bytes!("../assets/starter/waystone.png"),
        224,
        64,
        false,
    );
    blit_png(
        &mut rgba,
        include_bytes!("../assets/starter/milepost.png"),
        256,
        64,
        false,
    );

    // Sprites (`y = 96..220`): 100% PixelLab-provenanced neutral adventurer, village guide, tree, and cottage!
    blit_png(
        &mut rgba,
        include_bytes!("../../../docs/studio-design/mockups/assets/player64_south.png"),
        0,
        96,
        false,
    );
    blit_png(
        &mut rgba,
        include_bytes!("../../../docs/studio-design/mockups/assets/nana_wren.png"),
        64,
        96,
        false,
    );
    blit_png(
        &mut rgba,
        include_bytes!("../../../docs/studio-design/mockups/assets/tree64x96.png"),
        128,
        96,
        false,
    );
    blit_png(
        &mut rgba,
        include_bytes!("../../../docs/studio-design/mockups/assets/cottage128.png"),
        208,
        96,
        false,
    );
    rgba
}

/// The composed atlas as a PNG file.
///
/// # Errors
/// If the PNG encoder fails.
pub fn atlas_png() -> Result<Vec<u8>, String> {
    let rgba = compose_atlas();
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, ATLAS_W, ATLAS_H);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
        writer.write_image_data(&rgba).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

/// Copy a decoded PNG into the atlas at `(dst_x, dst_y)`, clipped to the atlas. With
/// `key_meadow_bg`, the meadow background colour becomes transparent.
fn blit_png(dst: &mut [u8], png_bytes: &[u8], dst_x: u32, dst_y: u32, key_meadow_bg: bool) {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(png_bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::ALPHA);
    let Ok(mut reader) = decoder.read_info() else {
        return;
    };
    let mut buf = vec![0u8; reader.output_buffer_size().unwrap_or(0)];
    let Ok(info) = reader.next_frame(&mut buf) else {
        return;
    };
    let channels: usize = match info.color_type {
        png::ColorType::Rgba => 4,
        png::ColorType::Rgb => 3,
        _ => return,
    };
    let Some(src) = buf.get(..info.buffer_size()) else {
        return;
    };
    let (Ok(width), Ok(atlas_w)) = (usize::try_from(info.width), usize::try_from(ATLAS_W)) else {
        return;
    };
    for (y, row) in (0..info.height).zip(src.chunks_exact(width * channels)) {
        let Some(ay) = dst_y.checked_add(y).filter(|&ay| ay < ATLAS_H) else {
            break;
        };
        for (x, texel) in (0..info.width).zip(row.chunks_exact(channels)) {
            let Some(ax) = dst_x.checked_add(x).filter(|&ax| ax < ATLAS_W) else {
                break;
            };
            let px = [
                texel[0],
                texel[1],
                texel[2],
                texel.get(3).copied().unwrap_or(255),
            ];
            let out = if key_meadow_bg && px[1] >= 182 && px[0] >= 130 && px[2] <= 135 {
                [0, 0, 0, 0]
            } else {
                px
            };
            let (Ok(ax), Ok(ay)) = (usize::try_from(ax), usize::try_from(ay)) else {
                return;
            };
            let at = (ay * atlas_w + ax) * 4;
            if let Some(slot) = dst.get_mut(at..at + 4) {
                slot.copy_from_slice(&out);
            }
        }
    }
}
