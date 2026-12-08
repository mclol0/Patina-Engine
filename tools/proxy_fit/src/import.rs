//! `import-r2`: the L0 reviewed proxy table (`proxies_reference.json` r2) to sidecar v1, field
//! by field (L2a addendum §2.3):
//!
//! - **kept** fields round-trip to the same JSON value (checked here; `image` is rewritten to the
//!   art-root path and pinned by `image_sha256`);
//! - **derived** fields are recomputed and must equal r2: `pivot_px` (the pivot rule on the
//!   decoded, cropped image), `contact` (the casting ground parts' X extent) and
//!   `screenfit_pass` (the screen-fit report's `pass`, with `--screenfit`);
//! - **dropped** fields: top-level `version` (becomes 1 plus `source`), `conventions` and
//!   `scene_map`; object `scene_ref`, `group`, `contact`, `screenfit_pass`; light `color`,
//!   `intensity`, `radius`, `bands` (each asserted equal to the preset of its kind) and `preset`.
//!
//! `art_rows` and `attachment_exception` are not in r2: they come from the screen-fit report
//! (`iv_building_rows.rows.<k>.{art, how}`, `attachment.exception`) or a rows file.

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::sha256;
use crate::sidecar::{
    ArtRow, ArtRows, Class, LightAnchor, MAX_PARTS, Object, PartDesc, PresetTable, Sidecar,
    SourceRef, UNITS,
};
use crate::sprite::Sprite;

/// r2 top-level keys.
pub const R2_TOP_FIELDS: [&str; 5] = ["units", "version", "conventions", "scene_map", "objects"];
/// r2 object keys kept in v1 (`image` rewritten).
pub const R2_KEPT_FIELDS: [&str; 21] = [
    "image",
    "crop_to_bbox",
    "kit_name",
    "pivot_px",
    "class",
    "fit",
    "reviewed",
    "casts",
    "receiver",
    "wrap",
    "normal_strength",
    "alpha_cutoff",
    "texel_scale",
    "proxy",
    "emissive_rects",
    "emissive_strength",
    "emissive_tint",
    "lights",
    "proposed_lights",
    "receiver_mask",
    "notes",
];
/// r2 object keys dropped in v1.
pub const R2_DROPPED_FIELDS: [&str; 4] = ["scene_ref", "group", "contact", "screenfit_pass"];
/// r2 light keys kept in v1.
pub const R2_LIGHT_KEPT: [&str; 4] = ["kind", "pos", "glow", "note"];
/// r2 light keys dropped in v1 (the first four after asserting them against the preset).
pub const R2_LIGHT_DROPPED: [&str; 5] = ["color", "intensity", "radius", "bands", "preset"];

/// Why an import failed: `code` 2 for bad input, 1 for a failed assertion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportError {
    pub code: u8,
    pub message: String,
}

impl ImportError {
    fn input(m: impl Into<String>) -> Self {
        Self {
            code: 2,
            message: m.into(),
        }
    }

    fn check(m: impl Into<String>) -> Self {
        Self {
            code: 1,
            message: m.into(),
        }
    }
}

impl fmt::Display for ImportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ImportError {}

/// One `kit_index.json` entry (game data; extra keys are ignored).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct KitEntry {
    pub file: String,
    pub sha256: String,
}

/// `kit_index.json`: `{"objects": {kit_name: {file, sha256, ...}}, ...}`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct KitIndex {
    pub objects: BTreeMap<String, KitEntry>,
}

impl KitIndex {
    pub fn parse(text: &str) -> Result<Self, ImportError> {
        serde_json::from_str(text).map_err(|e| ImportError::input(format!("kit index: {e}")))
    }
}

/// `--extra name=path:sha256`: an image for an object without a kit entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Extra {
    pub name: String,
    pub path: String,
    pub sha256: String,
}

impl FromStr for Extra {
    type Err = ImportError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let bad = || ImportError::input(format!("--extra {s:?}: want name=path:sha256"));
        let (name, rest) = s.split_once('=').ok_or_else(bad)?;
        let (path, sha) = rest.rsplit_once(':').ok_or_else(bad)?;
        if name.is_empty()
            || path.is_empty()
            || sha.len() != 64
            || !sha.bytes().all(|c| c.is_ascii_hexdigit())
        {
            return Err(bad());
        }
        Ok(Self {
            name: name.into(),
            path: path.into(),
            sha256: sha.to_ascii_lowercase(),
        })
    }
}

/// One entry of a `--rows` file.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RowsEntry {
    pub art_rows: ArtRows,
    #[serde(default)]
    pub attachment_exception: Option<String>,
}

