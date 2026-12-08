#![forbid(unsafe_code)]
//! Fail-closed downstream `*.png` corpus compatibility gate (`ADR-0010` §3.2 & §6 `M3` `R3.1`).
//!
//! Verifies that every tracked `*.png` asset under `PATINA_DOWNSTREAM_PNG_ROOT` passes
//! [`engine_assets::validate_png_chunk_framing`] (`<= 64 KiB` ancillary chunks, `<= 64` ancillary
//! chunks, `<= 8,256` total chunks, contiguous `IDAT`, exact `IEND` EOF) and decodes cleanly via
//! [`engine_assets::ImageAsset::from_png_bytes`], failing closed if fewer than
//! [`MIN_EXPECTED_DOWNSTREAM_PNGS`] (`1,186`) PNG files (or `PATINA_DOWNSTREAM_MIN_PNG_FILES`,
//! whichever is greater) are discovered.

#[cfg(not(target_arch = "wasm32"))]
use std::path::{Path, PathBuf};

#[cfg(not(target_arch = "wasm32"))]
const MIN_EXPECTED_DOWNSTREAM_PNGS: usize = 1_186;

fn build_valid_1x1_rgba_png() -> Vec<u8> {
    // Stored RFC 1950 zlib stream for 1 scanline `[filter=0, R=42, G=128, B=220, A=255]` (5 bytes):
    // CMF=0x78, FLG=0x01, BFINAL|BTYPE=0x01, LEN=5 (0x05, 0x00), NLEN=~5 (0xFA, 0xFF), payload (5 B), Adler-32.
    let raw_scanline: [u8; 5] = [0, 42, 128, 220, 255];
    let mut s1: u32 = 1;
    let mut s2: u32 = 0;
    for &b in &raw_scanline {
        s1 = (s1 + u32::from(b)) % 65_521;
        s2 = (s2 + s1) % 65_521;
    }
    let adler = (s2 << 16) | s1;

    let mut idat = Vec::with_capacity(2 + 5 + 5 + 4);
    idat.extend_from_slice(&[0x78, 0x01, 0x01, 0x05, 0x00, 0xFA, 0xFF]);
    idat.extend_from_slice(&raw_scanline);
    idat.extend_from_slice(&adler.to_be_bytes());

    let ihdr: [u8; 13] = [0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0];

    let mut out = Vec::with_capacity(8 + 25 + (12 + idat.len()) + 12);
    out.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    append_chunk(&mut out, b"IHDR", &ihdr);
    append_chunk(&mut out, b"IDAT", &idat);
    append_chunk(&mut out, b"IEND", &[]);
    out
}

fn append_chunk(out: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]) {
    let len = u32::try_from(payload.len()).expect("PNG chunk fits in u32");
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(tag);
    out.extend_from_slice(payload);
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in tag.iter().chain(payload.iter()) {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = if (crc & 1) != 0 { 0xEDB8_8320 } else { 0 };
            crc = (crc >> 1) ^ mask;
        }
    }
    out.extend_from_slice(&(!crc).to_be_bytes());
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CorpusSummary {
    png_files: usize,
    max_total_chunks: usize,
    max_ancillary_chunks: usize,
    total_rgba_bytes: u64,
}

