//! Versioned per-game replication schema manifest and authorized packet inspector
//! (`#![forbid(unsafe_code)]`, pointer-width clean).
//!
//! Per Patina's networking security specification (§6.2–§6.3):
//! - Component and field wire IDs are derived deterministically from each game's canonical schema
//!   (and optional reproducible `build_seed`), never hard-coded universal opcodes across games.
//! - Release clients ship zero field/type names on the gameplay wire; authorized development tools
//!   and MCP load the matching `SchemaManifest` keyed by `schema_hash`.
//! - Inspecting a wire packet with a mismatched `schema_hash` **fails closed** rather than guessing.
#![forbid(unsafe_code)]

use crate::replication::{MoveInput2d, SnapshotDelta};
use crate::traits::NetError;
use engine_core::digest::sha256_hex;
use serde::{Deserialize, Serialize};

/// Format version for serialized [`SchemaManifest`] JSON artifacts.
pub const SCHEMA_MANIFEST_VERSION: u16 = 1;

/// One declared replicated field inside a component schema.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchemaFieldSpec {
    pub name: String,
    pub field_wire_id: u16,
    pub kind: String,
    pub bit_width: u16,
    pub range_summary: String,
    pub interest_class: String,
}

/// One declared replicated component with schema-derived `wire_id`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchemaComponentSpec {
    pub name: String,
    pub wire_id: u16,
    pub fields: Vec<SchemaFieldSpec>,
}

/// Versioned schema manifest stored with server builds/debug symbols for authorized tool/MCP decode.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchemaManifest {
    pub format_version: u16,
    pub game_id: String,
    pub build_seed: u64,
    pub schema_hash: u64,
    pub components: Vec<SchemaComponentSpec>,
}

fn fnv1a_u64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

impl SchemaManifest {
    /// Builds the default canonical 2D authoritative replication manifest for `game_id`, deriving
    /// deterministic per-game wire IDs (and optional reproducible permutation when `build_seed != 0`).
    #[must_use]
    pub fn default_2d_for_game(game_id: &str, build_seed: u64) -> Self {
        type RawFieldDef<'a> = (&'a str, &'a str, u16, &'a str, &'a str);
        type RawComponentDef<'a> = (&'a str, Vec<RawFieldDef<'a>>);
        let mut raw_components: Vec<RawComponentDef<'_>> = vec![
            (
                "engine.replicated_transform_2d",
                vec![
                    (
                        "pos_x_q64",
                        "i32_q64",
                        19,
                        "-2048..=2048 px (1/64)",
                        "visible",
                    ),
                    (
                        "pos_y_q64",
                        "i32_q64",
                        19,
                        "-2048..=2048 px (1/64)",
                        "visible",
                    ),
                    ("vel_x_q16", "i16_q16", 14, "-256..=256 px/tick", "visible"),
                    ("vel_y_q16", "i16_q16", 14, "-256..=256 px/tick", "visible"),
                ],
            ),
            (
                "engine.replicated_vitals",
                vec![
                    ("health", "u16", 10, "0..=1000", "visible"),
                    ("flags", "u16_bits", 16, "0..=65535", "visible"),
                ],
            ),
            (
                "engine.replicated_input_2d",
                vec![
                    ("tick", "u64", 64, "monotonic", "client_to_server"),
                    ("axis_x", "i8", 8, "-127..=127", "client_to_server"),
                    ("axis_y", "i8", 8, "-127..=127", "client_to_server"),
                    ("actions", "u8_bits", 8, "0..=255", "client_to_server"),
                ],
            ),
        ];

        // Derive reproducible per-game wire IDs and optional build-seed ordering.
        if build_seed != 0 {
            raw_components.sort_by_key(|(name, _)| {
                let mut key = Vec::with_capacity(game_id.len() + name.len() + 8);
                key.extend_from_slice(&build_seed.to_le_bytes());
                key.extend_from_slice(game_id.as_bytes());
                key.extend_from_slice(name.as_bytes());
                fnv1a_u64(&key)
            });
        }

