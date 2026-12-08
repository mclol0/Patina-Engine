#![forbid(unsafe_code)]
//! Workspace build & web server tool:
//! - `cargo xtask web-build --example clear_window [--release]`
//! - `cargo xtask size-report [--release]`
//! - `cargo xtask web-serve --example clear_window [--release] [--port 8080]`

use std::env;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;

const ENGINE_PACKAGE_NAME: &str = "engine";

#[derive(Debug, Clone, PartialEq, Eq)]
struct ExampleTarget {
    name: String,
    required_features: Vec<String>,
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let sub = args.first().map(String::as_str).unwrap_or("help");

    let release = args.iter().any(|a| a == "--release");
    let example = flag_value(&args, "--example").unwrap_or_else(|| "clear".to_owned());
    let port: u16 = flag_value(&args, "--port")
        .and_then(|p| p.parse().ok())
        .unwrap_or(8080);

    match sub {
        "web-build" => {
            let stats = build_web_example(&example, release).expect("web-build failed");
            println!(
                "Built `{}` -> {} (raw: {:.1} KB, brotli: {:.1} KB / {:.3} MB)",
                stats.example,
                stats.out_dir.display(),
                stats.raw_bytes as f64 / 1024.0,
                stats.brotli_bytes as f64 / 1024.0,
                stats.brotli_bytes as f64 / (1024.0 * 1024.0),
            );
        }
        "size-report" => {
            let root = workspace_root();
            let examples = query_package_examples(&root, ENGINE_PACKAGE_NAME)
                .expect("size-report metadata query failed");
            println!("| Example | Raw .wasm | Brotli .wasm | Under 5 MB Target |");
            println!("|---|---:|---:|---|");
            for ex in &examples {
                let stats =
                    build_web_example_target(&root, ex, release).expect("size-report build failed");
                let ok = stats.brotli_bytes < 5 * 1024 * 1024;
                println!(
                    "| `{}` | {:.1} KB | {:.1} KB ({:.3} MB) | {} |",
                    stats.example,
                    stats.raw_bytes as f64 / 1024.0,
                    stats.brotli_bytes as f64 / 1024.0,
                    stats.brotli_bytes as f64 / (1024.0 * 1024.0),
                    if ok { "PASS" } else { "OVER" }
                );
            }
        }
        "web-serve" => {
            let stats = build_web_example(&example, release).expect("web-build failed");
            serve_directory(&stats.out_dir, port);
        }
        _ => {
            eprintln!(
                "Usage:\n  cargo xtask web-build --example <name> [--release]\n  cargo xtask size-report [--release]\n  cargo xtask web-serve --example <name> [--release] [--port 8080]"
            );
        }
    }
}

