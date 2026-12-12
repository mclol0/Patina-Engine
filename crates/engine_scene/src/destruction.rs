//! The optional `engine.destructible` component and the destruction checks Studio and MCP
//! share.
//!
//! Marking an entity destructible ("Make Destructible") adds the reflected component: a preset,
//! a default material, and the project-relative cooked structure (`*.structure.json`, an
//! [`engine_destruction::StructureDef`]). Generic reflected editing covers it everywhere,
//! with validation, dry run and undo. Studio's inspector and MCP `destruction_validate` and
//! `destruction_report` all call [`inspect`], so they report the same findings for the same
//! scene. Nothing here runs unless a scene has a destructible entity.
use crate::{
    ComponentDescriptor, ComponentRegistry, FieldKind, FieldSpec, PrefabRegistry, SceneDocument,
    SceneEntityId,
};
use engine_destruction::{
    BondLoad, Budgets, Issue, MaterialPreset, PieceId, Preset, Role, Structure, StructureDef,
    StructureId,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;

/// The component's stable ID.
pub const COMPONENT: &str = "engine.destructible";
/// File name suffix of a cooked structure.
pub const STRUCTURE_SUFFIX: &str = ".structure.json";
/// Largest cooked structure file read, in bytes. A policy limit: the most pieces and bonds a
/// structure may hold fit in well under this.
pub const MAX_STRUCTURE_BYTES: u64 = 64 << 20;
/// Most weak points a report lists, worst first.
pub const MAX_WEAK_POINTS: u32 = 8;

const PRESETS: &[&str] = &[
    "cosmetic",
    "cover",
    "structural",
    "full_collapse",
    "multiplayer_safe",
    "custom",
];
const MATERIALS: &[&str] = &["concrete", "brick", "rock", "wood", "metal", "glass"];

/// The component's data, attached to the entity in a running world.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Destructible {
    #[serde(default = "default_preset")]
    pub preset: Preset,
    /// Material for pieces cooked from this entity that do not name their own.
    #[serde(default = "default_material")]
    pub material: MaterialPreset,
    /// Project-relative cooked structure, or empty before it is cooked.
    #[serde(default)]
    pub structure: String,
}
fn default_preset() -> Preset {
    Preset::Structural
}
fn default_material() -> MaterialPreset {
    MaterialPreset::Concrete
}

static FIELDS: &[FieldSpec] = &[
    FieldSpec {
        name: "preset",
        label: "Preset",
        tooltip: "How much destruction: cosmetic cracks, cover that breaks, structural collapse (supports carry load), full collapse, multiplayer safe (server-authoritative, capped bodies), or custom.",
        category: "Destruction",
        default_value: || json!("structural"),
        step: None,
        hidden: false,
        kind: FieldKind::Enum(PRESETS),
    },
    FieldSpec {
        name: "material",
        label: "Material",
        tooltip: "Destruction material for pieces that do not name their own: concrete, brick, rock, wood, metal or glass.",
        category: "Destruction",
        default_value: || json!("concrete"),
        step: None,
        hidden: false,
        kind: FieldKind::Enum(MATERIALS),
    },
    FieldSpec {
        name: "structure",
        label: "Cooked structure",
        tooltip: "Project-relative *.structure.json with the destructible's pieces, bonds and anchors; empty until it is cooked.",
        category: "Destruction",
        default_value: || json!(""),
        step: None,
        hidden: false,
        kind: FieldKind::Asset {
            kind: "destruction_structure",
        },
    },
];

/// The reflected `engine.destructible` descriptor.
#[must_use]
pub fn descriptor() -> ComponentDescriptor {
    ComponentDescriptor {
        stable_id: COMPONENT,
        display_name: "Destructible",
        category: "Destruction",
        fields: FIELDS,
        default_json: || json!({"preset":"structural","material":"concrete","structure":""}),
        serialize_entity: |w, e| serde_json::to_value(&*w.get::<&Destructible>(e).ok()?).ok(),
        apply_to_entity: |w, e, v| {
            let d: Destructible = serde_json::from_value(v.clone()).map_err(|e| e.to_string())?;
            w.insert_one(e, d).map_err(|e| e.to_string())
        },
    }
}

/// How serious a finding is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// The structure cannot be used as authored.
    Error,
    /// It can be used, but something is missing or unusual.
    Warning,
}

/// One structured finding about a destructible entity.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Finding {
    pub severity: Severity,
    /// Stable code, `destruction.*`.
    pub code: &'static str,
    /// The entity, as a canonical decimal string.
    pub entity: String,
    /// Where: the component field (`scene/entities/<id>/components/engine.destructible/<field>`)
    /// or a value in the cooked structure (`<structure path>#bonds[3].area_m2`).
    pub path: String,
    pub expected: String,
    pub got: String,
    pub hint: String,
}

/// A destructible entity's settings, findings and, when its structure loads, its analysis.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StructureReport {
    pub entity: String,
    pub preset: Preset,
    pub material: MaterialPreset,
    pub structure: String,
    pub findings: Vec<Finding>,
    /// Present when the cooked structure loaded and passed its data checks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub analysis: Option<Summary>,
}