        let mut components = Vec::with_capacity(raw_components.len());
        let mut canonical = Vec::with_capacity(512);
        canonical.extend_from_slice(&SCHEMA_MANIFEST_VERSION.to_le_bytes());
        canonical.extend_from_slice(game_id.as_bytes());
        canonical.push(0);
        canonical.extend_from_slice(&build_seed.to_le_bytes());

        for (c_idx, (cname, mut fspecs)) in raw_components.into_iter().enumerate() {
            if build_seed != 0 {
                fspecs.sort_by_key(|(fname, _, _, _, _)| {
                    let mut key = Vec::with_capacity(cname.len() + fname.len() + 8);
                    key.extend_from_slice(&build_seed.to_le_bytes());
                    key.extend_from_slice(cname.as_bytes());
                    key.extend_from_slice(fname.as_bytes());
                    fnv1a_u64(&key)
                });
            }
            let cid_seed = fnv1a_u64(format!("{game_id}:{build_seed}:{cname}:{c_idx}").as_bytes());
            let wire_id = 64u16.saturating_add((cid_seed as u16) % 1024);
            canonical.extend_from_slice(&wire_id.to_le_bytes());
            canonical.extend_from_slice(cname.as_bytes());
            canonical.push(0);

            let mut fields = Vec::with_capacity(fspecs.len());
            for (f_idx, (fname, kind, bits, range, interest)) in fspecs.into_iter().enumerate() {
                let fid_seed =
                    fnv1a_u64(format!("{game_id}:{build_seed}:{cname}:{fname}:{f_idx}").as_bytes());
                let field_wire_id = 1u16.saturating_add((fid_seed as u16) % 250);
                canonical.extend_from_slice(&field_wire_id.to_le_bytes());
                canonical.extend_from_slice(&bits.to_le_bytes());
                canonical.extend_from_slice(fname.as_bytes());
                canonical.push(0);
                fields.push(SchemaFieldSpec {
                    name: fname.to_owned(),
                    field_wire_id,
                    kind: kind.to_owned(),
                    bit_width: bits,
                    range_summary: range.to_owned(),
                    interest_class: interest.to_owned(),
                });
            }
            components.push(SchemaComponentSpec {
                name: cname.to_owned(),
                wire_id,
                fields,
            });
        }

        let digest_hex = sha256_hex(&canonical);
        let schema_hash = u64::from_str_radix(&digest_hex[..16], 16).unwrap_or(1);

        Self {
            format_version: SCHEMA_MANIFEST_VERSION,
            game_id: game_id.to_owned(),
            build_seed,
            schema_hash,
            components,
        }
    }
}

/// Structured decoded entity row produced for authorized Studio/MCP packet inspection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecodedEntityRow {
    pub entity_id: u32,
    pub pos_x_q64: i32,
    pub pos_y_q64: i32,
    pub health: u16,
    pub flags: u16,
    pub owner_player: Option<u64>,
}

/// Structured authorized packet inspection row with byte attribution.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecodedPacketRow {
    pub kind: String,
    pub schema_hash: u64,
    pub wire_bytes: u32,
    pub tick: u64,
    pub baseline_tick: Option<u64>,
    pub entities: Vec<DecodedEntityRow>,
    pub removed_ids: Vec<u32>,
    pub input_axis: Option<(i8, i8, u8)>,
}

