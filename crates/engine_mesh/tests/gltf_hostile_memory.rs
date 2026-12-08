//! Out-of-process hostile `.glb` & max-budget peak-memory verification (`ADR-0010` §3.2 `M3` R3).
//!
//! ### Measurement Integrity (`@claude` `#2047` Should-Fix 4)
//! Constructing multi-megabyte `.glb` fixtures inside the same process pre-grows `VmHWM` and Wasm
//! linear memory *before* `decode_glb_bytes_with_stats` runs, masking decoder allocations.
//!
//! - **Native Linux (`cargo test -p engine_mesh --test gltf_hostile_memory`):** The parent process
//!   writes each `.glb` fixture into a temporary directory under `std::env::temp_dir()` (`TMPDIR`)
//!   and spawns a **fresh child `current_exe()` OS process** per case (`PATINA_HOSTILE_CHILD_CASE`,
//!   `PATINA_HOSTILE_CHILD_GLB`). Each child process reads only the pre-built `.glb` file, records
//!   `/proc/self/status` `VmRSS` & `VmHWM` immediately before and after
//!   [`decode_glb_bytes_with_stats`] (while keeping any `Ok` result live!), and asserts tight peak
//!   delta and absolute `VmHWM` bounds — calibrated first by an `8 MiB` positive-control case
//!   proving `hwm_delta >= 7 MiB` so the meter is proven non-blind.
//! - **32-bit `wasm32-wasip1` fresh-instance runner (`tools/m2_verify/wasi_hostile_mem_m3.mjs`):**
//!   Instantiates a **brand-new `WebAssembly.Instance` + `WASI`** per case against the same
//!   pre-written `.glb` files (`PATINA_HOSTILE_CHILD_CASE`, `PATINA_HOSTILE_CHILD_GLB`), measuring
//!   `core::arch::wasm32::memory_size::<0>() * 65_536` before and after decode.
//! - **Standalone `wasmtime` CI (`cargo test --target wasm32-wasip1 -p engine_mesh`):** When
//!   `PATINA_HOSTILE_CHILD_CASE` is unset on `wasm32`, runs the `8 MiB` positive-control Wasm
//!   linear-memory calibration plus in-memory adversarial corpus assertions requiring zero host
//!   filesystem preopens.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use engine_mesh::{
    GltfError, MAX_GLTF_BUFFER_BYTES, MAX_GLTF_IMAGES, MAX_GLTF_INDICES_PER_PRIMITIVE,
    MAX_GLTF_JSON_BYTES, MAX_GLTF_NODES, MAX_GLTF_TOTAL_INDICES, MAX_GLTF_TOTAL_VERTICES,
    MAX_GLTF_VERTICES_PER_PRIMITIVE, decode_glb_bytes_with_stats,
};

const GLB_MAGIC: u32 = 0x4654_6C67;
const GLB_CHUNK_JSON: u32 = 0x4E4F_534A;
const GLB_CHUNK_BIN: u32 = 0x004E_4942;

const ALL_CORPUS_CASES: &[&str] = &[
    "extras_16mib",
    "nodes_16mib",
    "children_4079x2049",
    "primitives_1024x256",
    "aliased_1024_views_valid_png",
    "aliased_1024_views_66mb_png",
    "overlapping_1024_png_spans",
    "unknown_chunk_foob_16mib",
    "png_chunk_spam_100k",
    "instanced_4096x3m_indices",
    "max_budget_valid_glb",
    "max_budget_no_tangent_consistent_uv",
    "max_budget_no_tangent_mixed_uv",
    "max_budget_no_tangent_mixed_uv_data_uri_png",
];

fn pack_raw_bytes_glb(json_raw: &[u8], bin_payload: &[u8]) -> Vec<u8> {
    let json_pad = (4 - (json_raw.len() % 4)) % 4;
    let bin_pad = (4 - (bin_payload.len() % 4)) % 4;
    let jb_len = json_raw.len() + json_pad;
    let bb_len = bin_payload.len() + bin_pad;
    let total = 12 + 8 + jb_len + 8 + bb_len;
    let total_u32 = u32::try_from(total).expect("GLB size fits in u32");
    let jb_u32 = u32::try_from(jb_len).expect("JSON chunk fits in u32");
    let bb_u32 = u32::try_from(bb_len).expect("BIN chunk fits in u32");

    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(&GLB_MAGIC.to_le_bytes());
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&total_u32.to_le_bytes());
    out.extend_from_slice(&jb_u32.to_le_bytes());
    out.extend_from_slice(&GLB_CHUNK_JSON.to_le_bytes());
    out.extend_from_slice(json_raw);
    out.resize(out.len() + json_pad, b' ');
    out.extend_from_slice(&bb_u32.to_le_bytes());
    out.extend_from_slice(&GLB_CHUNK_BIN.to_le_bytes());
    out.extend_from_slice(bin_payload);
    out.resize(out.len() + bin_pad, 0);
    out
}

fn make_tiny_2x2_png() -> Vec<u8> {
    let mut b = Vec::new();
    let mut enc = png::Encoder::new(&mut b, 2, 2);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().unwrap();
    w.write_image_data(&[
        42, 128, 220, 255, 220, 128, 42, 255, 42, 220, 128, 255, 255, 255, 255, 255,
    ])
    .unwrap();
    drop(w);
    b
}

fn png_crc32(chunk_type: &[u8; 4], data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in chunk_type.iter().chain(data.iter()) {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = if (crc & 1) != 0 { 0xEDB8_8320 } else { 0 };
            crc = (crc >> 1) ^ mask;
        }
    }
    !crc
}

/// Encodes raw bytes as standard RFC 4648 Base64 ASCII for `data:image/png;base64,...` URI tests.
fn encode_base64(bytes: &[u8]) -> String {
    const LUT: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let out_len = bytes.len().div_ceil(3) * 4;
    let mut out = Vec::with_capacity(out_len);
    let mut i = 0usize;
    while i + 3 <= bytes.len() {
        let n =
            (u32::from(bytes[i]) << 16) | (u32::from(bytes[i + 1]) << 8) | u32::from(bytes[i + 2]);
        out.push(LUT[((n >> 18) & 0x3F) as usize]);
        out.push(LUT[((n >> 12) & 0x3F) as usize]);
        out.push(LUT[((n >> 6) & 0x3F) as usize]);
        out.push(LUT[(n & 0x3F) as usize]);
        i += 3;
    }
    let rem = bytes.len() - i;
    if rem == 1 {
        let n = u32::from(bytes[i]) << 16;
        out.push(LUT[((n >> 18) & 0x3F) as usize]);
        out.push(LUT[((n >> 12) & 0x3F) as usize]);
        out.push(b'=');
        out.push(b'=');
    } else if rem == 2 {
        let n = (u32::from(bytes[i]) << 16) | (u32::from(bytes[i + 1]) << 8);
        out.push(LUT[((n >> 18) & 0x3F) as usize]);
        out.push(LUT[((n >> 12) & 0x3F) as usize]);
        out.push(LUT[((n >> 6) & 0x3F) as usize]);
        out.push(b'=');
    }
    String::from_utf8(out).expect("ASCII base64")
}