struct BuildStats {
    example: String,
    out_dir: PathBuf,
    raw_bytes: usize,
    brotli_bytes: usize,
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

fn cargo_command() -> Command {
    let bin = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    Command::new(bin)
}

fn resolve_target_dir(root: &Path) -> PathBuf {
    if let Ok(env_dir) = env::var("CARGO_TARGET_DIR") {
        let p = PathBuf::from(env_dir);
        return if p.is_absolute() { p } else { root.join(p) };
    }
    root.join("../../../.cargo-target/engine")
}

fn build_web_example(example: &str, release: bool) -> Result<BuildStats, String> {
    let root = workspace_root();
    let required_features = required_features_for_example(&root, ENGINE_PACKAGE_NAME, example)?;
    let target = ExampleTarget {
        name: example.to_owned(),
        required_features,
    };
    build_web_example_target(&root, &target, release)
}

fn build_web_example_target(
    root: &Path,
    target: &ExampleTarget,
    release: bool,
) -> Result<BuildStats, String> {
    let example = target.name.as_str();
    let target_dir = resolve_target_dir(root);
    let profile_arg = if release { "wasm-release" } else { "dev" };
    let profile_dir = if release { "wasm-release" } else { "debug" };

    let mut cmd = cargo_command();
    cmd.current_dir(root).args([
        "build",
        "--package",
        ENGINE_PACKAGE_NAME,
        "--example",
        example,
        "--target",
        "wasm32-unknown-unknown",
        "--profile",
        profile_arg,
    ]);
    if !target.required_features.is_empty() {
        cmd.args(["--features", &target.required_features.join(",")]);
    }

    let status = cmd
        .status()
        .map_err(|e| format!("Failed to invoke cargo: {e}"))?;

    if !status.success() {
        return Err(format!("cargo build failed for example `{example}`"));
    }

    let wasm_in = target_dir
        .join("wasm32-unknown-unknown")
        .join(profile_dir)
        .join("examples")
        .join(format!("{example}.wasm"));

    let out_dir = target_dir.join("web-dist").join(example);
    fs::create_dir_all(&out_dir).map_err(|e| e.to_string())?;

    let mut bindgen = wasm_bindgen_cli_support::Bindgen::new();
    bindgen
        .input_path(&wasm_in)
        .web(true)
        .map_err(|e| e.to_string())?
        .omit_default_module_path(false)
        .generate(&out_dir)
        .map_err(|e| format!("wasm-bindgen failed: {e}"))?;

    let wasm_out = out_dir.join(format!("{example}_bg.wasm"));

    // Run `wasm-opt -Oz` automatically when available in release mode.
    if release
        && Command::new("wasm-opt")
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
    {
        let opt_tmp = out_dir.join(format!("{example}_opt.wasm"));
        let opt_ok = Command::new("wasm-opt")
            .args([
                "-Oz",
                "--enable-bulk-memory",
                "--enable-nontrapping-float-to-int",
                "--enable-sign-ext",
                "--enable-mutable-globals",
            ])
            .arg(&wasm_out)
            .arg("-o")
            .arg(&opt_tmp)
            .status()
            .is_ok_and(|s| s.success());
        if opt_ok {
            let _ = fs::rename(&opt_tmp, &wasm_out);
        }
    }

    let index_html = format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1.0, maximum-scale=1.0, user-scalable=no, viewport-fit=cover" />
  <title>Engine — {example}</title>
  <style>
    html, body {{
      margin: 0;
      padding: 0;
      width: 100%;
      height: 100%;
      overflow: hidden;
      background: #121620;
      touch-action: none;
      user-select: none;
      -webkit-user-select: none;
    }}
    canvas {{
      display: block;
      width: 100vw;
      height: 100vh;
      image-rendering: pixelated;
      image-rendering: crisp-edges;
      outline: none;
    }}
  </style>
</head>
<body>
  <canvas id="engine-canvas"></canvas>
  <script type="module">
    import init from './{example}.js';
    init().catch((err) => {{
      if (!String(err).includes("Using exceptions for control flow")) {{
        console.error("Wasm init error:", err);
      }}
    }});
  </script>
</body>
</html>
"#
    );
    fs::write(out_dir.join("index.html"), index_html).map_err(|e| e.to_string())?;

    let wasm_bytes = fs::read(&wasm_out).map_err(|e| e.to_string())?;
    let mut brotli_out = Vec::new();
    {
        let mut writer = brotli::CompressorWriter::new(&mut brotli_out, 4096, 11, 22);
        writer.write_all(&wasm_bytes).map_err(|e| e.to_string())?;
    }

    Ok(BuildStats {
        example: example.to_owned(),
        out_dir,
        raw_bytes: wasm_bytes.len(),
        brotli_bytes: brotli_out.len(),
    })
}

fn serve_directory(dir: &Path, port: u16) {
    let addr = format!("127.0.0.1:{port}");
    let listener = TcpListener::bind(&addr).expect("Failed to bind local dev server port");
    println!("Serving {} at http://{addr}", dir.display());

    for stream in listener.incoming().flatten() {
        let mut stream = stream;
        let mut buf = [0u8; 4096];
        let Ok(n) = stream.read(&mut buf) else {
            continue;
        };
        if n == 0 {
            continue;
        }
        let req = String::from_utf8_lossy(&buf[..n]);
        let raw_path = req
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .unwrap_or("/");
        let clean_rel = raw_path
            .split('?')
            .next()
            .unwrap_or("/")
            .trim_start_matches('/');
        let rel = if clean_rel.is_empty() {
            "index.html"
        } else {
            clean_rel
        };

        if rel.contains("..") {
            let _ = stream.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n");
            continue;
        }

        let file_path = dir.join(rel);
        match fs::read(&file_path) {
            Ok(bytes) => {
                let mime = match file_path.extension().and_then(|e| e.to_str()) {
                    Some("html") => "text/html; charset=utf-8",
                    Some("js" | "mjs") => "application/javascript; charset=utf-8",
                    Some("wasm") => "application/wasm",
                    Some("json" | "ldtk") => "application/json; charset=utf-8",
                    Some("png") => "image/png",
                    Some("ogg") => "audio/ogg",
                    Some("wav") => "audio/wav",
                    _ => "application/octet-stream",
                };
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nCache-Control: no-cache\r\nX-Content-Type-Options: nosniff\r\nCross-Origin-Opener-Policy: same-origin\r\nCross-Origin-Embedder-Policy: require-corp\r\n\r\n",
                    bytes.len()
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(&bytes);
            }
            Err(_) => {
                let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
            }
        }
    }
}

