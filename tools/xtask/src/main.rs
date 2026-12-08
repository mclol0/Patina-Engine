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
    let required_features = required_features_for_example(&root, example)?;

    let mut cmd = Command::new("cargo");
    cmd.current_dir(&root).args([
        "build",
        "--package",
        "engine",
        "--example",
        example,
        "--target",
        "wasm32-unknown-unknown",
        "--profile",
        profile_arg,
    ]);
    if !required_features.is_empty() {
        cmd.args(["--features", &required_features.join(",")]);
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

fn required_features_for_example(root: &Path, example: &str) -> Result<Vec<String>, String> {
    let manifest_path = root.join("crates/engine/Cargo.toml");
    let manifest = fs::read_to_string(&manifest_path)
        .map_err(|e| format!("Failed to read {}: {e}", manifest_path.display()))?;
    parse_required_features_from_manifest(&manifest, example)
}

fn parse_required_features_from_manifest(
    manifest: &str,
    example: &str,
) -> Result<Vec<String>, String> {
    let mut cursor = TomlCursor::new(manifest);
    let mut in_example = false;
    let mut current_name: Option<String> = None;
    let mut current_features: Option<Vec<String>> = None;

    loop {
        cursor.skip_ws_and_comments();
        match cursor.peek() {
            None => break,
            Some('[') => {
                if in_example && current_name.as_deref() == Some(example) {
                    return Ok(current_features.unwrap_or_default());
                }
                let (is_array, header) = cursor.parse_header()?;
                in_example = is_array && header == "example";
                current_name = None;
                current_features = None;
            }
            Some(_) => {
                let key = cursor.parse_key()?;
                if in_example && key == "name" {
                    cursor.skip_ws_and_comments();
                    current_name = Some(cursor.parse_string()?);
                } else if in_example && key == "required-features" {
                    cursor.skip_ws_and_comments();
                    current_features = Some(cursor.parse_string_array()?);
                } else {
                    cursor.skip_value()?;
                }
            }
        }
    }

    if in_example && current_name.as_deref() == Some(example) {
        return Ok(current_features.unwrap_or_default());
    }

    Ok(Vec::new())
}

struct TomlCursor<'a> {
    src: &'a str,
    pos: usize,
}

impl<'a> TomlCursor<'a> {
    fn new(src: &'a str) -> Self {
        let clean = src.strip_prefix('\u{feff}').unwrap_or(src);
        Self { src: clean, pos: 0 }
    }

    fn peek(&self) -> Option<char> {
        self.src[self.pos..].chars().next()
    }

    fn starts_with(&self, prefix: &str) -> bool {
        self.src[self.pos..].starts_with(prefix)
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += ch.len_utf8();
        Some(ch)
    }