/// Encodes a spec-valid `4096×4096` `RGBA8` PNG (`64 MiB` decoded) whose first `noise_rows` rows
/// carry deterministic uncompressible LCG bytes (`~5.9 MiB` raw PNG per image when `noise_rows = 285`,
/// so two `data:image/png;base64,...` URIs produce a `~15.8 MiB` JSON chunk saturating
/// `MAX_GLTF_JSON_BYTES = 16 MiB` while staging `~11.8 MiB` of raw `data:`-URI PNG bytes in Stage 1).
fn make_4096x4096_noisy_rgba_png(seed: u64, noise_rows: usize, fill_rgba: [u8; 4]) -> Vec<u8> {
    let mut pixels = vec![0u8; 4096 * 4096 * 4];
    let noisy_bytes = (noise_rows.min(4096)) * 4096 * 4;
    let mut state = seed ^ 0x9E37_79B9_7F4A_7C15;
    for chunk in pixels[..noisy_bytes].as_chunks_mut::<8>().0 {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        chunk.copy_from_slice(&state.to_le_bytes());
    }
    for px in pixels[noisy_bytes..].as_chunks_mut::<4>().0 {
        *px = fill_rgba;
    }
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, 4096, 4096);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::Fast);
    enc.set_filter(png::Filter::Up);
    let mut writer = enc.write_header().unwrap();
    writer.write_image_data(&pixels).unwrap();
    drop(writer);
    out
}

/// Encodes a spec-valid `4096×4096` `RGBA8` PNG (`64 MiB` decoded) using `Compression::Fast` and
/// `Filter::Up` so constant-colour rows compress cleanly to `~65 KiB`.
fn make_4096x4096_solid_rgba_png(rgba: [u8; 4]) -> Vec<u8> {
    let mut pixels = vec![0u8; 4096 * 4096 * 4];
    for px in pixels.as_chunks_mut::<4>().0 {
        *px = rgba;
    }
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, 4096, 4096);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::Fast);
    enc.set_filter(png::Filter::Up);
    let mut writer = enc.write_header().unwrap();
    writer.write_image_data(&pixels).unwrap();
    drop(writer);
    out
}

fn splice_ancillary_zeros(base_png: &[u8], tag: &[u8; 4], payload_len: usize) -> Vec<u8> {
    let len_u32 = u32::try_from(payload_len).unwrap();
    let mut out = Vec::with_capacity(base_png.len() + 12 + payload_len);
    out.extend_from_slice(&base_png[..33]);
    out.extend_from_slice(&len_u32.to_be_bytes());
    out.extend_from_slice(tag);
    out.resize(out.len() + payload_len, 0);
    // Pre-decode chunk framing rejects oversized chunks without reading CRC, and for <= 64 KiB
    // chunks we compute real CRC32 so `png::Decoder` never rejects on CRC first!
    let crc = if payload_len <= 64 * 1024 {
        let start = 33 + 8;
        png_crc32(tag, &out[start..start + payload_len])
    } else {
        0
    };
    out.extend_from_slice(&crc.to_be_bytes());
    out.extend_from_slice(&base_png[33..]);
    out
}