fn flag_value(args: &[String], flag: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone())
}

fn query_package_examples(
    manifest_root: &Path,
    package_name: &str,
) -> Result<Vec<ExampleTarget>, String> {
    let manifest_path = manifest_root.join("Cargo.toml");
    let output = cargo_command()
        .args([
            "metadata",
            "--format-version",
            "1",
            "--no-deps",
            "--offline",
            "--manifest-path",
        ])
        .arg(&manifest_path)
        .output()
        .map_err(|e| {
            format!(
                "Failed to invoke `cargo metadata` for {}: {e}",
                manifest_path.display()
            )
        })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "`cargo metadata` failed for {} ({}): {}",
            manifest_path.display(),
            output.status,
            stderr.trim()
        ));
    }

    let stdout = std::str::from_utf8(&output.stdout).map_err(|e| {
        format!(
            "`cargo metadata` emitted non-UTF-8 stdout for {}: {e}",
            manifest_path.display()
        )
    })?;

    parse_package_examples_from_metadata_json(stdout, package_name)
}

fn parse_package_examples_from_metadata_json(
    raw_json: &str,
    package_name: &str,
) -> Result<Vec<ExampleTarget>, String> {
    let root: serde_json::Value = serde_json::from_str(raw_json)
        .map_err(|e| format!("Failed to parse `cargo metadata` JSON: {e}"))?;

    let packages = root
        .get("packages")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "`cargo metadata` JSON missing `packages` array".to_owned())?;

    let matching: Vec<&serde_json::Value> = packages
        .iter()
        .filter(|pkg| pkg.get("name").and_then(serde_json::Value::as_str) == Some(package_name))
        .collect();

    let package = match matching.as_slice() {
        [] => {
            return Err(format!(
                "Package `{package_name}` not found in `cargo metadata`"
            ));
        }
        [single] => *single,
        _ => {
            return Err(format!(
                "Multiple packages named `{package_name}` found in `cargo metadata`"
            ));
        }
    };

    let targets = package
        .get("targets")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| {
            format!("Package `{package_name}` missing `targets` array in `cargo metadata`")
        })?;

    let mut examples = Vec::new();
    for target in targets {
        let kinds = target
            .get("kind")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| format!("Target in package `{package_name}` missing `kind` array"))?;

        let mut is_example = false;
        for kind_val in kinds {
            let kind_str = kind_val.as_str().ok_or_else(|| {
                format!("Target in package `{package_name}` has non-string entry in `kind`")
            })?;
            if kind_str == "example" {
                is_example = true;
            }
        }
        if !is_example {
            continue;
        }

        let name = target
            .get("name")
            .and_then(serde_json::Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                format!("Example target in package `{package_name}` missing non-empty `name`")
            })?
            .to_owned();

        let required_features = match target.get("required-features") {
            None => Vec::new(),
            Some(serde_json::Value::Array(items)) => {
                let mut features = Vec::with_capacity(items.len());
                for item in items {
                    let feat = item.as_str().ok_or_else(|| {
                        format!(
                            "Example `{name}` in package `{package_name}` has non-string entry in `required-features`"
                        )
                    })?;
                    features.push(feat.to_owned());
                }
                features
            }
            Some(_) => {
                return Err(format!(
                    "Example `{name}` in package `{package_name}` has non-array `required-features`"
                ));
            }
        };

        examples.push(ExampleTarget {
            name,
            required_features,
        });
    }

    examples.sort_by(|a, b| a.name.cmp(&b.name));
    for pair in examples.windows(2) {
        if pair[0].name == pair[1].name {
            return Err(format!(
                "Duplicate example target `{}` in package `{package_name}`",
                pair[0].name
            ));
        }
    }

    Ok(examples)
}