/// What the support-and-stress graph says about a loaded structure, at rest.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Summary {
    /// [`StructureDef::content_hash`], 16 hex digits.
    pub cooked_hash: String,
    pub pieces: u32,
    pub anchors: u32,
    pub bonds: u32,
    pub mass_kg: f64,
    /// Pieces nothing holds up.
    pub unsupported: Vec<PieceId>,
    /// Unsupported pieces grouped as they would come loose, one body each.
    pub islands: Vec<Vec<PieceId>>,
    /// Bonds over capacity at rest.
    pub overloaded: u32,
    /// The most loaded bonds, worst first, at most [`MAX_WEAK_POINTS`].
    pub weak_points: Vec<BondLoad>,
    /// Analysis work units for one full analysis.
    pub analysis_units: u64,
    /// Ticks one full analysis takes at the desktop budget.
    pub analysis_ticks: u64,
    /// The preset's budgets on desktop and WebGPU.
    pub budgets_2d: Budgets,
    pub budgets_3d: Budgets,
    /// The same on WebGL2 and weak devices.
    pub budgets_2d_weak: Budgets,
    pub budgets_3d_weak: Budgets,
}

/// Why [`inspect`] could not run for the entity asked about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LookupError {
    /// `unknown_entity`, `not_destructible` or `scene_error`.
    pub code: &'static str,
    pub message: String,
    pub path: String,
    pub hint: String,
}

fn component_path(id: u64, field: &str) -> String {
    format!("scene/entities/{id}/components/{COMPONENT}/{field}")
}

/// Check every destructible entity in `doc`, or only `entity`, lowest ID first. Cooked
/// structures are read from `root`; without a project there is nothing to read.
pub fn inspect(
    root: Option<&Path>,
    doc: &SceneDocument,
    registry: &ComponentRegistry,
    prefabs: &PrefabRegistry,
    entity: Option<SceneEntityId>,
) -> Result<Vec<StructureReport>, LookupError> {
    if let Some(id) = entity
        && !doc.entities.contains_key(&id)
    {
        return Err(LookupError {
            code: "unknown_entity",
            message: format!("Scene entity {} does not exist", id.0),
            path: format!("scene/entities/{}", id.0),
            hint: "Read the entities in scene_summary.".into(),
        });
    }
    let mut out = Vec::new();
    for record in doc.entities.values() {
        if entity.is_some_and(|id| id != record.id) {
            continue;
        }
        let components = record
            .resolve_components(registry, prefabs)
            .map_err(|e| LookupError {
                code: "scene_error",
                message: e.to_string(),
                path: format!("scene/entities/{}", record.id.0),
                hint: "Fix the entity's prefab so its components resolve.".into(),
            })?;
        let Some(value) = components.get(COMPONENT) else {
            if entity.is_some() {
                return Err(LookupError {
                    code: "not_destructible",
                    message: format!("Scene entity {} has no {COMPONENT}", record.id.0),
                    path: format!("scene/entities/{}/components", record.id.0),
                    hint: "Make it destructible: add engine.destructible with component.set."
                        .into(),
                });
            }
            continue;
        };
        out.push(check(root, record.id.0, value));
    }
    Ok(out)
}

