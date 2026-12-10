//! Pure-Rust `#![forbid(unsafe_code)]` allow-listed `.zip` bundle exporter & privacy verifier
//! (`ADR-0011` R3 Fix 5, `Export Bundle (.zip)`).
//!
//! Only files named in [`ALLOWED_BUNDLE_FILENAMES`] can ever enter an exported `.zip`, and
//! `comment.json` + `starting_save_redacted.json` are schema/key validated before writing so
//! stray `.env`, Hub tokens, credentials, or arbitrary fields in the directory can never leak.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::debug_pins::bundle::{CommentJsonV1, sha256_hex};

/// Closed allow-list of relative filenames permitted inside an exported `S1` `.zip` bundle.
pub const ALLOWED_BUNDLE_FILENAMES: &[&str] = &[
    "comment.json",
    "frame_clean.png",
    "frame_annotated.png",
    "session_journal.jsonl",
    "starting_save_redacted.json",
    "clip_30s.mp4",
];

const FORBIDDEN_KEY_SUBSTRINGS: &[&str] = &[
    "token",
    "secret",
    "password",
    "passwd",
    "cookie",
    "credential",
    "bearer",
    "api_key",
    "apikey",
    "private_key",
    "auth",
    "session_key",
    "env",
];

/// Summary returned by [`export_bundle_zip`].
#[derive(Debug, Clone)]
pub struct ZipExportReceipt {
    /// Output `.zip` path on local disk.
    pub zip_path: PathBuf,
    /// Ordered list of allow-listed filenames packaged into the `.zip`.
    pub included_files: Vec<String>,
    /// Total byte length of the written `.zip` archive.
    pub zip_bytes: u64,
    /// SHA-256 hex digest of the `.zip` archive.
    pub sha256: String,
}