fn resolve_example_features(
    examples: &[ExampleTarget],
    example: &str,
) -> Result<Vec<String>, String> {
    if let Some(found) = examples.iter().find(|target| target.name == example) {
        return Ok(found.required_features.clone());
    }
    let available = if examples.is_empty() {
        "<none>".to_owned()
    } else {
        examples
            .iter()
            .map(|target| target.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    Err(format!(
        "Unknown example `{example}` (available examples: {available})"
    ))
}

fn required_features_for_example(
    manifest_root: &Path,
    package_name: &str,
    example: &str,
) -> Result<Vec<String>, String> {
    let examples = query_package_examples(manifest_root, package_name)?;
    resolve_example_features(&examples, example)
}

#[cfg(test)]
mod tests {
    use super::{
        ENGINE_PACKAGE_NAME, ExampleTarget, parse_package_examples_from_metadata_json,
        query_package_examples, required_features_for_example, resolve_example_features,
        workspace_root,
    };
    use std::env;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDirGuard {
        path: PathBuf,
    }

    impl TempDirGuard {
        fn new(prefix: &str) -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir_name = format!("{prefix}_{}_{nanos}_{seq}", std::process::id());
            let path = env::temp_dir().join(dir_name);
            fs::create_dir_all(&path).expect("create temp test directory");
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn live_engine_metadata_discovers_examples_and_required_features() {
        let root = workspace_root();
        let examples = query_package_examples(&root, ENGINE_PACKAGE_NAME).unwrap();
        assert!(
            examples.len() >= 7,
            "expected at least 7 engine examples, got {examples:?}"
        );
        assert!(
            examples.windows(2).all(|w| w[0].name < w[1].name),
            "examples must be sorted and unique: {examples:?}"
        );

        assert_eq!(
            resolve_example_features(&examples, "first_light_3d").unwrap(),
            vec!["mesh3d".to_owned()]
        );
        assert_eq!(
            resolve_example_features(&examples, "clear").unwrap(),
            Vec::<String>::new()
        );
        assert_eq!(
            resolve_example_features(&examples, "sprites").unwrap(),
            Vec::<String>::new()
        );
        assert_eq!(
            required_features_for_example(&root, ENGINE_PACKAGE_NAME, "first_light_3d").unwrap(),
            vec!["mesh3d".to_owned()]
        );

        let err = required_features_for_example(&root, ENGINE_PACKAGE_NAME, "does_not_exist")
            .unwrap_err();
        assert!(err.contains("Unknown example `does_not_exist`"), "{err}");
        assert!(err.contains("first_light_3d"), "{err}");
        assert!(err.contains("sprites"), "{err}");
    }

    #[test]
    fn synthetic_metadata_handles_flat_and_dir_examples_and_ignores_other_targets_and_packages() {
        let raw_json = r#"{
            "packages": [
                {
                    "name": "xtask",
                    "targets": [
                        { "name": "xtask", "kind": ["bin"], "src_path": "/ws/tools/xtask/src/main.rs" },
                        { "name": "other_pkg_example", "kind": ["example"], "required-features": ["ignored"] }
                    ]
                },
                {
                    "name": "engine",
                    "targets": [
                        { "name": "engine", "kind": ["lib", "rlib"], "src_path": "/ws/crates/engine/src/lib.rs" },
                        { "name": "cli_runner", "kind": ["bin"], "src_path": "/ws/crates/engine/src/main.rs" },
                        { "name": "smoke_suite", "kind": ["test"], "src_path": "/ws/crates/engine/tests/smoke.rs" },
                        {
                            "name": "zeta_dir",
                            "kind": ["example"],
                            "src_path": "/ws/crates/engine/examples/zeta_dir/main.rs",
                            "required-features": ["mesh3d", "debug"]
                        },
                        {
                            "name": "alpha_flat",
                            "kind": ["example"],
                            "src_path": "/ws/crates/engine/examples/alpha_flat.rs"
                        },
                        {
                            "name": "beta_empty",
                            "kind": ["example"],
                            "src_path": "/ws/crates/engine/examples/beta_empty.rs",
                            "required-features": []
                        }
                    ]
                }
            ]
        }"#;

        let parsed = parse_package_examples_from_metadata_json(raw_json, "engine").unwrap();
        assert_eq!(
            parsed,
            vec![
                ExampleTarget {
                    name: "alpha_flat".to_owned(),
                    required_features: Vec::new(),
                },
                ExampleTarget {
                    name: "beta_empty".to_owned(),
                    required_features: Vec::new(),
                },
                ExampleTarget {
                    name: "zeta_dir".to_owned(),
                    required_features: vec!["mesh3d".to_owned(), "debug".to_owned()],
                },
            ]
        );
    }

    #[test]
    fn rejects_malformed_json_unknown_package_duplicates_and_invalid_required_features() {
        assert!(parse_package_examples_from_metadata_json("{broken", "engine").is_err());
        assert!(parse_package_examples_from_metadata_json("{}", "engine").is_err());

        let no_such_pkg = r#"{ "packages": [{ "name": "other", "targets": [] }] }"#;
        let pkg_err = parse_package_examples_from_metadata_json(no_such_pkg, "engine").unwrap_err();
        assert!(pkg_err.contains("Package `engine` not found"), "{pkg_err}");

        let duplicate_examples = r#"{
            "packages": [{
                "name": "engine",
                "targets": [
                    { "name": "dup", "kind": ["example"] },
                    { "name": "dup", "kind": ["example"] }
                ]
            }]
        }"#;
        let dup_err =
            parse_package_examples_from_metadata_json(duplicate_examples, "engine").unwrap_err();
        assert!(
            dup_err.contains("Duplicate example target `dup`"),
            "{dup_err}"
        );

        let non_array_features = r#"{
            "packages": [{
                "name": "engine",
                "targets": [
                    { "name": "broken", "kind": ["example"], "required-features": "mesh3d" }
                ]
            }]
        }"#;
        assert!(parse_package_examples_from_metadata_json(non_array_features, "engine").is_err());

        let non_string_feature = r#"{
            "packages": [{
                "name": "engine",
                "targets": [
                    { "name": "broken", "kind": ["example"], "required-features": ["mesh3d", 7] }
                ]
            }]
        }"#;
        assert!(parse_package_examples_from_metadata_json(non_string_feature, "engine").is_err());
    }

    #[test]
    fn cargo_metadata_discovers_flat_and_directory_form_examples_end_to_end() {
        let tmp = TempDirGuard::new("patina_xtask_dir_examples");
        fs::create_dir_all(tmp.path().join("src")).unwrap();
        fs::create_dir_all(tmp.path().join("examples/dir_demo")).unwrap();
        fs::create_dir_all(tmp.path().join("examples/auto_dir")).unwrap();

        let manifest = r#"[package]
name = "xtask_meta_fixture"
version = "0.1.0"
edition = "2024"

[features]
feat_a = []
feat_b = []

[[example]]
name = "dir_demo"
path = "examples/dir_demo/main.rs"
required-features = ["feat_a", "feat_b"]
"#;
        fs::write(tmp.path().join("Cargo.toml"), manifest).unwrap();
        fs::write(tmp.path().join("src/lib.rs"), "pub fn fixture() {}\n").unwrap();
        fs::write(tmp.path().join("examples/flat_demo.rs"), "fn main() {}\n").unwrap();
        fs::write(
            tmp.path().join("examples/dir_demo/main.rs"),
            "fn main() {}\n",
        )
        .unwrap();
        fs::write(
            tmp.path().join("examples/auto_dir/main.rs"),
            "fn main() {}\n",
        )
        .unwrap();

        let discovered = query_package_examples(tmp.path(), "xtask_meta_fixture").unwrap();
        assert_eq!(
            discovered,
            vec![
                ExampleTarget {
                    name: "auto_dir".to_owned(),
                    required_features: Vec::new(),
                },
                ExampleTarget {
                    name: "dir_demo".to_owned(),
                    required_features: vec!["feat_a".to_owned(), "feat_b".to_owned()],
                },
                ExampleTarget {
                    name: "flat_demo".to_owned(),
                    required_features: Vec::new(),
                },
            ]
        );
    }
}