/// Parses a `--rows` file: `{name: {art_rows, attachment_exception?}}`.
pub fn parse_rows(text: &str) -> Result<BTreeMap<String, RowsEntry>, ImportError> {
    serde_json::from_str(text).map_err(|e| ImportError::input(format!("rows: {e}")))
}

/// Where `art_rows` and `attachment_exception` come from.
#[derive(Debug, Clone, Copy)]
pub enum RowsSource<'a> {
    /// An L0-shaped screen-fit report (also checks `screenfit_pass`).
    Screenfit(&'a Value),
    /// A rows file.
    Rows(&'a BTreeMap<String, RowsEntry>),
}

/// Everything `import_r2` reads. `read_image` returns the bytes of an image path (relative to
/// the art root).
pub struct ImportInputs<'a> {
    pub r2: &'a str,
    /// The r2 file name recorded in `source`.
    pub r2_file: &'a str,
    pub kit: &'a KitIndex,
    pub extras: &'a [Extra],
    pub presets: &'a PresetTable,
    pub rows: RowsSource<'a>,
    pub read_image: &'a dyn Fn(&str) -> Result<Vec<u8>, String>,
}

fn obj<'v>(v: &'v Value, what: &str) -> Result<&'v Map<String, Value>, ImportError> {
    v.as_object()
        .ok_or_else(|| ImportError::input(format!("{what}: not a JSON object")))
}

fn take<T: serde::de::DeserializeOwned>(v: &Value, what: &str) -> Result<T, ImportError> {
    serde_json::from_value(v.clone()).map_err(|e| ImportError::input(format!("{what}: {e}")))
}

/// JSON equality with numbers compared as `f64` (r2's integers equal v1's floats).
pub fn json_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| json_eq(p, q))
        }
        (Value::Object(x), Value::Object(y)) => {
            let keys: std::collections::BTreeSet<&String> = x
                .iter()
                .chain(y.iter())
                .filter(|(_, v)| !v.is_null())
                .map(|(k, _)| k)
                .collect();
            keys.into_iter().all(|k| {
                json_eq(
                    x.get(k).unwrap_or(&Value::Null),
                    y.get(k).unwrap_or(&Value::Null),
                )
            })
        }
        _ => a == b,
    }
}

/// The value r2 / v1 means by an absent object key.
fn object_default(k: &str) -> Value {
    match k {
        "crop_to_bbox" => Value::Bool(false),
        "casts" => Value::Bool(true),
        "receiver" => Value::from("proxy"),
        "wrap" => Value::from(0.5),
        "normal_strength" => Value::from(0.0),
        "texel_scale" | "emissive_strength" => Value::from(1.0),
        "emissive_rects" | "proposed_lights" | "notes" | "lights" | "proxy" => Value::Array(vec![]),
        _ => Value::Null,
    }
}

/// The value an absent part key means.
fn part_default(ty: &str, k: &str) -> Value {
    match k {
        "carve" => Value::Bool(ty == "slab" || ty == "silhouette"),
        "casts" => Value::Bool(true),
        "axis" => Value::from("y"),
        _ => Value::Null,
    }
}

fn get_or(m: &Map<String, Value>, k: &str, d: Value) -> Value {
    m.get(k).cloned().unwrap_or(d)
}

