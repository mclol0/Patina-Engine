//! Dedicated single-process hostile `.glb` peak-allocation & PNG metadata-bomb benchmark
//! (`ADR-0010` §3.2 `M3` R2 — runs on both 64-bit native and 32-bit `wasm32-wasip1`).

#![forbid(unsafe_code)]

use engine_assets::ImageAsset;
use engine_mesh::{GltfError, MAX_GLTF_IMAGES, MAX_GLTF_JSON_BYTES, decode_glb_bytes};

const GLB_MAGIC: u32 = 0x4654_6C67;
const GLB_CHUNK_JSON: u32 = 0x4E4F_534A;
const GLB_CHUNK_BIN: u32 = 0x004E_4942;

fn pack_raw_bytes_glb(json_raw: &[u8], bin_payload: &[u8]) -> Vec<u8> {
    let mut jb = json_raw.to_vec();
    while !jb.len().is_multiple_of(4) {
        jb.push(b' ');
    }
    let mut bb = bin_payload.to_vec();
    while !bb.len().is_multiple_of(4) {
        bb.push(0);
    }
    let total = 12 + 8 + jb.len() + 8 + bb.len();
    let total_u32 = u32::try_from(total).unwrap();
    let jb_u32 = u32::try_from(jb.len()).unwrap();
    let bb_u32 = u32::try_from(bb.len()).unwrap();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(&GLB_MAGIC.to_le_bytes());
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&total_u32.to_le_bytes());
    out.extend_from_slice(&jb_u32.to_le_bytes());
    out.extend_from_slice(&GLB_CHUNK_JSON.to_le_bytes());
    out.extend_from_slice(&jb);
    out.extend_from_slice(&bb_u32.to_le_bytes());
    out.extend_from_slice(&GLB_CHUNK_BIN.to_le_bytes());
    out.extend_from_slice(&bb);
    out
}

/// Returns `(current_rss_or_wasm_bytes, high_water_mark_bytes)` without `unsafe`.
fn current_memory_footprint_bytes() -> (usize, usize) {
    #[cfg(target_arch = "wasm32")]
    {
        let bytes = core::arch::wasm32::memory_size::<0>().saturating_mul(65_536);
        (bytes, bytes)
    }
    #[cfg(all(not(target_arch = "wasm32"), target_os = "linux"))]
    {
        let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
        let mut rss_bytes: usize = 0;
        let mut hwm_bytes: usize = 0;
        for line in status.lines() {
            if let Some(rest) = line.strip_prefix("VmRSS:") {
                let kb: usize = rest
                    .split_whitespace()
                    .next()
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0);
                rss_bytes = kb.saturating_mul(1024);
            } else if let Some(rest) = line.strip_prefix("VmHWM:") {
                let kb: usize = rest
                    .split_whitespace()
                    .next()
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0);
                hwm_bytes = kb.saturating_mul(1024);
            }
        }
        (rss_bytes, hwm_bytes)
    }
    #[cfg(all(not(target_arch = "wasm32"), not(target_os = "linux")))]
    {
        (0, 0)
    }
}

