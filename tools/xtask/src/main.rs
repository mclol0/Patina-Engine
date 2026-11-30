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
            let examples = discover_examples();
            println!("| Example | Raw .wasm | Brotli .wasm | Under 5 MB Target |");
            println!("|---|---:|---:|---|");
            for ex in examples {
                let stats = build_web_example(&ex, release).expect("size-report build failed");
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

fn resolve_target_dir(root: &Path) -> PathBuf {
    if let Ok(env_dir) = env::var("CARGO_TARGET_DIR") {
        let p = PathBuf::from(env_dir);
        return if p.is_absolute() { p } else { root.join(p) };
    }
    root.join("../../../.cargo-target/engine")
}

fn discover_examples() -> Vec<String> {
    let dir = workspace_root().join("crates/engine/examples");
    let mut names = Vec::new();
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension().and_then(|e| e.to_str()) == Some("rs")
                && let Some(stem) = p.file_stem().and_then(|s| s.to_str())
            {
                names.push(stem.to_owned());
            }
        }
    }
    names.sort();
    names
}

fn build_web_example(example: &str, release: bool) -> Result<BuildStats, String> {
    let root = workspace_root();
    let target_dir = resolve_target_dir(&root);
    let profile_arg = if release { "wasm-release" } else { "dev" };
    let profile_dir = if release { "wasm-release" } else { "debug" };

    let status = Command::new("cargo")
        .current_dir(&root)
        .args([
            "build",
            "--package",
            "engine",
            "--example",
            example,
            "--target",
            "wasm32-unknown-unknown",
            "--profile",
            profile_arg,
        ])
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
