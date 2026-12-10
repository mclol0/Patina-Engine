//! Check authored message references against every shipped Fluent catalog.
use engine_script::ast::{ExprKind, MemberDecl, Stmt, StmtKind};
use fluent_syntax::{ast::Entry, parser};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

pub(crate) fn run(directory: &Path, reference: &str, content: &Path) -> Result<(), String> {
    let mut catalogs = BTreeMap::new();
    let mut errors = Vec::new();
    for path in files(directory)? {
        if path.extension().and_then(|e| e.to_str()) != Some("ftl") {
            continue;
        }
        let source = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let locale = path
            .file_stem()
            .and_then(|s| s.to_str())
            .ok_or("invalid catalog filename")?
            .to_owned();
        let catalog = parser::parse(source.as_str())
            .map_err(|(_, e)| format!("{}: {e:?}", path.display()))?;
        let mut keys = BTreeSet::new();
        for entry in catalog.body {
            if let Entry::Message(m) = entry
                && m.value.is_some()
                && !keys.insert(m.id.name.to_owned())
            {
                errors.push(format!("{locale}: duplicate message {}", m.id.name));
            }
        }
        if catalogs.insert(locale.clone(), keys).is_some() {
            errors.push(format!("duplicate locale {locale}"));
        }
    }
    let mut required = catalogs
        .get(reference)
        .ok_or_else(|| format!("missing reference catalog {reference}.ftl"))?
        .clone();
    for path in files(content)? {
        let ext = path.extension().and_then(|e| e.to_str());
        if !matches!(ext, Some("json" | "pscript")) {
            continue;
        }
        let s = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        match ext {
            Some("json") => json_keys(
                &serde_json::from_str(&s).map_err(|e| format!("{}: {e}", path.display()))?,
                &path.display().to_string(),
                &mut required,
                &mut errors,
            ),
            _ => {
                let (ast, diagnostics) = engine_script::parse_pscript(&s);
                if !diagnostics.is_empty() {
                    errors.push(format!("{}: {diagnostics:?}", path.display()));
                    continue;
                }
                let ast = ast.ok_or_else(|| format!("{}: missing object", path.display()))?;
                for member in ast.object.members {
                    let body = match &member {
                        MemberDecl::Handler(m) => &m.body,
                        MemberDecl::Proc(m) => &m.body,
                        MemberDecl::Verb(m) => &m.body,
                        _ => continue,
                    };
                    script_keys(body, &path, &s, &mut required, &mut errors);
                }
            }
        }
    }
    for (locale, keys) in &catalogs {
        for missing in required.difference(keys) {
            errors.push(format!("{locale}: missing message {missing}"));
        }
    }
    if errors.is_empty() {
        println!(
            "{} messages checked across {} catalogs",
            required.len(),
            catalogs.len()
        );
        Ok(())
    } else {
        Err(errors.join("\n"))
    }
}

fn files(root: &Path) -> Result<Vec<std::path::PathBuf>, String> {
    let mut paths = Vec::new();
    let mut pending = vec![root.to_owned()];
    while let Some(path) = pending.pop() {
        let ty = fs::symlink_metadata(&path)
            .map_err(|e| format!("{}: {e}", path.display()))?
            .file_type();
        if ty.is_file() {
            paths.push(path);
        } else if ty.is_dir() {
            for entry in fs::read_dir(&path).map_err(|e| format!("{}: {e}", path.display()))? {
                pending.push(entry.map_err(|e| e.to_string())?.path());
            }
        }
    }
    paths.sort();
    Ok(paths)
}

fn json_keys(value: &Value, location: &str, keys: &mut BTreeSet<String>, errors: &mut Vec<String>) {
    match value {
        Value::Array(items) => {
            for (i, item) in items.iter().enumerate() {
                json_keys(item, &format!("{location}[{i}]"), keys, errors);
            }
        }
        Value::Object(fields) => {
            for (name, v) in fields {
                let loc = format!("{location}.{name}");
                match (name.as_str(), v) {
                    ("key", Value::String(k)) => {
                        keys.insert(k.clone());
                    }
                    ("text" | "label" | "title" | "dialogue" | "caption", Value::String(s))
                        if !s.is_empty() =>
                    {
                        errors.push(format!("{loc}: hard-coded player-facing string {s:?}"))
                    }
                    ("args", _) if fields.contains_key("key") => {}
                    _ => json_keys(v, &loc, keys, errors),
                }
            }
        }
        _ => {}
    }
}

fn script_keys(
    stmts: &[Stmt],
    path: &Path,
    source: &str,
    keys: &mut BTreeSet<String>,
    errors: &mut Vec<String>,
) {
    for stmt in stmts {
        let text = match &stmt.kind {
            StmtKind::Say { text, .. } => Some(&text.kind),
            StmtKind::Do { target, args, .. } if target == "patina.show_dialogue" => args
                .iter()
                .find(|a| a.name == "text")
                .map(|a| &a.value.kind),
            StmtKind::Do { target, args, .. } if target == "patina.show_message" => {
                if let Some(ExprKind::Text(key)) =
                    args.iter().find(|a| a.name == "key").map(|a| &a.value.kind)
                {
                    keys.insert(key.clone());
                }
                None
            }
            StmtKind::If {
                then_branch,
                else_branch,
                ..
            } => {
                script_keys(then_branch, path, source, keys, errors);
                script_keys(else_branch, path, source, keys, errors);
                None
            }
            StmtKind::Repeat { body, .. } => {
                script_keys(body, path, source, keys, errors);
                None
            }
            _ => None,
        };
        if let Some(ExprKind::Text(s)) = text {
            let line = 1 + source.as_bytes()[..stmt.span.start]
                .iter()
                .filter(|b| **b == b'\n')
                .count();
            errors.push(format!(
                "{}:{line}: hard-coded dialogue {s:?}",
                path.display()
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn identifies_missing_translations_and_literals_with_source_locations() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::write(root.join("en.ftl"), "menu = Menu\nline = Hello").unwrap();
        fs::write(root.join("fr.ftl"), "menu = Menu").unwrap();
        fs::write(
            root.join("screen.json"),
            r#"{"title":"Start","line":{"key":"absent"}}"#,
        )
        .unwrap();
        fs::write(
            root.join("npc.pscript"),
            "object Npc\n  on interact(player)\n    say \"hi\" to player\n  end\nend",
        )
        .unwrap();
        let errors = run(root, "en", root).unwrap_err();
        for expected in [
            "fr: missing message line",
            "en: missing message absent",
            "screen.json.title: hard-coded",
            "npc.pscript:3: hard-coded",
        ] {
            assert!(errors.contains(expected), "{errors}");
        }
    }
}