#[test]
fn hostile_glb_json_and_png_iccp_bombs_stay_under_64mib_peak_delta_and_200ms() {
    let target_json = MAX_GLTF_JSON_BYTES - 16;

    // 1. 16 MiB `extras:[{"a":0},...]` bomb (previously 1.39 GB in serde_json::Value!):
    let extras_glb = {
        let prefix = br#"{"asset":{"version":"2.0"},"extras":["#;
        let suffix = br#"{"a":0}]}"#;
        let mut raw_extras = Vec::with_capacity(target_json);
        raw_extras.extend_from_slice(prefix);
        while raw_extras.len() + 8 + suffix.len() <= target_json {
            raw_extras.extend_from_slice(br#"{"a":0},"#);
        }
        raw_extras.extend_from_slice(suffix);
        pack_raw_bytes_glb(&raw_extras, &[])
    };
    let (rss_b1, hwm_b1) = current_memory_footprint_bytes();
    let doc_extras =
        decode_glb_bytes(&extras_glb).expect("16 MiB extras must stream via IgnoredAny");
    let (rss_a1, hwm_a1) = current_memory_footprint_bytes();
    assert!(doc_extras.nodes.is_empty());
    let extras_rss_delta = rss_a1.saturating_sub(rss_b1);
    let extras_hwm_delta = hwm_a1.saturating_sub(hwm_b1);
    assert!(
        extras_rss_delta < 64 * 1024 * 1024 && extras_hwm_delta < 64 * 1024 * 1024,
        "16 MiB extras JSON must allocate < 64 MiB peak delta (rss={extras_rss_delta} B, hwm={extras_hwm_delta} B)"
    );
    drop(doc_extras);
    drop(extras_glb);

    // 2. 16 MiB `nodes:[{},...]` bomb (previously 908 MB before MAX_GLTF_NODES ran!):
    let nodes_glb = {
        let n_prefix = br#"{"asset":{"version":"2.0"},"nodes":["#;
        let n_suffix = br#"{}]}"#;
        let mut raw_nodes = Vec::with_capacity(target_json);
        raw_nodes.extend_from_slice(n_prefix);
        while raw_nodes.len() + 3 + n_suffix.len() <= target_json {
            raw_nodes.extend_from_slice(b"{},");
        }
        raw_nodes.extend_from_slice(n_suffix);
        pack_raw_bytes_glb(&raw_nodes, &[])
    };
    let (rss_b2, hwm_b2) = current_memory_footprint_bytes();
    let err_nodes =
        decode_glb_bytes(&nodes_glb).expect_err("16 MiB nodes array must abort at 4097");
    let (rss_a2, hwm_a2) = current_memory_footprint_bytes();
    assert!(
        matches!(err_nodes, GltfError::LimitExceeded(_)),
        "expected LimitExceeded on 16 MiB nodes array, got {err_nodes:?}"
    );
    let nodes_rss_delta = rss_a2.saturating_sub(rss_b2);
    let nodes_hwm_delta = hwm_a2.saturating_sub(hwm_b2);
    assert!(
        nodes_rss_delta < 64 * 1024 * 1024 && nodes_hwm_delta < 64 * 1024 * 1024,
        "16 MiB nodes JSON must abort mid-stream with < 64 MiB peak delta (rss={nodes_rss_delta} B, hwm={nodes_hwm_delta} B)"
    );
    drop(nodes_glb);

    // 3. 1,024 `images[]` sharing one 1x1 PNG with 61 MiB `iCCP` + 2 MiB `zTXt` chunks (63 MiB metadata!):
    let iccp_glb = {
        let base_png = {
            let mut b = Vec::new();
            let mut enc = png::Encoder::new(&mut b, 1, 1);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut w = enc.write_header().unwrap();
            w.write_image_data(&[42, 128, 220, 255]).unwrap();
            drop(w);
            b
        };
        let iccp_len: usize = 61 * 1024 * 1024;
        let iccp_len_u32 = u32::try_from(iccp_len).unwrap();
        let ztxt_len: usize = 2 * 1024 * 1024;
        let ztxt_len_u32 = u32::try_from(ztxt_len).unwrap();
        let mut bloated_png = Vec::with_capacity(base_png.len() + iccp_len + ztxt_len + 24);
        bloated_png.extend_from_slice(&base_png[..33]);
        bloated_png.extend_from_slice(&iccp_len_u32.to_be_bytes());
        bloated_png.extend_from_slice(b"iCCP");
        bloated_png.push(b'x');
        bloated_png.push(0);
        bloated_png.resize(bloated_png.len() + (iccp_len - 2), 0);
        bloated_png.extend_from_slice(&0u32.to_be_bytes());
        bloated_png.extend_from_slice(&ztxt_len_u32.to_be_bytes());
        bloated_png.extend_from_slice(b"zTXt");
        bloated_png.push(b'k');
        bloated_png.push(0);
        bloated_png.resize(bloated_png.len() + (ztxt_len - 2), 0);
        bloated_png.extend_from_slice(&0u32.to_be_bytes());
        bloated_png.extend_from_slice(&base_png[33..]);

        let direct_img = ImageAsset::from_png_bytes(&bloated_png).expect(
            "engine_assets::ImageAsset::from_png_bytes must ignore 63 MiB iCCP+zTXt chunks",
        );
        assert_eq!(direct_img.rgba8, vec![42, 128, 220, 255]);

        let imgs: Vec<serde_json::Value> = (0..MAX_GLTF_IMAGES)
            .map(|_| serde_json::json!({ "bufferView": 0, "mimeType": "image/png" }))
            .collect();
        let j = serde_json::json!({
            "asset": { "version": "2.0" },
            "buffers": [{ "byteLength": bloated_png.len() }],
            "bufferViews": [{ "buffer": 0, "byteOffset": 0, "byteLength": bloated_png.len() }],
            "images": imgs
        });
        let jb = serde_json::to_vec(&j).unwrap();
        pack_raw_bytes_glb(&jb, &bloated_png)
    };

    let t0 = engine_core::web_time::Instant::now();
    let (rss_b3, hwm_b3) = current_memory_footprint_bytes();
    let doc_iccp =
        decode_glb_bytes(&iccp_glb).expect("1024 shared 63 MiB iCCP+zTXt PNGs must decode cleanly");
    let elapsed = t0.elapsed();
    let (rss_a3, hwm_a3) = current_memory_footprint_bytes();
    let iccp_rss_delta = rss_a3.saturating_sub(rss_b3);
    let iccp_hwm_delta = hwm_a3.saturating_sub(hwm_b3);

    assert_eq!(doc_iccp.images.len(), MAX_GLTF_IMAGES);
    assert_eq!(doc_iccp.images[0].rgba8, vec![42, 128, 220, 255]);
    assert_eq!(
        doc_iccp.images[MAX_GLTF_IMAGES - 1].rgba8,
        vec![42, 128, 220, 255]
    );
    assert!(
        elapsed.as_millis() < 200,
        "1024 deduplicated 63 MiB iCCP+zTXt PNGs must decode in < 200 ms, took {} ms",
        elapsed.as_millis()
    );
    assert!(
        iccp_rss_delta < 64 * 1024 * 1024 && iccp_hwm_delta < 64 * 1024 * 1024,
        "zero-copy BIN + deduplicated 1x1 PNG must stay < 64 MiB peak delta (rss={iccp_rss_delta} B, hwm={iccp_hwm_delta} B)"
    );
}
