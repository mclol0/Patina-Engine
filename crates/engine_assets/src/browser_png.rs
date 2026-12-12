//! Exact, asynchronous browser PNG decoding. Canvas storage uses premultiplied
//! alpha, so only untagged opaque RGB8/gray8 bypass the straight-alpha Rust decoder.
use crate::{AssetDecodeError, PngFramingInfo};

/// Called only after the shared framing walk has checked every chunk boundary.
fn bitmap_eligible(bytes: &[u8], framing: PngFramingInfo) -> Result<bool, AssetDecodeError> {
    if bytes[24] != 8
        || !matches!(bytes[25], 0 | 2)
        || bytes[26] != 0
        || bytes[27] != 0
        || bytes[28] > 1
        || framing.total_chunks != framing.idat_chunks + 2
        || framing
            .width
            .checked_mul(framing.height)
            .and_then(|n| n.checked_mul(4))
            .is_none()
    {
        return Ok(false);
    }
    // Some browser decoders tolerate incorrect CRCs. Preserve strict critical-chunk integrity.
    let mut offset = 8;
    while offset < bytes.len() {
        let len = u32::from_be_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize;
        let start = offset + 4;
        let end = start + 4 + len;
        if crc32fast::hash(&bytes[start..end])
            != u32::from_be_bytes(bytes[end..end + 4].try_into().unwrap())
        {
            return Err(AssetDecodeError::Png("incorrect PNG chunk CRC".into()));
        }
        offset = end + 4;
    }
    Ok(true)
}

#[cfg(target_family = "wasm")]
pub(super) async fn load(url: &str) -> Result<crate::ImageAsset, String> {
    let compressed = crate::fetch_web_array(url).await?;
    let bytes = compressed.to_vec();
    let framing = crate::validate_png_chunk_framing(&bytes).map_err(|e| e.to_string())?;
    if bitmap_eligible(&bytes, framing).map_err(|e| e.to_string())?
        && let Some(image) = bitmap(&compressed, framing).await
    {
        return Ok(image);
    }
    crate::ImageAsset::from_png_bytes(&bytes).map_err(|e| e.to_string())
}

#[cfg(target_family = "wasm")]
async fn bitmap(
    compressed: &js_sys::Uint8Array,
    size: PngFramingInfo,
) -> Option<crate::ImageAsset> {
    use wasm_bindgen::JsCast;
    use wasm_bindgen_futures::JsFuture;
    use web_sys::{
        Blob, CanvasRenderingContext2d, ColorSpaceConversion, HtmlCanvasElement, ImageBitmap,
        ImageBitmapOptions, PremultiplyAlpha,
    };
    let window = web_sys::window()?;
    let canvas: HtmlCanvasElement = window
        .document()?
        .create_element("canvas")
        .ok()?
        .dyn_into()
        .ok()?;
    canvas.set_width(size.width);
    canvas.set_height(size.height);
    let context: CanvasRenderingContext2d = canvas.get_context("2d").ok()??.dyn_into().ok()?;
    let chunks = js_sys::Array::of1(compressed);
    let blob = Blob::new_with_u8_array_sequence(&chunks).ok()?;
    let options = ImageBitmapOptions::new();
    options.set_color_space_conversion(ColorSpaceConversion::None);
    options.set_premultiply_alpha(PremultiplyAlpha::None);
    let promise = window
        .create_image_bitmap_with_blob_and_image_bitmap_options(&blob, &options)
        .ok()?;
    let image: ImageBitmap = JsFuture::from(promise).await.ok()?.dyn_into().ok()?;
    let drawn = image.width() == size.width
        && image.height() == size.height
        && context
            .draw_image_with_image_bitmap(&image, 0.0, 0.0)
            .is_ok();
    image.close();
    let data = drawn
        .then(|| {
            context
                .get_image_data(0.0, 0.0, f64::from(size.width), f64::from(size.height))
                .ok()
        })
        .flatten();
    canvas.set_width(0);
    let rgba8 = data?.data().0;
    // Checked: on wasm32 an `as usize` of a 2^32-byte product would wrap and could match.
    let expected = u64::from(size.width) * u64::from(size.height) * 4;
    usize::try_from(expected)
        .is_ok_and(|n| n == rgba8.len())
        .then_some(crate::ImageAsset {
            width: size.width,
            height: size.height,
            rgba8,
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use png::{BitDepth, ColorType, Encoder};
    fn image(color: ColorType, depth: BitDepth, bytes: &[u8], tagged: bool) -> Vec<u8> {
        let mut out = Vec::new();
        let mut enc = Encoder::new(&mut out, 1, 1);
        enc.set_color(color);
        enc.set_depth(depth);
        if tagged {
            enc.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        }
        if color == ColorType::Indexed {
            enc.set_palette(&[0, 0, 0][..]);
        }
        enc.write_header().unwrap().write_image_data(bytes).unwrap();
        out
    }
    fn eligible(data: &[u8]) -> Result<bool, AssetDecodeError> {
        bitmap_eligible(data, crate::validate_png_chunk_framing(data)?)
    }
    #[test]
    fn only_unprofiled_opaque_eight_bit_samples_take_the_bitmap_path() {
        for (color, depth, pixel, tagged, expected) in [
            (
                ColorType::Rgb,
                BitDepth::Eight,
                &[3, 89, 251][..],
                false,
                true,
            ),
            (ColorType::Grayscale, BitDepth::Eight, &[61], false, true),
            (ColorType::Rgb, BitDepth::Eight, &[3, 89, 251], true, false),
            (
                ColorType::Rgba,
                BitDepth::Eight,
                &[3, 89, 251, 0],
                false,
                false,
            ),
            (
                ColorType::GrayscaleAlpha,
                BitDepth::Eight,
                &[61, 1],
                false,
                false,
            ),
            (
                ColorType::Grayscale,
                BitDepth::Sixteen,
                &[9, 2],
                false,
                false,
            ),
            (ColorType::Indexed, BitDepth::Eight, &[0], false, false),
        ] {
            assert_eq!(
                eligible(&image(color, depth, pixel, tagged)).unwrap(),
                expected
            );
        }
        let mut data = image(ColorType::Rgb, BitDepth::Eight, &[255; 3], false);
        data[32] ^= 1;
        assert!(eligible(&data).is_err());
    }
}
