use crate::{redact_save_json, replay::SessionHeader};
use serde_json::{Map, Value};

/// An allowlisted field's value shape. Symbolic values must match a developer-supplied literal.
#[derive(Clone, Copy)]
pub enum Shape {
    Bool,
    Number,
    Pair,
    Choice(&'static [&'static str]),
}
#[derive(Clone, Copy)]
pub struct Field {
    pub key: &'static str,
    pub shape: Shape,
}
/// Explicit opt-in lists for game-owned data. Unknown keys never enter a crash generation.
pub struct CrashPolicy {
    pub areas: &'static [&'static str],
    pub save: &'static [Field],
    pub settings: &'static [Field],
    pub input: &'static [Field],
    pub intent: &'static [Field],
}
fn symbol(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 96
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}
pub(super) fn valid_build(build: &crate::BuildProvenanceV1) -> bool {
    let sha = |s: &str| {
        s == "unknown" || ((7..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit()))
    };
    sha(&build.engine_git_sha)
        && sha(&build.game_git_sha)
        && matches!(build.build_profile.as_str(), "debug" | "release")
}
impl CrashPolicy {
    pub(super) fn validate(&self, header: &SessionHeader) -> Result<(), String> {
        if header.schema_version != 1
            || !(1..=1000).contains(&header.fixed_hz)
            || self.areas.len() > 256
            || !self.areas.iter().all(|s| symbol(s))
            || !self.areas.contains(&header.starting_area.as_str())
            || !valid_build(&header.build)
        {
            return Err("replay header contains an unrecognized build or area".into());
        }
        for fields in [self.save, self.settings, self.input, self.intent] {
            if fields.len() > 64 {
                return Err("crash policy exceeds 64 fields".into());
            }
            for (i, f) in fields.iter().enumerate() {
                if !symbol(f.key) || fields[..i].iter().any(|old| old.key == f.key) {
                    return Err("invalid or repeated crash field identifier".into());
                }
                if let Shape::Choice(values) = f.shape
                    && (values.len() > 128 || !values.iter().all(|s| symbol(s)))
                {
                    return Err("invalid crash field choices".into());
                }
            }
        }
        Ok(())
    }
}
pub(super) fn fields(raw: &Value, rules: &[Field]) -> Result<Value, String> {
    let source = raw.as_object().ok_or("crash state requires an object")?;
    let mut permitted = Map::new();
    for rule in rules {
        let Some(value) = source.get(rule.key) else {
            continue;
        };
        let ok = match rule.shape {
            Shape::Bool => value.is_boolean(),
            Shape::Number => value.is_number(),
            Shape::Pair => value
                .as_array()
                .is_some_and(|a| a.len() == 2 && a.iter().all(Value::is_number)),
            Shape::Choice(ids) => value.as_str().is_some_and(|s| ids.contains(&s)),
        };
        if !ok {
            return Err(format!(
                "invalid type or unlisted value for crash field {}",
                rule.key
            ));
        }
        permitted.insert(rule.key.into(), value.clone());
    }
    let keys = rules.iter().map(|r| r.key).collect::<Vec<_>>();
    Ok(redact_save_json(&Value::Object(permitted), &keys))
}