fn check(root: Option<&Path>, id: u64, value: &Value) -> StructureReport {
    let entity = id.to_string();
    let finding = |severity, code, path: String, expected: &str, got: String, hint: &str| Finding {
        severity,
        code,
        entity: entity.clone(),
        path,
        expected: expected.into(),
        got,
        hint: hint.into(),
    };
    let settings = match serde_json::from_value::<Destructible>(value.clone()) {
        Ok(s) => s,
        Err(e) => {
            return StructureReport {
                entity: entity.clone(),
                preset: default_preset(),
                material: default_material(),
                structure: String::new(),
                findings: vec![finding(
                    Severity::Error,
                    "destruction.component_invalid",
                    format!("scene/entities/{id}/components/{COMPONENT}"),
                    "preset, material and structure fields",
                    e.to_string(),
                    "Fix the component in the inspector or with component.set.",
                )],
                analysis: None,
            };
        }
    };
    let mut report = StructureReport {
        entity: entity.clone(),
        preset: settings.preset,
        material: settings.material,
        structure: settings.structure.clone(),
        findings: Vec::new(),
        analysis: None,
    };
    let rel = settings.structure.as_str();
    if rel.is_empty() {
        report.findings.push(finding(
            Severity::Warning,
            "destruction.not_cooked",
            component_path(id, "structure"),
            "a cooked *.structure.json",
            "none".into(),
            "Cook the structure, or point structure at a cooked *.structure.json in the project.",
        ));
        return report;
    }
    let def = match load(root, rel) {
        Ok(def) => def,
        Err((code, expected, got, hint)) => {
            report.findings.push(finding(
                Severity::Error,
                code,
                component_path(id, "structure"),
                expected,
                got,
                hint,
            ));
            return report;
        }
    };
    // The structure is named by its owning entity, whatever ID the file was cooked with.
    let def = StructureDef {
        id: StructureId(id),
        ..def
    };
    let structural = settings.preset.structural();
    let checked = def.check();
    let data_ok = checked.is_empty();
    let issues = if structural && data_ok {
        def.validate()
    } else {
        checked
    };
    let from_issue = |i: Issue| Finding {
        severity: Severity::Error,
        code: i.code,
        entity: entity.clone(),
        path: format!("{rel}#{}", i.path),
        expected: i.expected,
        got: i.got,
        hint: i.hint,
    };
    report.findings.extend(issues.into_iter().map(from_issue));
    if !data_ok {
        return report;
    }
    let Ok(structure) = Structure::new(&def) else {
        return report;
    };
    let analysis = structure.analyze();
    let mut weak: Vec<BondLoad> = analysis.loads.clone();
    weak.sort_by(|a, b| {
        b.utilisation
            .total_cmp(&a.utilisation)
            .then(a.bond.cmp(&b.bond))
    });
    weak.truncate(usize::try_from(MAX_WEAK_POINTS).unwrap_or(usize::MAX));
    let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    let units = u64::from(
        settings
            .preset
            .budgets_3d(false)
            .analysis_units_per_tick
            .max(1),
    );
    report.analysis = Some(Summary {
        cooked_hash: format!("{:016x}", structure.cooked_hash()),
        pieces: count(def.pieces.len()),
        anchors: count(def.pieces.iter().filter(|p| p.role == Role::Anchor).count()),
        bonds: count(def.bonds.len()),
        mass_kg: def.pieces.iter().map(|p| p.mass_kg).sum(),
        overloaded: count(analysis.overloaded().count()),
        unsupported: analysis.unsupported.clone(),
        islands: analysis.islands.clone(),
        weak_points: weak,
        analysis_units: analysis.work,
        analysis_ticks: if structural {
            analysis.work.div_ceil(units)
        } else {
            0
        },
        budgets_2d: settings.preset.budgets_2d(false),
        budgets_3d: settings.preset.budgets_3d(false),
        budgets_2d_weak: settings.preset.budgets_2d(true),
        budgets_3d_weak: settings.preset.budgets_3d(true),
    });
    report
}

type LoadError = (&'static str, &'static str, String, &'static str);

/// Read and parse a cooked structure inside the project, bounded.
fn load(root: Option<&Path>, rel: &str) -> Result<StructureDef, LoadError> {
    if !rel.ends_with(STRUCTURE_SUFFIX) {
        return Err((
            "destruction.structure_path",
            "a project-relative *.structure.json",
            rel.to_owned(),
            "Point structure at a cooked *.structure.json file.",
        ));
    }
    let Some(root) = root else {
        return Err((
            "destruction.no_project",
            "an open project folder",
            "none".into(),
            "Open the scene's project folder to read its cooked structures.",
        ));
    };
    let path = crate::project_path::confined_join(root, rel).map_err(|e| {
        (
            "destruction.structure_path",
            "a project-relative path inside the project",
            e,
            "Point structure at a file inside the project.",
        )
    })?;
    let bytes = read_bounded(&path).map_err(|(code, got)| {
        let (expected, hint) = if code == "destruction.structure_too_large" {
            (
                "a file within the cooked structure limit",
                "Split the structure into several destructibles.",
            )
        } else {
            (
                "a readable cooked structure file",
                "Cook the structure, or fix the path.",
            )
        };
        (code, expected, got, hint)
    })?;
    serde_json::from_slice(&bytes).map_err(|e| {
        (
            "destruction.structure_invalid",
            "a cooked structure (gravity, materials, pieces, bonds)",
            e.to_string(),
            "Recook the structure; the file is not a valid cooked structure.",
        )
    })
}

#[cfg(not(target_family = "wasm"))]
fn read_bounded(path: &Path) -> Result<Vec<u8>, (&'static str, String)> {
    use std::io::Read;
    let missing = |e: std::io::Error| ("destruction.structure_missing", e.to_string());
    let file = std::fs::File::open(path).map_err(missing)?;
    let meta = file.metadata().map_err(missing)?;
    if !meta.is_file() {
        return Err(("destruction.structure_missing", "not a file".into()));
    }
    let len = meta.len();
    if len > MAX_STRUCTURE_BYTES {
        return Err((
            "destruction.structure_too_large",
            format!("{len} bytes, over {MAX_STRUCTURE_BYTES}"),
        ));
    }
    let mut bytes = Vec::new();
    file.take(MAX_STRUCTURE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(missing)?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_STRUCTURE_BYTES {
        return Err((
            "destruction.structure_too_large",
            format!("more than {MAX_STRUCTURE_BYTES} bytes"),
        ));
    }
    Ok(bytes)
}

#[cfg(target_family = "wasm")]
fn read_bounded(_: &Path) -> Result<Vec<u8>, (&'static str, String)> {
    Err((
        "destruction.structure_missing",
        "no project files in the browser".into(),
    ))
}