/// Decodes a captured `SnapshotDelta` wire packet ONLY when `wire_schema_hash` matches
/// `manifest.schema_hash` (strict fail-closed policy per networking plan §6.3).
pub fn inspect_snapshot_packet(
    manifest: &SchemaManifest,
    wire_schema_hash: u64,
    bytes: &[u8],
) -> Result<DecodedPacketRow, NetError> {
    if wire_schema_hash != manifest.schema_hash {
        return Err(NetError::Rejected {
            code: "schema_manifest_mismatch",
            detail: format!(
                "Refusing to decode packet: wire schema_hash {wire_schema_hash:#018x} != manifest {:#018x}",
                manifest.schema_hash
            ),
        });
    }
    let snap = SnapshotDelta::decode(bytes)?;
    let entities = snap
        .upserts
        .iter()
        .map(|s| DecodedEntityRow {
            entity_id: s.id.0,
            pos_x_q64: s.pos_x_q64,
            pos_y_q64: s.pos_y_q64,
            health: s.health,
            flags: s.flags,
            owner_player: s.owner.map(|p| p.0),
        })
        .collect();
    let removed_ids = snap.removes.iter().map(|r| r.0).collect();
    Ok(DecodedPacketRow {
        kind: "snapshot_delta".into(),
        schema_hash: manifest.schema_hash,
        wire_bytes: u32::try_from(bytes.len()).unwrap_or(u32::MAX),
        tick: snap.tick,
        baseline_tick: Some(snap.baseline_tick),
        entities,
        removed_ids,
        input_axis: None,
    })
}

/// Decodes a captured `MoveInput2d` wire packet ONLY when `wire_schema_hash` matches
/// `manifest.schema_hash`.
pub fn inspect_input_packet(
    manifest: &SchemaManifest,
    wire_schema_hash: u64,
    bytes: &[u8],
) -> Result<DecodedPacketRow, NetError> {
    if wire_schema_hash != manifest.schema_hash {
        return Err(NetError::Rejected {
            code: "schema_manifest_mismatch",
            detail: format!(
                "Refusing to decode packet: wire schema_hash {wire_schema_hash:#018x} != manifest {:#018x}",
                manifest.schema_hash
            ),
        });
    }
    let inp = MoveInput2d::decode(bytes)?;
    Ok(DecodedPacketRow {
        kind: "move_input_2d".into(),
        schema_hash: manifest.schema_hash,
        wire_bytes: u32::try_from(bytes.len()).unwrap_or(u32::MAX),
        tick: inp.tick,
        baseline_tick: None,
        entities: Vec::new(),
        removed_ids: Vec::new(),
        input_axis: Some((inp.axis_x, inp.axis_y, inp.actions)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::replication::{InterestScope, ReplicatedId, ReplicatedState2d};
    use crate::traits::PlayerId;

    #[test]
    fn per_game_manifests_diversify_ids_and_refuse_mismatched_decode() {
        let game_a = SchemaManifest::default_2d_for_game("meadowbrook", 0);
        let game_b = SchemaManifest::default_2d_for_game("starfall_arena", 0);
        let game_a_rotated = SchemaManifest::default_2d_for_game("meadowbrook", 9001);

        assert_ne!(game_a.schema_hash, game_b.schema_hash);
        assert_ne!(game_a.schema_hash, game_a_rotated.schema_hash);
        assert_ne!(game_a.components[0].wire_id, game_b.components[0].wire_id);

        let delta = SnapshotDelta {
            tick: 7,
            baseline_tick: 0,
            last_processed_input_tick: 6,
            upserts: vec![ReplicatedState2d::from_pixels(
                ReplicatedId(1),
                [8.0, -4.0],
                [0.0, 0.0],
                100,
                0,
                Some(PlayerId(1)),
                InterestScope::SpatialPublic,
            )],
            removes: Vec::new(),
        };
        let wire = delta.encode().unwrap();

        let ok = inspect_snapshot_packet(&game_a, game_a.schema_hash, &wire).expect("match ok");
        assert_eq!(ok.entities.len(), 1);
        assert_eq!(ok.wire_bytes as usize, wire.len());

        // Mismatched manifest MUST fail closed rather than guessing!
        let err = inspect_snapshot_packet(&game_a, game_b.schema_hash, &wire);
        assert!(matches!(
            err,
            Err(NetError::Rejected {
                code: "schema_manifest_mismatch",
                ..
            })
        ));
    }
}