fn build_fixture_bytes(case_name: &str) -> Vec<u8> {
    let target_json = MAX_GLTF_JSON_BYTES - 16;
    match case_name {
        "extras_16mib" => {
            let prefix = br#"{"asset":{"version":"2.0"},"extras":["#;
            let suffix = br#"{"a":0}]}"#;
            let mut raw = Vec::with_capacity(target_json);
            raw.extend_from_slice(prefix);
            while raw.len() + 8 + suffix.len() <= target_json {
                raw.extend_from_slice(br#"{"a":0},"#);
            }
            raw.extend_from_slice(suffix);
            pack_raw_bytes_glb(&raw, &[])
        }
        "nodes_16mib" => {
            let prefix = br#"{"asset":{"version":"2.0"},"nodes":["#;
            let suffix = br#"{}]}"#;
            let mut raw = Vec::with_capacity(target_json);
            raw.extend_from_slice(prefix);
            while raw.len() + 3 + suffix.len() <= target_json {
                raw.extend_from_slice(b"{},");
            }
            raw.extend_from_slice(suffix);
            pack_raw_bytes_glb(&raw, &[])
        }
        "children_4079x2049" => {
            // Exact shape from `@claude` #2047 Should-Fix 1: 4,079 nodes * 2,049 children (~16 MiB JSON)
            // — previously deserialized 8.35M usizes (146 MiB); now aborts mid-stream at entry 4,097!
            let mut one_children = Vec::from(&b"{\"children\":["[..]);
            for c in 0..2_049usize {
                if c > 0 {
                    one_children.push(b',');
                }
                one_children.extend_from_slice(b"1");
            }
            one_children.extend_from_slice(b"]}");
            let mut raw = Vec::with_capacity(target_json);
            raw.extend_from_slice(br#"{"asset":{"version":"2.0"},"nodes":["#);
            let mut count = 0usize;
            while count < 4_079 && raw.len() + one_children.len() + 4 <= target_json {
                if count > 0 {
                    raw.push(b',');
                }
                raw.extend_from_slice(&one_children);
                count += 1;
            }
            raw.extend_from_slice(b"]}");
            pack_raw_bytes_glb(&raw, &[])
        }
        "primitives_1024x256" => {
            // Exact shape from `@claude` #2047 Should-Fix 1: 1,024 meshes * 256 `{}` primitives
            // (262,144 RawPrimitive structs -> 32 MiB in R2; now aborts mid-stream at 2,049!).
            let mut one_mesh = Vec::from(&b"{\"primitives\":["[..]);
            for p in 0..256usize {
                if p > 0 {
                    one_mesh.push(b',');
                }
                one_mesh.extend_from_slice(b"{}");
            }
            one_mesh.extend_from_slice(b"]}");
            let mut raw = Vec::from(&b"{\"asset\":{\"version\":\"2.0\"},\"meshes\":["[..]);
            for m in 0..1_024usize {
                if m > 0 {
                    raw.push(b',');
                }
                raw.extend_from_slice(&one_mesh);
            }
            raw.extend_from_slice(b"]}");
            pack_raw_bytes_glb(&raw, &[])
        }
        "aliased_1024_views_valid_png" => {
            // 1,024 distinct `bufferView` entries aliasing the SAME `(0, 0, len)` PNG span:
            // must validate & decode AT MOST ONCE (`stats.unique_png_decodes == 1`)!
            let png = make_tiny_2x2_png();
            let views: Vec<serde_json::Value> = (0..MAX_GLTF_IMAGES)
                .map(|_| serde_json::json!({ "buffer": 0, "byteOffset": 0, "byteLength": png.len() }))
                .collect();
            let imgs: Vec<serde_json::Value> = (0..MAX_GLTF_IMAGES)
                .map(|vi| serde_json::json!({ "bufferView": vi, "mimeType": "image/png" }))
                .collect();
            let j = serde_json::json!({
                "asset": { "version": "2.0" },
                "buffers": [{ "byteLength": png.len() }],
                "bufferViews": views,
                "images": imgs
            });
            pack_raw_bytes_glb(&serde_json::to_vec(&j).unwrap(), &png)
        }
        "aliased_1024_views_66mb_png" => {
            // Exact `@claude` #2047 Blocker repro: ~66 MB `.glb` with 1,024 distinct `bufferView`s
            // aliasing one ~64 MiB skipped-chunk `iCCP` PNG (`19.4 s` in R2 -> `< 5 ms` in R3!).
            let base = make_tiny_2x2_png();
            let big_png = splice_ancillary_zeros(&base, b"iCCP", 63 * 1024 * 1024);
            let views: Vec<serde_json::Value> = (0..MAX_GLTF_IMAGES)
                .map(|_| serde_json::json!({ "buffer": 0, "byteOffset": 0, "byteLength": big_png.len() }))
                .collect();
            let imgs: Vec<serde_json::Value> = (0..MAX_GLTF_IMAGES)
                .map(|vi| serde_json::json!({ "bufferView": vi, "mimeType": "image/png" }))
                .collect();
            let j = serde_json::json!({
                "asset": { "version": "2.0" },
                "buffers": [{ "byteLength": big_png.len() }],
                "bufferViews": views,
                "images": imgs
            });
            pack_raw_bytes_glb(&serde_json::to_vec(&j).unwrap(), &big_png)
        }
        "overlapping_1024_png_spans" => {
            // 1,024 distinct overlapping 64 KiB spans (`byteOffset = i * 4`, `byteLength = 65536`)
            // -> `64 MiB > MAX_GLTF_TOTAL_PNG_INPUT_BYTES` (32 MiB) + invalid PNG framing!
            let base = make_tiny_2x2_png();
            let span_len = 65_536usize;
            let mut bin = splice_ancillary_zeros(&base, b"zTXt", 60 * 1024);
            bin.resize(span_len + MAX_GLTF_IMAGES * 4, 0);
            let views: Vec<serde_json::Value> = (0..MAX_GLTF_IMAGES)
                .map(|i| serde_json::json!({ "buffer": 0, "byteOffset": i * 4, "byteLength": span_len }))
                .collect();
            let imgs: Vec<serde_json::Value> = (0..MAX_GLTF_IMAGES)
                .map(|vi| serde_json::json!({ "bufferView": vi, "mimeType": "image/png" }))
                .collect();
            let j = serde_json::json!({
                "asset": { "version": "2.0" },
                "buffers": [{ "byteLength": bin.len() }],
                "bufferViews": views,
                "images": imgs
            });
            pack_raw_bytes_glb(&serde_json::to_vec(&j).unwrap(), &bin)
        }
        "unknown_chunk_foob_16mib" => {
            // Single image under 32 MiB PNG input budget carrying a 16 MiB unknown ancillary `foOb`
            // chunk (`17.7 s` in R2 -> rejected pre-decode in microseconds by chunk-header walk!).
            let base = make_tiny_2x2_png();
            let foob_png = splice_ancillary_zeros(&base, b"foOb", 16 * 1024 * 1024);
            let j = serde_json::json!({
                "asset": { "version": "2.0" },
                "buffers": [{ "byteLength": foob_png.len() }],
                "bufferViews": [{ "buffer": 0, "byteOffset": 0, "byteLength": foob_png.len() }],
                "images": [{ "bufferView": 0, "mimeType": "image/png" }]
            });
            pack_raw_bytes_glb(&serde_json::to_vec(&j).unwrap(), &foob_png)
        }
        "png_chunk_spam_100k" => {
            // 100,000 tiny 0-byte ancillary `foOb` chunks (`1.2 MB` PNG -> rejected at chunk 65!).
            let base = make_tiny_2x2_png();
            let mut spam = Vec::with_capacity(base.len() + 100_000 * 12);
            spam.extend_from_slice(&base[..33]);
            for _ in 0..100_000 {
                spam.extend_from_slice(&0u32.to_be_bytes());
                spam.extend_from_slice(b"foOb");
                spam.extend_from_slice(&0u32.to_be_bytes());
            }
            spam.extend_from_slice(&base[33..]);
            let j = serde_json::json!({
                "asset": { "version": "2.0" },
                "buffers": [{ "byteLength": spam.len() }],
                "bufferViews": [{ "buffer": 0, "byteOffset": 0, "byteLength": spam.len() }],
                "images": [{ "bufferView": 0, "mimeType": "image/png" }]
            });
            pack_raw_bytes_glb(&serde_json::to_vec(&j).unwrap(), &spam)
        }
        "instanced_4096x3m_indices" => {
            // Exact `@claude` #2047 Should-Fix 3 repro: 4,096 nodes instancing one 3,000,000-index
            // (`MAX_GLTF_INDICES_PER_PRIMITIVE`) primitive = 12.288 billion indices/frame!
            // Uses `U8` indices (3,000,000 B = ~2.86 MiB BIN) so fixture writes fast and passes
            // every primitive/buffer check before Stage 1's instanced draw-work budget rejects it!
            let idx_count = MAX_GLTF_INDICES_PER_PRIMITIVE; // 3,000,000
            let mut bin = vec![0u8; 36 + idx_count];
            bin[12..16].copy_from_slice(&1.0f32.to_le_bytes());
            bin[28..32].copy_from_slice(&1.0f32.to_le_bytes());
            for i in 0..idx_count {
                bin[36 + i] = u8::try_from(i % 3).unwrap();
            }
            let nodes: Vec<serde_json::Value> = (0..MAX_GLTF_NODES)
                .map(|_| serde_json::json!({ "mesh": 0 }))
                .collect();
            let j = serde_json::json!({
                "asset": { "version": "2.0" },
                "buffers": [{ "byteLength": bin.len() }],
                "bufferViews": [
                    { "buffer": 0, "byteOffset": 0, "byteLength": 36 },
                    { "buffer": 0, "byteOffset": 36, "byteLength": idx_count }
                ],
                "accessors": [
                    { "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3" },
                    { "bufferView": 1, "componentType": 5121, "count": idx_count, "type": "SCALAR" }
                ],
                "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0 }, "indices": 1 }] }],
                "nodes": nodes
            });
            pack_raw_bytes_glb(&serde_json::to_vec(&j).unwrap(), &bin)
        }
        "max_budget_valid_glb" => {
            // Valid max-budget `.glb` saturating ALL decoded document budgets simultaneously
            // (`@claude` #2047 Should-Fix 2):
            // - `buffers[0].byteLength = 128 MiB` (`MAX_GLTF_BUFFER_BYTES`),
            // - `2` distinct `4096×4096` `RGBA8` PNGs (`128.00 MiB == MAX_GLTF_TOTAL_IMAGE_BYTES`,
            //   `unique_png_decodes == 2`),
            // - `2` primitives × `1,000,000` vertices = `2,000,000 == MAX_GLTF_TOTAL_VERTICES`
            //   (`128.00 MiB` `Vec<Vertex3d>`),
            // - `2` primitives × `3,000,000` indices = `6,000,000 == MAX_GLTF_TOTAL_INDICES`
            //   (`24.00 MiB` `IndexBuffer3d::U32`).
            let v_per_prim = MAX_GLTF_VERTICES_PER_PRIMITIVE; // 1,000,000
            let i_per_prim = MAX_GLTF_INDICES_PER_PRIMITIVE; // 3,000,000
            let png0 = make_4096x4096_solid_rgba_png([48, 128, 210, 255]);
            let png1 = make_4096x4096_solid_rgba_png([210, 96, 52, 255]);

            let mut bin = Vec::with_capacity(MAX_GLTF_BUFFER_BYTES);
            // Position (12 B * 1M = 12 MB)
            let pos_off = bin.len();
            bin.resize(pos_off + v_per_prim * 12, 0);
            // Ensure non-degenerate triangle on first 3 vertices:
            bin[pos_off + 12..pos_off + 16].copy_from_slice(&1.0f32.to_le_bytes());
            bin[pos_off + 28..pos_off + 32].copy_from_slice(&1.0f32.to_le_bytes());
            let pos_len = v_per_prim * 12;

            // Normal (12 B * 1M = 12 MB, +Y = [0, 1, 0])
            let nrm_off = bin.len();
            let up = [0.0f32, 1.0f32, 0.0f32];
            let mut up_bytes = [0u8; 12];
            up_bytes[0..4].copy_from_slice(&up[0].to_le_bytes());
            up_bytes[4..8].copy_from_slice(&up[1].to_le_bytes());
            up_bytes[8..12].copy_from_slice(&up[2].to_le_bytes());
            bin.reserve(v_per_prim * 12);
            for _ in 0..v_per_prim {
                bin.extend_from_slice(&up_bytes);
            }
            let nrm_len = v_per_prim * 12;

            // Tangent (16 B * 1M = 16 MB, [+X, +1] = [1, 0, 0, 1])
            let tan_off = bin.len();
            let mut tan_bytes = [0u8; 16];
            tan_bytes[0..4].copy_from_slice(&1.0f32.to_le_bytes());
            tan_bytes[12..16].copy_from_slice(&1.0f32.to_le_bytes());
            bin.reserve(v_per_prim * 16);
            for _ in 0..v_per_prim {
                bin.extend_from_slice(&tan_bytes);
            }
            let tan_len = v_per_prim * 16;

            // Indices (U32: 4 B * 3M = 12 MB, referencing 0, 1, 2, ..., v_per_prim - 1)
            let idx_off = bin.len();
            bin.reserve(i_per_prim * 4);
            for k in 0..i_per_prim {
                let idx = u32::try_from(k % v_per_prim).unwrap();
                bin.extend_from_slice(&idx.to_le_bytes());
            }
            let idx_len = i_per_prim * 4;

            let png0_off = bin.len();
            bin.extend_from_slice(&png0);
            let png0_len = png0.len();
            while !bin.len().is_multiple_of(4) {
                bin.push(0);
            }
            let png1_off = bin.len();
            bin.extend_from_slice(&png1);
            let png1_len = png1.len();

            assert!(bin.len() <= MAX_GLTF_BUFFER_BYTES);
            // Pad `buffers[0]` to the exact `128 MiB` `MAX_GLTF_BUFFER_BYTES` ceiling!
            bin.resize(MAX_GLTF_BUFFER_BYTES, 0);

            let j = serde_json::json!({
                "asset": { "version": "2.0" },
                "buffers": [{ "byteLength": MAX_GLTF_BUFFER_BYTES }],
                "bufferViews": [
                    { "buffer": 0, "byteOffset": pos_off, "byteLength": pos_len },
                    { "buffer": 0, "byteOffset": nrm_off, "byteLength": nrm_len },
                    { "buffer": 0, "byteOffset": tan_off, "byteLength": tan_len },
                    { "buffer": 0, "byteOffset": idx_off, "byteLength": idx_len },
                    { "buffer": 0, "byteOffset": png0_off, "byteLength": png0_len },
                    { "buffer": 0, "byteOffset": png1_off, "byteLength": png1_len }
                ],
                "accessors": [
                    { "bufferView": 0, "componentType": 5126, "count": v_per_prim, "type": "VEC3" },
                    { "bufferView": 1, "componentType": 5126, "count": v_per_prim, "type": "VEC3" },
                    { "bufferView": 2, "componentType": 5126, "count": v_per_prim, "type": "VEC4" },
                    { "bufferView": 3, "componentType": 5125, "count": i_per_prim, "type": "SCALAR" }
                ],
                "images": [
                    { "bufferView": 4, "mimeType": "image/png" },
                    { "bufferView": 5, "mimeType": "image/png" }
                ],
                "textures": [
                    { "source": 0 },
                    { "source": 1 }
                ],
                "materials": [
                    { "pbrMetallicRoughness": { "baseColorTexture": { "index": 0 } } },
                    { "pbrMetallicRoughness": { "baseColorTexture": { "index": 1 } } }
                ],
                "meshes": [{
                    "primitives": [
                        {
                            "attributes": { "POSITION": 0, "NORMAL": 1, "TANGENT": 2 },
                            "indices": 3,
                            "material": 0
                        },
                        {
                            "attributes": { "POSITION": 0, "NORMAL": 1, "TANGENT": 2 },
                            "indices": 3,
                            "material": 1
                        }
                    ]
                }],
                "nodes": [{ "mesh": 0 }],
                "scenes": [{ "nodes": [0] }],
                "scene": 0
            });
            pack_raw_bytes_glb(&serde_json::to_vec(&j).unwrap(), &bin)
        }
        "max_budget_no_tangent_consistent_uv"
        | "max_budget_no_tangent_mixed_uv"
        | "max_budget_no_tangent_mixed_uv_data_uri_png" => {
            // Max-budget valid `.glb` omitting BOTH `NORMAL` and `TANGENT` (`@claude` #2062 R3.1
            // Item 1), exercising full `compute_smooth_normals` + weld-by-sort
            // `compute_mikktspace_tangents` across `2 × 1,000,000 = 2,000,000` vertices,
            // `2 × 3,000,000 = 6,000,000` indices, `2 × 4096×4096` RGBA8 PNGs (`128 MiB`), and a
            // full `128 MiB` `BIN` chunk:
            // - `consistent_uv`: every triangle across the 1M-vertex ribbon has positive UV
            //   determinant (`det > 0`), exercising the single-orientation weld-by-sort path.
            // - `mixed_uv`: folded accordion UV chart (`u` alternating `0.0 <-> 0.25` each column)
            //   with wrap-around closing triangles + 2,000 duplicated seam vertices so shared
            //   vertices participate in BOTH `+1` and `-1` UV-orientation triangles while also
            //   exercising multi-vertex equal-key run reduction!
            let use_data_uri_png = case_name == "max_budget_no_tangent_mixed_uv_data_uri_png";
            let mixed_uv = case_name == "max_budget_no_tangent_mixed_uv" || use_data_uri_png;
            let v_per_prim = MAX_GLTF_VERTICES_PER_PRIMITIVE; // 1,000,000
            let i_per_prim = MAX_GLTF_INDICES_PER_PRIMITIVE; // 3,000,000
            let (png0, png1) = if use_data_uri_png {
                (
                    make_4096x4096_noisy_rgba_png(0xA11C_E001, 285, [48, 128, 210, 255]),
                    make_4096x4096_noisy_rgba_png(0xB22D_F002, 285, [210, 96, 52, 255]),
                )
            } else {
                (
                    make_4096x4096_solid_rgba_png([48, 128, 210, 255]),
                    make_4096x4096_solid_rgba_png([210, 96, 52, 255]),
                )
            };

            let mut bin = Vec::with_capacity(MAX_GLTF_BUFFER_BYTES);

            // 1. POSITION (`1,000,000 * 12 B = 12,000,000 B`): non-degenerate +Y ribbon in XZ plane
            //    (with the final 2,000 vertices in `mixed_uv` duplicating `0..2,000` to exercise
            //    multi-vertex seam runs alongside 998,000 unique shared +/- vertices).
            let pos_off = bin.len();
            let unique_verts = if mixed_uv {
                v_per_prim - 2_000
            } else {
                v_per_prim
            };
            bin.reserve(v_per_prim * 12);
            for vi in 0..v_per_prim {
                let src_vi = if vi < unique_verts {
                    vi
                } else {
                    vi - unique_verts
                };
                let col = (src_vi / 2) as f32;
                let x = col * 0.01;
                let y = 0.0f32;
                let z = if src_vi % 2 == 0 { 0.0f32 } else { 1.0f32 };
                bin.extend_from_slice(&x.to_le_bytes());
                bin.extend_from_slice(&y.to_le_bytes());
                bin.extend_from_slice(&z.to_le_bytes());
            }
            let pos_len = v_per_prim * 12;

            // 2. TEXCOORD_0 (`1,000,000 * 8 B = 8,000,000 B`)
            let uv_off = bin.len();
            bin.reserve(v_per_prim * 8);
            for vi in 0..v_per_prim {
                let src_vi = if vi < unique_verts {
                    vi
                } else {
                    vi - unique_verts
                };
                let m = src_vi / 2;
                let u = if mixed_uv {
                    if m % 2 == 0 { 0.0f32 } else { 0.25f32 }
                } else {
                    (m as f32) * 0.01
                };
                let v = if src_vi % 2 == 0 { 0.0f32 } else { 1.0f32 };
                bin.extend_from_slice(&u.to_le_bytes());
                bin.extend_from_slice(&v.to_le_bytes());
            }
            let uv_len = v_per_prim * 8;

            // 3. INDICES (`3,000,000 * 4 B = 12,000,000 B`, `1,000,000` non-degenerate +Y Ccw triangles)
            let idx_off = bin.len();
            bin.reserve(i_per_prim * 4);
            let tri_count = i_per_prim / 3; // 1,000,000 triangles
            let cols = unique_verts / 2; // 500,000 (consistent) or 499,000 (mixed)
            for t in 0..tri_count {
                let (a, b, c) = if t < unique_verts - 2 {
                    if t % 2 == 0 {
                        (t, t + 1, t + 2)
                    } else {
                        (t, t + 2, t + 1)
                    }
                } else if mixed_uv && t < unique_verts {
                    // Wrap-around odd column `cols - 1` (`u = 0.25 -> u_0 = 0.0`, `det < 0`) so
                    // boundary vertices `0, 1, unique_verts - 2, unique_verts - 1` ALSO see both
                    // `+1` and `-1` UV orientations!
                    let last_even = unique_verts - 2;
                    let last_odd = unique_verts - 1;
                    if t == unique_verts - 2 {
                        (last_even, last_odd, 0)
                    } else {
                        (last_odd, 1, 0)
                    }
                } else if mixed_uv {
                    // Exercise the 2,000 duplicated seam vertices `unique_verts..v_per_prim`:
                    let dt = (t - unique_verts) % (2_000 - 2);
                    let base = unique_verts + dt;
                    if dt % 2 == 0 {
                        (base, base + 1, base + 2)
                    } else {
                        (base, base + 2, base + 1)
                    }
                } else {
                    let _ = cols;
                    if t % 2 == 0 { (0, 1, 2) } else { (1, 3, 2) }
                };
                bin.extend_from_slice(&u32::try_from(a).unwrap().to_le_bytes());
                bin.extend_from_slice(&u32::try_from(b).unwrap().to_le_bytes());
                bin.extend_from_slice(&u32::try_from(c).unwrap().to_le_bytes());
            }
            let idx_len = i_per_prim * 4;

            let (views_json, images_json) = if use_data_uri_png {
                assert!(bin.len() <= MAX_GLTF_BUFFER_BYTES);
                bin.resize(MAX_GLTF_BUFFER_BYTES, 0);
                let uri0 = format!("data:image/png;base64,{}", encode_base64(&png0));
                let uri1 = format!("data:image/png;base64,{}", encode_base64(&png1));
                (
                    serde_json::json!([
                        { "buffer": 0, "byteOffset": pos_off, "byteLength": pos_len },
                        { "buffer": 0, "byteOffset": uv_off, "byteLength": uv_len },
                        { "buffer": 0, "byteOffset": idx_off, "byteLength": idx_len }
                    ]),
                    serde_json::json!([
                        { "uri": uri0 },
                        { "uri": uri1 }
                    ]),
                )
            } else {
                let png0_off = bin.len();
                bin.extend_from_slice(&png0);
                let png0_len = png0.len();
                while !bin.len().is_multiple_of(4) {
                    bin.push(0);
                }
                let png1_off = bin.len();
                bin.extend_from_slice(&png1);
                let png1_len = png1.len();
                assert!(bin.len() <= MAX_GLTF_BUFFER_BYTES);
                bin.resize(MAX_GLTF_BUFFER_BYTES, 0);
                (
                    serde_json::json!([
                        { "buffer": 0, "byteOffset": pos_off, "byteLength": pos_len },
                        { "buffer": 0, "byteOffset": uv_off, "byteLength": uv_len },
                        { "buffer": 0, "byteOffset": idx_off, "byteLength": idx_len },
                        { "buffer": 0, "byteOffset": png0_off, "byteLength": png0_len },
                        { "buffer": 0, "byteOffset": png1_off, "byteLength": png1_len }
                    ]),
                    serde_json::json!([
                        { "bufferView": 3, "mimeType": "image/png" },
                        { "bufferView": 4, "mimeType": "image/png" }
                    ]),
                )
            };

            let j = serde_json::json!({
                "asset": { "version": "2.0" },
                "buffers": [{ "byteLength": MAX_GLTF_BUFFER_BYTES }],
                "bufferViews": views_json,
                "accessors": [
                    { "bufferView": 0, "componentType": 5126, "count": v_per_prim, "type": "VEC3" },
                    { "bufferView": 1, "componentType": 5126, "count": v_per_prim, "type": "VEC2" },
                    { "bufferView": 2, "componentType": 5125, "count": i_per_prim, "type": "SCALAR" }
                ],
                "images": images_json,
                "textures": [
                    { "source": 0 },
                    { "source": 1 }
                ],
                "materials": [
                    { "pbrMetallicRoughness": { "baseColorTexture": { "index": 0 } } },
                    { "pbrMetallicRoughness": { "baseColorTexture": { "index": 1 } } }
                ],
                "meshes": [{
                    "primitives": [
                        {
                            "attributes": { "POSITION": 0, "TEXCOORD_0": 1 },
                            "indices": 2,
                            "material": 0
                        },
                        {
                            "attributes": { "POSITION": 0, "TEXCOORD_0": 1 },
                            "indices": 2,
                            "material": 1
                        }
                    ]
                }],
                "nodes": [{ "mesh": 0 }],
                "scenes": [{ "nodes": [0] }],
                "scene": 0
            });
            pack_raw_bytes_glb(&serde_json::to_vec(&j).unwrap(), &bin)
        }
        other => panic!("unknown hostile/max-budget corpus case: {other}"),
    }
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

fn run_calibration_8mib_child() {
    let (rss_b, hwm_b) = current_memory_footprint_bytes();
    let mut probe = vec![0x5Au8; 8 * 1024 * 1024];
    for i in (0..probe.len()).step_by(4096) {
        probe[i] = probe[i].wrapping_add(1);
    }
    std::hint::black_box(probe.as_slice());
    let (rss_a, hwm_a) = current_memory_footprint_bytes();
    drop(probe);
    let rss_delta = rss_a.saturating_sub(rss_b);
    let hwm_delta = hwm_a.saturating_sub(hwm_b);
    println!(
        "[hostile_mem_child] case=calibration_8mib file_bytes=0 rss_before={rss_b} rss_after={rss_a} rss_delta={rss_delta} hwm_before={hwm_b} hwm_after={hwm_a} hwm_delta={hwm_delta}"
    );
    #[cfg(any(target_arch = "wasm32", target_os = "linux"))]
    assert!(
        hwm_delta >= 7 * 1024 * 1024,
        "positive-control 8 MiB allocation calibration failed: meter reported hwm_delta={hwm_delta} B (< 7 MiB)!"
    );
}

fn run_single_child_case(case_name: &str, glb_path: &Path) {
    if case_name == "calibration_8mib" {
        run_calibration_8mib_child();
        return;
    }

    let glb_bytes = std::fs::read(glb_path)
        .unwrap_or_else(|e| panic!("failed to read child fixture {}: {e}", glb_path.display()));
    let file_bytes = glb_bytes.len();

    let (rss_b, hwm_b) = current_memory_footprint_bytes();
    let res = decode_glb_bytes_with_stats(&glb_bytes);
    std::hint::black_box(&res);
    let (rss_a, hwm_a) = current_memory_footprint_bytes();

    let rss_delta = rss_a.saturating_sub(rss_b);
    let hwm_delta = hwm_a.saturating_sub(hwm_b);
    println!(
        "[hostile_mem_child] case={case_name} file_bytes={file_bytes} rss_before={rss_b} rss_after={rss_a} rss_delta={rss_delta} hwm_before={hwm_b} hwm_after={hwm_a} hwm_delta={hwm_delta}"
    );

    const MAX_HOSTILE_DECODER_DELTA: usize = 16 * 1024 * 1024; // 16 MiB strict decoder delta cap!
    match case_name {
        "extras_16mib" => {
            let (doc, _) = res.expect("extras_16mib must succeed via streaming IgnoredAny");
            assert!(doc.nodes.is_empty());
            assert!(
                hwm_delta < MAX_HOSTILE_DECODER_DELTA,
                "extras_16mib hwm_delta {hwm_delta} >= {MAX_HOSTILE_DECODER_DELTA}"
            );
        }
        "aliased_1024_views_valid_png" => {
            let (doc, stats) =
                res.expect("1,024 aliased bufferViews over valid 2x2 PNG must succeed");
            assert_eq!(doc.images.len(), MAX_GLTF_IMAGES);
            assert_eq!(stats.unique_png_decodes, 1);
            assert!(
                hwm_delta < MAX_HOSTILE_DECODER_DELTA,
                "aliased_1024_views_valid_png hwm_delta {hwm_delta} >= {MAX_HOSTILE_DECODER_DELTA}"
            );
        }
        "nodes_16mib"
        | "children_4079x2049"
        | "primitives_1024x256"
        | "aliased_1024_views_66mb_png"
        | "overlapping_1024_png_spans"
        | "unknown_chunk_foob_16mib"
        | "png_chunk_spam_100k"
        | "instanced_4096x3m_indices" => {
            let err = res.expect_err("hostile corpus case must be rejected");
            assert!(
                matches!(err, GltfError::LimitExceeded(_) | GltfError::ImageDecode(_)),
                "unexpected error variant on {case_name}: {err:?}"
            );
            assert!(
                hwm_delta < MAX_HOSTILE_DECODER_DELTA,
                "{case_name} exceeded strict 16 MiB decoder delta cap: hwm_delta={hwm_delta} B"
            );
        }
        "max_budget_valid_glb" => {
            let (doc, stats) = res.expect("max_budget_valid_glb must decode cleanly");
            assert_eq!(doc.images.len(), 2);
            assert_eq!(stats.unique_png_decodes, 2);
            assert_eq!(doc.meshes[0].vertices.len(), MAX_GLTF_TOTAL_VERTICES);
            assert_eq!(doc.meshes[0].indices.len(), MAX_GLTF_TOTAL_INDICES);
            // Live payload = 272.96 MiB (`286,217,728 B`) -> decoder delta bounded to `270..=292 MiB`.
            assert!(
                (270 * 1024 * 1024..=292 * 1024 * 1024).contains(&hwm_delta),
                "max_budget_valid_glb expected 270..=292 MiB decoder delta, got hwm_delta={hwm_delta} B (hwm_after={hwm_a} B)"
            );
        }
        "max_budget_no_tangent_consistent_uv" => {
            let (doc, stats) =
                res.expect("max_budget_no_tangent_consistent_uv must decode & synthesize tangents");
            assert_eq!(doc.images.len(), 2);
            assert_eq!(stats.unique_png_decodes, 2);
            assert_eq!(doc.meshes[0].vertices.len(), MAX_GLTF_TOTAL_VERTICES);
            assert_eq!(doc.meshes[0].indices.len(), MAX_GLTF_TOTAL_INDICES);
            // Verify synthesized smooth normals (+Y) and unit MikkTSpace tangents (+X, w=+1):
            let v0 = &doc.meshes[0].vertices[0];
            assert!(
                (v0.normal[1] - 1.0).abs() < 1e-4,
                "expected +Y normal, got {:?}",
                v0.normal
            );
            assert!(
                (v0.tangent[0] - 1.0).abs() < 1e-4 && v0.tangent[3] == 1.0,
                "got {:?}",
                v0.tangent
            );
            // Theoretical: `272.96 MiB` live + `27.66 MiB` single-orient weld-by-sort = `300.62 MiB`
            // (vs `440.7 MiB` native / `429.4 MiB` Wasm in R3's `HashMap`!). Enforce `295..=320 MiB`!
            assert!(
                (295 * 1024 * 1024..=320 * 1024 * 1024).contains(&hwm_delta),
                "max_budget_no_tangent_consistent_uv expected 295..=320 MiB decoder delta, got hwm_delta={hwm_delta} B (hwm_after={hwm_a} B)"
            );
        }
        "max_budget_no_tangent_mixed_uv" => {
            let (doc, stats) = res
                .expect("max_budget_no_tangent_mixed_uv must decode & synthesize mixed tangents");
            assert_eq!(doc.images.len(), 2);
            assert_eq!(stats.unique_png_decodes, 2);
            assert_eq!(doc.meshes[0].vertices.len(), MAX_GLTF_TOTAL_VERTICES);
            assert_eq!(doc.meshes[0].indices.len(), MAX_GLTF_TOTAL_INDICES);
            // Verify both `+1.0` and `-1.0` handedness signs were synthesized across the mesh:
            let saw_pos = doc.meshes[0].vertices[..64]
                .iter()
                .any(|v| v.tangent[3] == 1.0);
            let saw_neg = doc.meshes[0].vertices[..64]
                .iter()
                .any(|v| v.tangent[3] == -1.0);
            assert!(
                saw_pos && saw_neg,
                "expected both +1 and -1 tangent handedness signs"
            );
            // Theoretical: `272.96 MiB` live + `50.55 MiB` dual-orient weld-by-sort = `323.51 MiB`
            // (vs `~670 MiB` delta / `~805 MiB` total in R3's `HashMap`!). Enforce `318..=345 MiB`!
            assert!(
                (318 * 1024 * 1024..=345 * 1024 * 1024).contains(&hwm_delta),
                "max_budget_no_tangent_mixed_uv expected 318..=345 MiB decoder delta, got hwm_delta={hwm_delta} B (hwm_after={hwm_a} B)"
            );
        }
        "max_budget_no_tangent_mixed_uv_data_uri_png" => {
            let (doc, stats) = res.expect(
                "max_budget_no_tangent_mixed_uv_data_uri_png must decode data-URI PNGs & mixed tangents",
            );
            assert_eq!(doc.images.len(), 2);
            assert_eq!(stats.unique_png_decodes, 2);
            assert!(
                stats.total_png_input_bytes > 10 * 1024 * 1024,
                "expected > 10 MiB raw data-URI PNG staging, got {} B",
                stats.total_png_input_bytes
            );
            assert_eq!(doc.meshes[0].vertices.len(), MAX_GLTF_TOTAL_VERTICES);
            assert_eq!(doc.meshes[0].indices.len(), MAX_GLTF_TOTAL_INDICES);
            // Exercises full `~143.6 MiB` `.glb` (`~15.6 MiB` Base64 JSON + `128 MiB` BIN) with
            // `data:`-URI PNG Stage 1 staging + `2M`-vertex mixed-UV MikkTSpace synthesis; must
            // stay within `ADR-0010` §3.2's `318..=356 MiB` general theoretical decoder delta cap!
            assert!(
                (318 * 1024 * 1024..=356 * 1024 * 1024).contains(&hwm_delta),
                "max_budget_no_tangent_mixed_uv_data_uri_png expected 318..=356 MiB decoder delta, got hwm_delta={hwm_delta} B (hwm_after={hwm_a} B)"
            );
        }
        other => panic!("unexpected child case {other}"),
    }
}

fn write_corpus_to_dir(dir: &Path) {
    std::fs::create_dir_all(dir).expect("create corpus dir");
    for &case_name in ALL_CORPUS_CASES {
        let path = dir.join(format!("{case_name}.glb"));
        let bytes = build_fixture_bytes(case_name);
        std::fs::write(&path, &bytes).expect("write .glb fixture");
        println!(
            "[hostile_corpus_written] case={case_name} bytes={} path={}",
            bytes.len(),
            path.display()
        );
    }
}

#[test]
fn out_of_process_hostile_and_max_budget_glb_memory_gate() {
    if let Ok(corpus_dir) = std::env::var("PATINA_HOSTILE_WRITE_CORPUS_DIR")
        && !corpus_dir.is_empty()
    {
        write_corpus_to_dir(Path::new(&corpus_dir));
        return;
    }

    if let Ok(child_case) = std::env::var("PATINA_HOSTILE_CHILD_CASE")
        && !child_case.is_empty()
    {
        let glb_path = std::env::var("PATINA_HOSTILE_CHILD_GLB")
            .map(PathBuf::from)
            .unwrap_or_default();
        run_single_child_case(&child_case, &glb_path);
        return;
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        let exe = std::env::current_exe().expect("resolve current_exe for child runner");
        let work_dir =
            std::env::temp_dir().join(format!("patina_m3_r3_hostile_{}", std::process::id()));
        std::fs::create_dir_all(&work_dir).expect("create hostile work_dir");

        struct DirGuard(PathBuf);
        impl Drop for DirGuard {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _guard = DirGuard(work_dir.clone());

        // 0. Positive-control calibration child (`8 MiB` allocation -> must report >= 7 MiB delta!):
        let cal_out = std::process::Command::new(&exe)
            .arg("--exact")
            .arg("out_of_process_hostile_and_max_budget_glb_memory_gate")
            .arg("--nocapture")
            .env("PATINA_HOSTILE_CHILD_CASE", "calibration_8mib")
            .output()
            .expect("spawn calibration_8mib child");
        let cal_stdout = String::from_utf8_lossy(&cal_out.stdout);
        let cal_stderr = String::from_utf8_lossy(&cal_out.stderr);
        assert!(
            cal_out.status.success()
                && cal_stdout.contains("[hostile_mem_child] case=calibration_8mib"),
            "calibration_8mib child failed:\nstdout:\n{cal_stdout}\nstderr:\n{cal_stderr}"
        );
        for line in cal_stdout.lines() {
            if line.contains("[hostile_mem_child]") {
                println!("{line}");
            }
        }

        // 1..11. Write one fixture at a time in the parent, run a brand-new OS child process that
        //        ONLY reads the file & decodes it, verify child exit 0 + `[hostile_mem_child]`, and
        //        unlink the fixture immediately so TMPDIR disk footprint stays minimal!
        for &case_name in ALL_CORPUS_CASES {
            let glb_path = work_dir.join(format!("{case_name}.glb"));
            {
                let bytes = build_fixture_bytes(case_name);
                std::fs::write(&glb_path, &bytes).expect("write child fixture");
            }
            let out = std::process::Command::new(&exe)
                .arg("--exact")
                .arg("out_of_process_hostile_and_max_budget_glb_memory_gate")
                .arg("--nocapture")
                .env("PATINA_HOSTILE_CHILD_CASE", case_name)
                .env("PATINA_HOSTILE_CHILD_GLB", &glb_path)
                .output()
                .unwrap_or_else(|e| panic!("failed to spawn child for {case_name}: {e}"));
            let _ = std::fs::remove_file(&glb_path);
            let stdout = String::from_utf8_lossy(&out.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(
                out.status.success()
                    && stdout.contains(&format!("[hostile_mem_child] case={case_name} ")),
                "child case {case_name} failed:\nstdout:\n{stdout}\nstderr:\n{stderr}"
            );
            for line in stdout.lines() {
                if line.contains("[hostile_mem_child]") {
                    println!("{line}");
                }
            }
        }
    }

    #[cfg(target_arch = "wasm32")]
    {
        // Standalone `cargo test --target wasm32-wasip1 -p engine_mesh` mode (compatible with CI
        // `wasmtime` with zero filesystem preopens; fresh-instance out-of-process WASI measurement
        // across all 12 cases runs via `tools/m2_verify/wasi_hostile_mem_m3.mjs`).
        run_calibration_8mib_child();
        for &case_name in &[
            "extras_16mib",
            "nodes_16mib",
            "children_4079x2049",
            "primitives_1024x256",
            "aliased_1024_views_valid_png",
            "overlapping_1024_png_spans",
            "unknown_chunk_foob_16mib",
            "png_chunk_spam_100k",
            "instanced_4096x3m_indices",
        ] {
            let bytes = build_fixture_bytes(case_name);
            let res = decode_glb_bytes_with_stats(&bytes);
            match case_name {
                "extras_16mib" => {
                    assert!(res.is_ok());
                }
                "aliased_1024_views_valid_png" => {
                    let (doc, stats) = res.expect("aliased valid PNG must decode");
                    assert_eq!(doc.images.len(), MAX_GLTF_IMAGES);
                    assert_eq!(stats.unique_png_decodes, 1);
                }
                _ => {
                    assert!(res.is_err(), "expected error on {case_name}");
                }
            }
        }
    }
}