#[cfg(not(target_arch = "wasm32"))]
fn collect_png_files_recursive(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = std::fs::read_dir(dir)
        .map_err(|e| format!("failed to read directory {}: {e}", dir.display()))?;
    let mut children: Vec<PathBuf> = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| format!("failed reading entry in {}: {e}", dir.display()))?;
        children.push(entry.path());
    }
    children.sort();

    for path in children {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        let meta = std::fs::symlink_metadata(&path)
            .map_err(|e| format!("failed to stat {}: {e}", path.display()))?;
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            if name == ".git" || name == "target" || name == "node_modules" {
                continue;
            }
            collect_png_files_recursive(&path, out)?;
        } else if meta.is_file()
            && path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
        {
            out.push(path);
        }
    }
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
fn validate_png_corpus_dir(root: &Path, min_png_files: usize) -> Result<CorpusSummary, String> {
    if !root.is_dir() {
        return Err(format!(
            "PNG corpus root {} does not exist or is not a directory",
            root.display()
        ));
    }
    let mut png_files = Vec::new();
    collect_png_files_recursive(root, &mut png_files)?;
    png_files.sort();

    if png_files.len() < min_png_files {
        return Err(format!(
            "PNG corpus under {} discovered only {} PNG files (minimum required: {min_png_files})",
            root.display(),
            png_files.len()
        ));
    }

    let mut max_total_chunks: usize = 0;
    let mut max_ancillary_chunks: usize = 0;
    let mut total_rgba_bytes: u64 = 0;

    for path in &png_files {
        let rel = path.strip_prefix(root).unwrap_or(path);
        let bytes = std::fs::read(path)
            .map_err(|e| format!("failed reading PNG {}: {e}", rel.display()))?;
        let framing = engine_assets::validate_png_chunk_framing(&bytes)
            .map_err(|e| format!("PNG framing rejected {}: {e}", rel.display()))?;
        let decoded = engine_assets::ImageAsset::from_png_bytes(&bytes)
            .map_err(|e| format!("ImageAsset::from_png_bytes rejected {}: {e}", rel.display()))?;
        if decoded.width != framing.width || decoded.height != framing.height {
            return Err(format!(
                "PNG dimension mismatch on {}: framing={}x{}, decoded={}x{}",
                rel.display(),
                framing.width,
                framing.height,
                decoded.width,
                decoded.height
            ));
        }
        let expected_len = (decoded.width as usize)
            .checked_mul(decoded.height as usize)
            .and_then(|px| px.checked_mul(4))
            .ok_or_else(|| format!("RGBA byte count overflow on {}", rel.display()))?;
        if decoded.rgba8.len() != expected_len {
            return Err(format!(
                "RGBA byte length mismatch on {}: got {}, expected {expected_len}",
                rel.display(),
                decoded.rgba8.len()
            ));
        }
        max_total_chunks = max_total_chunks.max(framing.total_chunks);
        max_ancillary_chunks = max_ancillary_chunks.max(framing.ancillary_chunks);
        total_rgba_bytes = total_rgba_bytes.saturating_add(decoded.rgba8.len() as u64);
    }

    Ok(CorpusSummary {
        png_files: png_files.len(),
        max_total_chunks,
        max_ancillary_chunks,
        total_rgba_bytes,
    })
}