/// Checks that every kept r2 field equals its v1 value (defaults applied on both sides).
fn check_lossless(name: &str, r2: &Map<String, Value>, v1: &Value) -> Result<(), String> {
    let v1 = v1.as_object().ok_or("v1 object is not a JSON object")?;
    for k in R2_KEPT_FIELDS {
        match k {
            "image" => continue,
            "proxy" => {
                let a = get_or(r2, k, Value::Array(vec![]));
                let b = get_or(v1, k, Value::Array(vec![]));
                let (a, b) = (
                    a.as_array().cloned().unwrap_or_default(),
                    b.as_array().cloned().unwrap_or_default(),
                );
                if a.len() != b.len() {
                    return Err(format!(
                        "{name}: proxy has {} parts, v1 {}",
                        a.len(),
                        b.len()
                    ));
                }
                for (i, (p, q)) in a.iter().zip(&b).enumerate() {
                    let (p, q) = (
                        obj(p, "part").map_err(|e| e.message)?,
                        obj(q, "part").map_err(|e| e.message)?,
                    );
                    let ty = p.get("type").and_then(Value::as_str).unwrap_or("");
                    let want_ty = if ty == "slab" { "silhouette" } else { ty };
                    if q.get("type").and_then(Value::as_str) != Some(want_ty) {
                        return Err(format!("{name}: part {i} type"));
                    }
                    for key in p.keys().chain(q.keys()) {
                        if key == "type" {
                            continue;
                        }
                        let x = get_or(p, key, part_default(ty, key));
                        let y = get_or(q, key, part_default(want_ty, key));
                        if !json_eq(&x, &y) {
                            return Err(format!("{name}: part {i} field {key}: {x} vs {y}"));
                        }
                    }
                }
            }
            "lights" => {
                let a = get_or(r2, k, Value::Array(vec![]));
                let b = get_or(v1, k, Value::Array(vec![]));
                let (a, b) = (
                    a.as_array().cloned().unwrap_or_default(),
                    b.as_array().cloned().unwrap_or_default(),
                );
                if a.len() != b.len() {
                    return Err(format!("{name}: {} lights, v1 {}", a.len(), b.len()));
                }
                for (i, (p, q)) in a.iter().zip(&b).enumerate() {
                    for key in R2_LIGHT_KEPT {
                        let d = if key == "glow" {
                            Value::Bool(false)
                        } else {
                            Value::Null
                        };
                        let x = p.get(key).cloned().unwrap_or(d.clone());
                        let y = q.get(key).cloned().unwrap_or(d);
                        if !json_eq(&x, &y) {
                            return Err(format!("{name}: light {i} field {key}: {x} vs {y}"));
                        }
                    }
                }
            }
            _ => {
                let x = get_or(r2, k, object_default(k));
                let y = get_or(v1, k, object_default(k));
                if !json_eq(&x, &y) {
                    return Err(format!("{name}: field {k}: r2 {x} vs v1 {y}"));
                }
            }
        }
    }
    Ok(())
}

/// Rows, exception and `pass` of one object of a screen-fit report.
type ReportRows = (Option<ArtRows>, Option<String>, Option<bool>);