    fn skip_inline_ws(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t' | '\r')) {
            self.bump();
        }
    }

    fn skip_inline_ws_and_comment(&mut self) {
        self.skip_inline_ws();
        if self.peek() == Some('#') {
            while let Some(ch) = self.peek() {
                if ch == '\n' {
                    break;
                }
                self.bump();
            }
        }
    }

    fn skip_ws_and_comments(&mut self) {
        loop {
            while matches!(self.peek(), Some(' ' | '\t' | '\r' | '\n')) {
                self.bump();
            }
            if self.peek() == Some('#') {
                while let Some(ch) = self.bump() {
                    if ch == '\n' {
                        break;
                    }
                }
            } else {
                break;
            }
        }
    }

    fn parse_header(&mut self) -> Result<(bool, String), String> {
        let is_array = self.starts_with("[[");
        self.pos += if is_array { 2 } else { 1 };
        let start = self.pos;
        let end_pos;
        loop {
            match self.peek() {
                None | Some('\n') => {
                    return Err("Unterminated TOML table header".to_owned());
                }
                Some('"' | '\'') => {
                    let _ = self.parse_string()?;
                }
                Some(']') if is_array && self.starts_with("]]") => {
                    end_pos = self.pos;
                    self.pos += 2;
                    break;
                }
                Some(']') if !is_array => {
                    end_pos = self.pos;
                    self.pos += 1;
                    break;
                }
                Some(_) => {
                    self.bump();
                }
            }
        }
        let raw_name = self.src[start..end_pos].trim();
        let unquoted = raw_name
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .or_else(|| {
                raw_name
                    .strip_prefix('\'')
                    .and_then(|s| s.strip_suffix('\''))
            })
            .unwrap_or(raw_name)
            .to_owned();
        self.skip_inline_ws_and_comment();
        Ok((is_array, unquoted))
    }

    fn parse_key(&mut self) -> Result<String, String> {
        self.skip_ws_and_comments();
        if matches!(self.peek(), Some('"' | '\'')) {
            let first = self.parse_string()?;
            self.skip_inline_ws();
            if self.peek() == Some('=') {
                self.bump();
                return Ok(first);
            }
            let mut full = first;
            while self.peek() != Some('=') {
                match self.peek() {
                    None | Some('\n' | '#') => {
                        return Err("Expected `=` after TOML key".to_owned());
                    }
                    Some('"' | '\'') => {
                        full.push_str(&self.parse_string()?);
                    }
                    Some(ch) => {
                        full.push(ch);
                        self.bump();
                    }
                }
            }
            self.bump();
            return Ok(full.trim().to_owned());
        }

        let start = self.pos;
        let end_pos;
        loop {
            match self.peek() {
                Some('=') => {
                    end_pos = self.pos;
                    self.bump();
                    break;
                }
                Some('"' | '\'') => {
                    let _ = self.parse_string()?;
                }
                None | Some('\n' | '#') => {
                    return Err("Expected `=` after TOML key".to_owned());
                }
                Some(_) => {
                    self.bump();
                }
            }
        }
        Ok(self.src[start..end_pos].trim().to_owned())
    }

    fn parse_string(&mut self) -> Result<String, String> {
        if self.starts_with("\"\"\"") {
            self.pos += 3;
            let mut out = String::new();
            loop {
                if self.starts_with("\"\"\"") {
                    self.pos += 3;
                    return Ok(out);
                }
                match self.bump() {
                    None => return Err("Unterminated multi-line basic TOML string".to_owned()),
                    Some('\\') => self.push_escape(&mut out, true)?,
                    Some(ch) => out.push(ch),
                }
            }
        }

        if self.starts_with("'''") {
            self.pos += 3;
            let mut out = String::new();
            loop {
                if self.starts_with("'''") {
                    self.pos += 3;
                    return Ok(out);
                }
                match self.bump() {
                    None => return Err("Unterminated multi-line literal TOML string".to_owned()),
                    Some(ch) => out.push(ch),
                }
            }
        }

        match self.peek() {
            Some('"') => {
                self.bump();
                let mut out = String::new();
                loop {
                    match self.bump() {
                        Some('"') => return Ok(out),
                        Some('\\') => self.push_escape(&mut out, false)?,
                        Some('\n') | None => {
                            return Err("Unterminated double-quoted TOML string".to_owned());
                        }
                        Some(ch) => out.push(ch),
                    }
                }
            }
            Some('\'') => {
                self.bump();
                let mut out = String::new();
                loop {
                    match self.bump() {
                        Some('\'') => return Ok(out),
                        Some('\n') | None => {
                            return Err("Unterminated single-quoted TOML string".to_owned());
                        }
                        Some(ch) => out.push(ch),
                    }
                }
            }
            _ => Err("Expected quoted TOML string".to_owned()),
        }
    }

    fn push_escape(&mut self, out: &mut String, multiline: bool) -> Result<(), String> {
        match self.bump() {
            Some('"') => out.push('"'),
            Some('\\') => out.push('\\'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('b') => out.push('\u{0008}'),
            Some('f') => out.push('\u{000C}'),
            Some('\n') if multiline => {
                while matches!(self.peek(), Some(' ' | '\t' | '\r' | '\n')) {
                    self.bump();
                }
            }
            Some('\r') if multiline && self.peek() == Some('\n') => {
                self.bump();
                while matches!(self.peek(), Some(' ' | '\t' | '\r' | '\n')) {
                    self.bump();
                }
            }
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => return Err("Unterminated escape in TOML string".to_owned()),
        }
        Ok(())
    }

    fn parse_string_array(&mut self) -> Result<Vec<String>, String> {
        if self.peek() != Some('[') {
            return Err("Expected `[` starting `required-features` array".to_owned());
        }
        self.bump();
        let mut items = Vec::new();
        loop {
            self.skip_ws_and_comments();
            if self.peek() == Some(']') {
                self.bump();
                return Ok(items);
            }
            items.push(self.parse_string()?);
            self.skip_ws_and_comments();
            match self.peek() {
                Some(',') => {
                    self.bump();
                }
                Some(']') => {
                    self.bump();
                    return Ok(items);
                }
                Some(ch) => {
                    return Err(format!("Unexpected `{ch}` in `required-features` array"));
                }
                None => {
                    return Err("Unterminated `required-features` array".to_owned());
                }
            }
        }
    }

    fn skip_value(&mut self) -> Result<(), String> {
        self.skip_ws_and_comments();
        match self.peek() {
            None => Err("Expected TOML value before EOF".to_owned()),
            Some('"' | '\'') => {
                let _ = self.parse_string()?;
                Ok(())
            }
            Some('[' | '{') => {
                let mut depth = 0usize;
                while let Some(ch) = self.peek() {
                    match ch {
                        '"' | '\'' => {
                            let _ = self.parse_string()?;
                        }
                        '#' => {
                            while let Some(c) = self.bump() {
                                if c == '\n' {
                                    break;
                                }
                            }
                        }
                        '[' | '{' => {
                            depth += 1;
                            self.bump();
                        }
                        ']' | '}' => {
                            self.bump();
                            depth -= 1;
                            if depth == 0 {
                                return Ok(());
                            }
                        }
                        _ => {
                            self.bump();
                        }
                    }
                }
                Err("Unterminated TOML array or inline table".to_owned())
            }
            Some(_) => {
                while let Some(ch) = self.peek() {
                    if matches!(ch, ' ' | '\t' | '\r' | '\n' | '#' | ',' | ']' | '}') {
                        break;
                    }
                    self.bump();
                }
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        parse_required_features_from_manifest, required_features_for_example, workspace_root,
    };

    #[test]
    fn live_engine_manifest_resolves_first_light_3d_and_2d_examples() {
        let root = workspace_root();
        assert_eq!(
            required_features_for_example(&root, "first_light_3d").unwrap(),
            vec!["mesh3d".to_owned()]
        );
        assert_eq!(
            required_features_for_example(&root, "clear").unwrap(),
            Vec::<String>::new()
        );
        assert_eq!(
            required_features_for_example(&root, "sprites").unwrap(),
            Vec::<String>::new()
        );
    }

    #[test]
    fn parses_multiline_arrays_comments_quotes_key_order_and_section_boundaries() {
        let manifest = r#"
[package]
name = "engine"
version.workspace = true

[features]
default = [
    # Multi-line feature list with misleading [[example]] comment
    "platform",
    "render",
]

[[example]]
# required-features appearing BEFORE name, multi-line, mixed quotes, trailing comma & comments
required-features = [
    # leading comment with [brackets]
    "a", # inline comment after first feature
    'b', # single-quoted second feature with trailing comma
] # trailing array comment
path = "examples/before_name.rs" # inline comment
name = 'before_name'

[target.'cfg(target_arch = "wasm32")'.dev-dependencies]
wasm-bindgen.workspace = true

[[example]]
name = "after_name" # comment after name
required-features = ["mesh3d", 'debug#hash', ] # hash inside quotes preserved, comment stripped

[[example]]
name = "no_required_features"
path = "examples/no_required_features.rs"

[package.metadata.other_section]
name = "not_an_example"
required-features = ["must_not_bleed"]

[[example]]
"required-features" = []
"name" = "empty_features"
"#;

        assert_eq!(
            parse_required_features_from_manifest(manifest, "before_name").unwrap(),
            vec!["a".to_owned(), "b".to_owned()]
        );
        assert_eq!(
            parse_required_features_from_manifest(manifest, "after_name").unwrap(),
            vec!["mesh3d".to_owned(), "debug#hash".to_owned()]
        );
        assert_eq!(
            parse_required_features_from_manifest(manifest, "no_required_features").unwrap(),
            Vec::<String>::new()
        );
        assert_eq!(
            parse_required_features_from_manifest(manifest, "not_an_example").unwrap(),
            Vec::<String>::new()
        );
        assert_eq!(
            parse_required_features_from_manifest(manifest, "empty_features").unwrap(),
            Vec::<String>::new()
        );
        assert_eq!(
            parse_required_features_from_manifest(manifest, "unlisted_2d_example").unwrap(),
            Vec::<String>::new()
        );
    }

    #[test]
    fn rejects_malformed_required_features_syntax() {
        let non_array = r#"
[[example]]
name = "broken"
required-features = "mesh3d"
"#;
        assert!(parse_required_features_from_manifest(non_array, "broken").is_err());

        let unclosed = r#"
[[example]]
name = "broken"
required-features = ["mesh3d"
"#;
        assert!(parse_required_features_from_manifest(unclosed, "broken").is_err());
    }
}