/// Packages an `S1` comment bundle (`comment_dir` plus `session_dir` for referenced
/// `session_journal.jsonl` / `starting_save_redacted.json` slices) into a standard PKZIP archive
/// at `out_zip_path`, strictly ignoring any non-allow-listed file and verifying SHA-256 digests.
pub fn export_bundle_zip(
    comment_dir: &Path,
    session_dir: Option<&Path>,
    out_zip_path: &Path,
) -> Result<ZipExportReceipt, String> {
    use std::io::Read;

    let comment_path = comment_dir.join("comment.json");
    if !comment_path.is_file() {
        return Err(format!(
            "required bundle artifact `comment.json` missing in {}",
            comment_dir.display()
        ));
    }
    let comment_bytes = std::fs::read(&comment_path).map_err(|e| {
        format!(
            "failed reading `comment.json` ({}): {e}",
            comment_path.display()
        )
    })?;
    // Round-trip through `CommentJsonV1` (`#[serde(deny_unknown_fields)]`) to guarantee zero
    // unapproved fields exist in the exported `comment.json`!
    let parsed_comment: CommentJsonV1 = serde_json::from_slice(&comment_bytes)
        .map_err(|e| format!("comment.json failed strict allow-list validation: {e}"))?;
    for art in &parsed_comment.artifacts {
        if !ALLOWED_BUNDLE_FILENAMES.contains(&art.filename.as_str()) {
            return Err(format!(
                "comment.json references non-allow-listed artifact `{}`",
                art.filename
            ));
        }
    }

    let mut entries: Vec<(&str, Vec<u8>)> = Vec::new();

    for &allowed in ALLOWED_BUNDLE_FILENAMES {
        if allowed == "comment.json" {
            entries.push((allowed, comment_bytes.clone()));
            continue;
        }

        if matches!(
            allowed,
            "session_journal.jsonl" | "starting_save_redacted.json"
        ) && parsed_comment
            .studio_scene
            .as_ref()
            .is_some_and(|s| s.replay_unavailable.is_some())
        {
            continue;
        }
        let expected_art = parsed_comment
            .artifacts
            .iter()
            .find(|a| a.filename == allowed);

        if allowed == "clip_30s.mp4" && expected_art.is_none() {
            continue;
        }
        let in_comment_dir = comment_dir.join(allowed);
        if allowed == "clip_30s.mp4" && !in_comment_dir.is_file() {
            return Err("Referenced clip_30s.mp4 missing from comment bundle".into());
        }
        let bytes = if in_comment_dir.is_file() {
            std::fs::read(&in_comment_dir).map_err(|e| {
                format!(
                    "failed reading `{allowed}` ({}): {e}",
                    in_comment_dir.display()
                )
            })?
        } else if let Some(src_path) = session_dir.map(|s| s.join(allowed)).filter(|p| p.is_file())
        {
            if let Some(art) = expected_art {
                // Stream strictly the exact `0..art.bytes` prefix recorded when the pin was saved!
                let file = std::fs::File::open(&src_path).map_err(|e| {
                    format!("failed opening `{allowed}` ({}): {e}", src_path.display())
                })?;
                let cap = usize::try_from(art.bytes)
                    .map_err(|_| format!("artifact `{allowed}` byte length overflow"))?;
                let mut slice_buf = Vec::with_capacity(cap);
                file.take(art.bytes)
                    .read_to_end(&mut slice_buf)
                    .map_err(|e| format!("failed reading `{allowed}` slice: {e}"))?;
                if slice_buf.len() as u64 != art.bytes {
                    return Err(format!(
                        "`{allowed}` truncated on disk: expected {} bytes, got {}",
                        art.bytes,
                        slice_buf.len()
                    ));
                }
                slice_buf
            } else {
                std::fs::read(&src_path).map_err(|e| {
                    format!("failed reading `{allowed}` ({}): {e}", src_path.display())
                })?
            }
        } else {
            if matches!(allowed, "frame_clean.png" | "frame_annotated.png") {
                return Err(format!(
                    "required bundle artifact `{allowed}` missing in {}",
                    comment_dir.display()
                ));
            }
            continue;
        };

        if let Some(art) = expected_art {
            if bytes.len() as u64 != art.bytes {
                return Err(format!(
                    "`{allowed}` byte length mismatch: expected {}, got {}",
                    art.bytes,
                    bytes.len()
                ));
            }
            let actual_sha = sha256_hex(&bytes);
            if actual_sha != art.sha256 {
                return Err(format!(
                    "`{allowed}` SHA-256 mismatch: expected {}, got {actual_sha}",
                    art.sha256
                ));
            }
        }

        if allowed == "starting_save_redacted.json" {
            let parsed: Value = serde_json::from_slice(&bytes)
                .map_err(|e| format!("starting_save_redacted.json is invalid JSON: {e}"))?;
            verify_no_forbidden_keys(&parsed)?;
        }

        entries.push((allowed, bytes));
    }

    let zip_data = encode_stored_zip(&entries)?;
    if let Some(parent) = out_zip_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| {
            format!(
                "failed creating export parent dir {}: {e}",
                parent.display()
            )
        })?;
    }
    let tmp_path = out_zip_path.with_extension("zip.part");
    std::fs::write(&tmp_path, &zip_data)
        .map_err(|e| format!("failed writing temp zip {}: {e}", tmp_path.display()))?;
    std::fs::rename(&tmp_path, out_zip_path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp_path);
        format!(
            "failed renaming {} -> {}: {e}",
            tmp_path.display(),
            out_zip_path.display()
        )
    })?;

    Ok(ZipExportReceipt {
        zip_path: out_zip_path.to_path_buf(),
        included_files: entries.iter().map(|(name, _)| (*name).to_owned()).collect(),
        zip_bytes: zip_data.len() as u64,
        sha256: sha256_hex(&zip_data),
    })
}