fn rows_from_report(name: &str, rep: &Value) -> Result<ReportRows, ImportError> {
    let o = rep
        .get("objects")
        .and_then(|v| v.get(name))
        .ok_or_else(|| ImportError::input(format!("{name}: not in the screen-fit report")))?;
    let pass = o.get("pass").and_then(Value::as_bool);
    let exception = o
        .get("attachment")
        .and_then(|a| a.get("exception"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let rows = match o.get("iv_building_rows").and_then(|v| v.get("rows")) {
        None => None,
        Some(r) => {
            let row = |k: &str| -> Result<ArtRow, ImportError> {
                let e = r
                    .get(k)
                    .ok_or_else(|| ImportError::input(format!("{name}: report rows lack {k}")))?;
                let art = e
                    .get("art")
                    .and_then(Value::as_i64)
                    .ok_or_else(|| ImportError::input(format!("{name}: rows.{k}.art")))?;
                Ok(ArtRow {
                    row: art as i32,
                    how: e
                        .get("how")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                })
            };
            Some(ArtRows {
                wall_base: row("wall_base")?,
                eave: row("eave")?,
                apex: row("apex")?,
                back_ridge: row("back_ridge")?,
            })
        }
    };
    Ok((rows, exception, pass))
}

/// Imports an r2 table (see the module docs). Input errors return at once; assertion failures
/// are collected and returned together (code 1).
pub fn import_r2(inp: &ImportInputs<'_>) -> Result<Sidecar, ImportError> {
    let root: Value =
        serde_json::from_str(inp.r2).map_err(|e| ImportError::input(format!("r2: {e}")))?;
    let top = obj(&root, "r2")?;
    for k in top.keys() {
        if !R2_TOP_FIELDS.contains(&k.as_str()) {
            return Err(ImportError::input(format!(
                "r2: unknown top-level field {k:?}"
            )));
        }
    }
    if top.get("units").and_then(Value::as_str) != Some(UNITS) {
        return Err(ImportError::input(format!("r2: units must be {UNITS:?}")));
    }
    let objects = obj(
        top.get("objects")
            .ok_or_else(|| ImportError::input("r2: no objects"))?,
        "r2 objects",
    )?;
    let mut fails: Vec<String> = Vec::new();
    let mut out = BTreeMap::new();
    for (name, ov) in objects {
        let o = obj(ov, name)?;
        for k in o.keys() {
            if !R2_KEPT_FIELDS.contains(&k.as_str()) && !R2_DROPPED_FIELDS.contains(&k.as_str()) {
                return Err(ImportError::input(format!(
                    "{name}: unknown r2 field {k:?}"
                )));
            }
        }
        // the image: an --extra for this object, else its kit entry; digest fail-closed
        let kit_name = match o.get("kit_name") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(s.clone()),
            Some(v) => return Err(ImportError::input(format!("{name}: kit_name {v}"))),
        };
        let (path, sha) = if let Some(x) = inp.extras.iter().find(|x| x.name == *name) {
            (x.path.clone(), x.sha256.clone())
        } else {
            let k = kit_name
                .as_ref()
                .ok_or_else(|| ImportError::input(format!("{name}: no kit_name and no --extra")))?;
            let e = inp.kit.objects.get(k).ok_or_else(|| {
                ImportError::input(format!("{name}: kit_name {k:?} not in the kit index"))
            })?;
            (e.file.clone(), e.sha256.to_ascii_lowercase())
        };
        let bytes = (inp.read_image)(&path)
            .map_err(|e| ImportError::input(format!("{name}: {path}: {e}")))?;
        let got = sha256::hex_digest(&bytes);
        if got != sha {
            return Err(ImportError::input(format!(
                "{name}: {path}: sha256 {got} != expected {sha}"
            )));
        }
        let crop = match o.get("crop_to_bbox") {
            None => false,
            Some(v) => take::<bool>(v, &format!("{name}.crop_to_bbox"))?,
        };
        let mut sprite =
            Sprite::from_png(&bytes).map_err(|e| ImportError::input(format!("{name}: {e}")))?;
        if crop {
            sprite = sprite.crop_to_bbox();
        }

        // parts: r2 slab -> silhouette; unknown part fields are rejected by the schema
        let mut parts = Vec::new();
        for (i, pv) in o
            .get("proxy")
            .and_then(Value::as_array)
            .ok_or_else(|| ImportError::input(format!("{name}: proxy must be a list")))?
            .iter()
            .enumerate()
        {
            let mut p = obj(pv, &format!("{name}.proxy[{i}]"))?.clone();
            if p.get("type").and_then(Value::as_str) == Some("slab") {
                p.insert("type".into(), Value::from("silhouette"));
                if p.get("carve") == Some(&Value::Bool(false)) {
                    return Err(ImportError::input(format!(
                        "{name}: part {i}: a slab is always carved"
                    )));
                }
            }
            parts.push(take::<PartDesc>(
                &Value::Object(p),
                &format!("{name}.proxy[{i}]"),
            )?);
        }

        // lights: preset fields asserted, then dropped
        let mut lights = Vec::new();
        for (i, lv) in o
            .get("lights")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
            .iter()
            .enumerate()
        {
            let l = obj(lv, &format!("{name}.lights[{i}]"))?;
            for k in l.keys() {
                if !R2_LIGHT_KEPT.contains(&k.as_str()) && !R2_LIGHT_DROPPED.contains(&k.as_str()) {
                    return Err(ImportError::input(format!(
                        "{name}: light {i}: unknown field {k:?}"
                    )));
                }
            }
            let kind = l
                .get("kind")
                .and_then(Value::as_str)
                .ok_or_else(|| ImportError::input(format!("{name}: light {i}: no kind")))?;
            let pre = inp.presets.get(kind).ok_or_else(|| {
                ImportError::input(format!(
                    "{name}: light {i}: kind {kind:?} is not in the presets"
                ))
            })?;
            let want = [
                ("color", serde_json::json!(pre.color)),
                ("intensity", serde_json::json!(pre.intensity)),
                ("radius", serde_json::json!(pre.radius)),
                ("bands", serde_json::json!(pre.bands)),
            ];
            for (k, w) in want {
                if let Some(v) = l.get(k)
                    && !json_eq(v, &w)
                {
                    fails.push(format!(
                        "{name}: light {i} ({kind}): {k} {v} conflicts with the preset {w}"
                    ));
                }
            }
            let mut kept = Map::new();
            for k in R2_LIGHT_KEPT {
                if let Some(v) = l.get(k) {
                    kept.insert(k.into(), v.clone());
                }
            }
            lights.push(take::<LightAnchor>(
                &Value::Object(kept),
                &format!("{name}.lights[{i}]"),
            )?);
        }

        // rows and the exception
        let (art_rows, exception, report_pass) = match inp.rows {
            RowsSource::Screenfit(rep) => rows_from_report(name, rep)?,
            RowsSource::Rows(r) => match r.get(name) {
                Some(e) => (
                    Some(e.art_rows.clone()),
                    e.attachment_exception.clone(),
                    None,
                ),
                None => (None, None, None),
            },
        };
        let field = |k: &str| -> Value { get_or(o, k, object_default(k)) };
        let class: Class = take(&field("class"), &format!("{name}.class"))?;
        if class == Class::Building && art_rows.is_none() {
            return Err(ImportError::input(format!(
                "{name}: a building needs art rows"
            )));
        }

        let v1 = Object {
            image: path,
            image_sha256: sha,
            crop_to_bbox: crop,
            kit_name,
            pivot_px: take(&field("pivot_px"), &format!("{name}.pivot_px"))?,
            class,
            fit: take(&field("fit"), &format!("{name}.fit"))?,
            reviewed: take(&field("reviewed"), &format!("{name}.reviewed"))?,
            casts: take(&field("casts"), &format!("{name}.casts"))?,
            receiver: take(&field("receiver"), &format!("{name}.receiver"))?,
            light_group: None,
            wrap: take(&field("wrap"), &format!("{name}.wrap"))?,
            normal_strength: take(
                &field("normal_strength"),
                &format!("{name}.normal_strength"),
            )?,
            alpha_cutoff: take(&field("alpha_cutoff"), &format!("{name}.alpha_cutoff"))?,
            texel_scale: take(&field("texel_scale"), &format!("{name}.texel_scale"))?,
            proxy: parts,
            emissive_rects: take(&field("emissive_rects"), &format!("{name}.emissive_rects"))?,
            emissive_strength: take(
                &field("emissive_strength"),
                &format!("{name}.emissive_strength"),
            )?,
            emissive_tint: take(&field("emissive_tint"), &format!("{name}.emissive_tint"))?,
            lights,
            proposed_lights: take(
                &field("proposed_lights"),
                &format!("{name}.proposed_lights"),
            )?,
            receiver_mask: take(&field("receiver_mask"), &format!("{name}.receiver_mask"))?,
            art_rows,
            attachment_exception: exception,
            screenfit: None,
            notes: take(&field("notes"), &format!("{name}.notes"))?,
        };
        v1.check_schema()
            .map_err(|e| ImportError::input(format!("{name}: {e}")))?;

        // derived fields: pivot, contact, screenfit_pass
        if v1.texel_scale == 1.0 {
            match sprite.pivot_px() {
                Some(p) if p == v1.pivot_px => {}
                p => fails.push(format!(
                    "{name}: pivot_px {:?} != computed {p:?}",
                    v1.pivot_px
                )),
            }
        }
        if let Some(c) = o.get("contact") {
            let src = c.get("source").and_then(Value::as_str);
            match v1.contact_x() {
                Some([lo, hi]) => {
                    let want = serde_json::json!({"source": "proxy_footprint", "x": [lo, hi], "width": hi - lo});
                    let near = |a: Option<&Value>, b: f64| {
                        a.and_then(Value::as_f64)
                            .is_some_and(|v| (v - b).abs() <= 1e-6)
                    };
                    let x = c.get("x").and_then(Value::as_array);
                    let ok = src == Some("proxy_footprint")
                        && x.is_some_and(|x| {
                            x.len() == 2 && near(x.first(), lo) && near(x.get(1), hi)
                        })
                        && near(c.get("width"), hi - lo);
                    if !ok {
                        fails.push(format!("{name}: contact {c} != derived {want}"));
                    }
                }
                None => {
                    if src != Some("sprite_bbox") {
                        fails.push(format!("{name}: contact {c} != derived sprite_bbox"));
                    }
                }
            }
        }
        if let (Some(want), Some(got)) = (report_pass, o.get("screenfit_pass"))
            && got.as_bool() != Some(want)
        {
            fails.push(format!(
                "{name}: screenfit_pass {got} != the report's pass {want}"
            ));
        }
        if v1.proxy.len() > MAX_PARTS {
            fails.push(format!(
                "{name}: part cap: {} parts (max {MAX_PARTS})",
                v1.proxy.len()
            ));
        }
        let back = serde_json::to_value(&v1).map_err(|e| ImportError::check(e.to_string()))?;
        if let Err(e) = check_lossless(name, o, &back) {
            fails.push(format!("not lossless: {e}"));
        }
        out.insert(name.clone(), v1);
    }
    let sidecar = Sidecar {
        version: crate::sidecar::SIDECAR_VERSION,
        units: UNITS.into(),
        source: Some(SourceRef {
            file: inp.r2_file.into(),
            sha256: sha256::hex_digest(inp.r2.as_bytes()),
        }),
        objects: out,
    };
    // the written file must read back to the same sidecar
    match Sidecar::from_json(&sidecar.to_json()) {
        Ok(s) if s == sidecar => {}
        Ok(_) => fails.push("sidecar does not round-trip through JSON".into()),
        Err(e) => fails.push(format!("sidecar does not read back: {e}")),
    }
    if fails.is_empty() {
        Ok(sidecar)
    } else {
        Err(ImportError::check(fails.join("\n")))
    }
}