#[test]
fn downstream_png_corpus_and_fail_closed_guard() {
    let valid_png = build_valid_1x1_rgba_png();
    let framing = engine_assets::validate_png_chunk_framing(&valid_png)
        .expect("synthetic 1x1 PNG must pass framing");
    assert_eq!((framing.width, framing.height), (1, 1));
    let img = engine_assets::ImageAsset::from_png_bytes(&valid_png)
        .expect("synthetic 1x1 PNG must decode");
    assert_eq!(img.rgba8, vec![42, 128, 220, 255]);

    #[cfg(not(target_arch = "wasm32"))]
    {
        // 1. Self-check fail-closed guards (missing root, `< 1000` count floor, `.git` skip, and
        //    `> 64 KiB` ancillary chunk rejection) on every `cargo test -p engine_assets` run.
        let scratch = std::env::temp_dir().join(format!(
            "patina_png_corpus_gate_selfcheck_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&scratch);
        assert!(
            validate_png_corpus_dir(&scratch, 1).is_err(),
            "missing corpus root must fail closed"
        );

        std::fs::create_dir_all(scratch.join("sprites")).expect("create scratch sprites dir");
        std::fs::create_dir_all(scratch.join(".git/objects")).expect("create scratch .git dir");
        std::fs::write(scratch.join("sprites/a.png"), &valid_png).expect("write a.png");
        std::fs::write(scratch.join("sprites/b.PNG"), &valid_png).expect("write b.PNG");
        // Corrupt file inside `.git` must be ignored:
        std::fs::write(scratch.join(".git/objects/corrupt.png"), b"not a png")
            .expect("write .git png");

        let too_few_err = validate_png_corpus_dir(&scratch, MIN_EXPECTED_DOWNSTREAM_PNGS)
            .expect_err("corpus below MIN_EXPECTED_DOWNSTREAM_PNGS must fail closed");
        assert!(
            too_few_err.contains("discovered only 2 PNG files (minimum required: 1186)"),
            "unexpected min-count error: {too_few_err}"
        );

        let small_ok =
            validate_png_corpus_dir(&scratch, 2).expect("2 valid PNGs must pass when floor=2");
        assert_eq!(small_ok.png_files, 2);
        assert_eq!(small_ok.max_ancillary_chunks, 0);

        // Splicing a 65 KiB ancillary `foOb` chunk into `c.png` must fail closed:
        let mut bad_png = Vec::from(&valid_png[..33]);
        append_chunk(
            &mut bad_png,
            b"foOb",
            &vec![0u8; engine_assets::MAX_PNG_ANCILLARY_CHUNK_BYTES + 1],
        );
        bad_png.extend_from_slice(&valid_png[33..]);
        std::fs::write(scratch.join("sprites/c.png"), &bad_png).expect("write c.png");
        let bad_err = validate_png_corpus_dir(&scratch, 2)
            .expect_err("oversized > 64 KiB ancillary chunk in corpus must fail closed");
        assert!(
            bad_err.contains("c.png"),
            "expected failing filename in error: {bad_err}"
        );
        let _ = std::fs::remove_dir_all(&scratch);

        // 2. Live downstream `*.png` corpus verification when `PATINA_DOWNSTREAM_PNG_ROOT` is set.
        if let Some(raw_root) = std::env::var_os("PATINA_DOWNSTREAM_PNG_ROOT") {
            let root_str = raw_root.to_string_lossy();
            assert!(
                !root_str.trim().is_empty(),
                "PATINA_DOWNSTREAM_PNG_ROOT is set to an empty string (fail-closed)"
            );
            let min_required: usize = match std::env::var("PATINA_DOWNSTREAM_MIN_PNG_FILES") {
                Ok(v) => {
                    let parsed: usize = v.parse().unwrap_or_else(|e| {
                        panic!("invalid PATINA_DOWNSTREAM_MIN_PNG_FILES={v:?}: {e}")
                    });
                    assert!(
                        parsed >= MIN_EXPECTED_DOWNSTREAM_PNGS,
                        "PATINA_DOWNSTREAM_MIN_PNG_FILES={parsed} must be >= {MIN_EXPECTED_DOWNSTREAM_PNGS}"
                    );
                    parsed
                }
                Err(_) => MIN_EXPECTED_DOWNSTREAM_PNGS,
            };
            let summary = validate_png_corpus_dir(Path::new(&raw_root), min_required)
                .unwrap_or_else(|e| panic!("DOWNSTREAM_PNG_CORPUS_FAILED: {e}"));
            assert!(
                summary.max_total_chunks <= 64,
                "expected max_total_chunks <= 64 across downstream PNG corpus, got {}",
                summary.max_total_chunks
            );
            assert_eq!(
                summary.max_ancillary_chunks, 0,
                "expected 0 ancillary chunks across downstream PNG corpus, got {}",
                summary.max_ancillary_chunks
            );
            println!(
                "DOWNSTREAM_PNG_CORPUS_PASS=1 PNG_FILES={} MAX_TOTAL_CHUNKS={} MAX_ANCILLARY_CHUNKS={} TOTAL_RGBA_BYTES={}",
                summary.png_files,
                summary.max_total_chunks,
                summary.max_ancillary_chunks,
                summary.total_rgba_bytes
            );
        } else {
            println!(
                "[downstream_png_corpus] SKIP: PATINA_DOWNSTREAM_PNG_ROOT unset; running local self-tests only"
            );
        }
    }
}