fn verify_no_forbidden_keys(val: &Value) -> Result<(), String> {
    match val {
        Value::Object(map) => {
            for (k, v) in map {
                let lower = k.to_ascii_lowercase();
                if FORBIDDEN_KEY_SUBSTRINGS
                    .iter()
                    .any(|sub| lower.contains(sub))
                {
                    return Err(format!(
                        "redacted save contains forbidden credential-like key `{k}`"
                    ));
                }
                verify_no_forbidden_keys(v)?;
            }
            Ok(())
        }
        Value::Array(items) => {
            for item in items {
                verify_no_forbidden_keys(item)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// Pure-Rust PKZIP (method 0 `STORED` + IEEE 802.3 CRC-32) encoder.
fn encode_stored_zip(entries: &[(&str, Vec<u8>)]) -> Result<Vec<u8>, String> {
    if entries.len() > usize::from(u16::MAX) {
        return Err("too many zip entries".to_owned());
    }
    let mut buf = Vec::new();
    let mut central_dir = Vec::new();

    for &(name, ref data) in entries {
        let name_bytes = name.as_bytes();
        let name_len =
            u16::try_from(name_bytes.len()).map_err(|_| "zip entry name too long".to_owned())?;
        let data_len =
            u32::try_from(data.len()).map_err(|_| "zip entry exceeds 4 GiB".to_owned())?;
        let local_offset =
            u32::try_from(buf.len()).map_err(|_| "zip archive exceeds 4 GiB".to_owned())?;
        let crc = crc32_ieee(data);

        // Local file header (`PK\x03\x04`, 30 bytes + filename)
        buf.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        buf.extend_from_slice(&20u16.to_le_bytes()); // version needed (2.0)
        buf.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 filename flag (bit 11)
        buf.extend_from_slice(&0u16.to_le_bytes()); // compression method 0 = STORED
        buf.extend_from_slice(&0u16.to_le_bytes()); // mod time
        buf.extend_from_slice(&0x5987u16.to_le_bytes()); // fixed DOS date
        buf.extend_from_slice(&crc.to_le_bytes());
        buf.extend_from_slice(&data_len.to_le_bytes()); // compressed size
        buf.extend_from_slice(&data_len.to_le_bytes()); // uncompressed size
        buf.extend_from_slice(&name_len.to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes()); // extra len
        buf.extend_from_slice(name_bytes);
        buf.extend_from_slice(data);

        // Central directory file header (`PK\x01\x02`, 46 bytes + filename)
        central_dir.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central_dir.extend_from_slice(&20u16.to_le_bytes()); // version made by
        central_dir.extend_from_slice(&20u16.to_le_bytes()); // version needed
        central_dir.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 flag
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // method 0 = STORED
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // mod time
        central_dir.extend_from_slice(&0x5987u16.to_le_bytes()); // mod date
        central_dir.extend_from_slice(&crc.to_le_bytes());
        central_dir.extend_from_slice(&data_len.to_le_bytes());
        central_dir.extend_from_slice(&data_len.to_le_bytes());
        central_dir.extend_from_slice(&name_len.to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // extra len
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // comment len
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // disk number start
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
        central_dir.extend_from_slice(&0u32.to_le_bytes()); // external attrs
        central_dir.extend_from_slice(&local_offset.to_le_bytes());
        central_dir.extend_from_slice(name_bytes);
    }

    let cd_offset =
        u32::try_from(buf.len()).map_err(|_| "central directory offset overflow".to_owned())?;
    let cd_size = u32::try_from(central_dir.len())
        .map_err(|_| "central directory size overflow".to_owned())?;
    let count = entries.len() as u16;

    buf.extend_from_slice(&central_dir);

    // End of central directory record (`PK\x05\x06`, 22 bytes)
    buf.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    buf.extend_from_slice(&0u16.to_le_bytes()); // disk number
    buf.extend_from_slice(&0u16.to_le_bytes()); // cd start disk
    buf.extend_from_slice(&count.to_le_bytes());
    buf.extend_from_slice(&count.to_le_bytes());
    buf.extend_from_slice(&cd_size.to_le_bytes());
    buf.extend_from_slice(&cd_offset.to_le_bytes());
    buf.extend_from_slice(&0u16.to_le_bytes()); // zip comment len

    Ok(buf)
}

/// Parses a stored PKZIP byte slice, verifying CRC-32 checksums and returning `(filename, bytes)`
/// for every entry (used by automated `.zip` privacy & integrity tests).
pub fn inspect_zip_entries(zip_bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    if zip_bytes.len() < 22 {
        return Err("zip too short for EOCD".to_owned());
    }
    let eocd_off = zip_bytes.len() - 22;
    let eocd_sig = u32::from_le_bytes(
        zip_bytes[eocd_off..eocd_off + 4]
            .try_into()
            .map_err(|_| "eocd slice")?,
    );
    if eocd_sig != 0x0605_4b50 {
        return Err("missing PKZIP EOCD signature".to_owned());
    }
    let total_entries =
        u16::from_le_bytes([zip_bytes[eocd_off + 10], zip_bytes[eocd_off + 11]]) as usize;
    let cd_offset = u32::from_le_bytes([
        zip_bytes[eocd_off + 16],
        zip_bytes[eocd_off + 17],
        zip_bytes[eocd_off + 18],
        zip_bytes[eocd_off + 19],
    ]) as usize;

    let mut out = Vec::with_capacity(total_entries);
    let mut pos = cd_offset;
    for _ in 0..total_entries {
        if pos + 46 > eocd_off {
            return Err("truncated central directory entry".to_owned());
        }
        let sig = u32::from_le_bytes([
            zip_bytes[pos],
            zip_bytes[pos + 1],
            zip_bytes[pos + 2],
            zip_bytes[pos + 3],
        ]);
        if sig != 0x0201_4b50 {
            return Err("invalid central directory signature".to_owned());
        }
        let method = u16::from_le_bytes([zip_bytes[pos + 10], zip_bytes[pos + 11]]);
        if method != 0 {
            return Err(format!("unexpected compression method {method}"));
        }
        let expected_crc = u32::from_le_bytes([
            zip_bytes[pos + 16],
            zip_bytes[pos + 17],
            zip_bytes[pos + 18],
            zip_bytes[pos + 19],
        ]);
        let size = u32::from_le_bytes([
            zip_bytes[pos + 20],
            zip_bytes[pos + 21],
            zip_bytes[pos + 22],
            zip_bytes[pos + 23],
        ]) as usize;
        let name_len = u16::from_le_bytes([zip_bytes[pos + 28], zip_bytes[pos + 29]]) as usize;
        let extra_len = u16::from_le_bytes([zip_bytes[pos + 30], zip_bytes[pos + 31]]) as usize;
        let comment_len = u16::from_le_bytes([zip_bytes[pos + 32], zip_bytes[pos + 33]]) as usize;
        let local_off = u32::from_le_bytes([
            zip_bytes[pos + 42],
            zip_bytes[pos + 43],
            zip_bytes[pos + 44],
            zip_bytes[pos + 45],
        ]) as usize;

        let name = std::str::from_utf8(&zip_bytes[pos + 46..pos + 46 + name_len])
            .map_err(|e| format!("non-utf8 zip entry name: {e}"))?
            .to_owned();
        pos += 46 + name_len + extra_len + comment_len;

        if local_off + 30 > cd_offset {
            return Err("local header out of bounds".to_owned());
        }
        let local_sig = u32::from_le_bytes([
            zip_bytes[local_off],
            zip_bytes[local_off + 1],
            zip_bytes[local_off + 2],
            zip_bytes[local_off + 3],
        ]);
        if local_sig != 0x0403_4b50 {
            return Err("invalid local file header signature".to_owned());
        }
        let lname_len =
            u16::from_le_bytes([zip_bytes[local_off + 26], zip_bytes[local_off + 27]]) as usize;
        let lextra_len =
            u16::from_le_bytes([zip_bytes[local_off + 28], zip_bytes[local_off + 29]]) as usize;
        let data_start = local_off + 30 + lname_len + lextra_len;
        let data_end = data_start + size;
        if data_end > cd_offset {
            return Err("entry payload out of bounds".to_owned());
        }
        let payload = zip_bytes[data_start..data_end].to_vec();
        let actual_crc = crc32_ieee(&payload);
        if actual_crc != expected_crc {
            return Err(format!(
                "CRC-32 mismatch for `{name}`: expected {expected_crc:#010x}, got {actual_crc:#010x}"
            ));
        }
        out.push((name, payload));
    }
    Ok(out)
}

fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}
