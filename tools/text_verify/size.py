"""Compare the same lending counter with bitmap and shaped text. Uses the repo target directory."""
from pathlib import Path
import os
import shutil
import subprocess
import json

root = Path(__file__).resolve().parents[2]
target = Path(os.environ.get("CARGO_TARGET_DIR", root / "target")).resolve()
project = target / "text-size"
project.mkdir(parents=True, exist_ok=True)
(project / "Cargo.toml").write_text(f"""
[package]
name = "patina-text-size"
version = "0.0.0"
edition = "2024"

[workspace]

[features]
modern-text = ["engine/modern-text"]

[dependencies]
engine = {{ path = {json.dumps(str(root / 'crates/engine'))}, features = ["i18n", "accessibility"] }}

[[bin]]
name = "lending_counter"
path = {json.dumps(str(root / 'crates/engine/examples/polyglot_menu.rs'))}

[profile.wasm-release]
inherits = "release"
opt-level = "s"
lto = true
codegen-units = 1
strip = "none"
""")
shutil.copyfile(root / "Cargo.lock", project / "Cargo.lock")
env = {**os.environ, "CARGO_TARGET_DIR": str(target)}
stats = {}
for label, flags in [("bitmap", []), ("modern", ["--features", "modern-text"])]:
    subprocess.run(["cargo", "build", "--offline", "--manifest-path", str(project / "Cargo.toml"),
                    "--profile", "wasm-release", "--target", "wasm32-unknown-unknown", *flags], env=env, check=True)
    wasm = target / "wasm32-unknown-unknown/wasm-release/lending_counter.wasm"
    out = project / label
    subprocess.run(["wasm-bindgen", "--target", "web", "--out-dir", str(out), str(wasm)], check=True)
    bound = out / "lending_counter_bg.wasm"
    # Match Cargo xtask's optional wasm-opt and Brotli quality/window settings.
    if shutil.which("wasm-opt"):
        opt = out / "optimized.wasm"
        subprocess.run(["wasm-opt", "-Oz", "--enable-bulk-memory", "--enable-nontrapping-float-to-int",
                        "--enable-sign-ext", "--enable-mutable-globals", str(bound), "-o", str(opt)], check=True)
        opt.replace(bound)
    compress = """const {brotliCompressSync,constants}=require('node:zlib');
      const bytes=require('node:fs').readFileSync(process.argv[1]);
      process.stdout.write(String(brotliCompressSync(bytes,{params:{[constants.BROTLI_PARAM_QUALITY]:11,
      [constants.BROTLI_PARAM_LGWIN]:22}}).length));"""
    zipped = int(subprocess.check_output(["node", "-e", compress, str(bound)]))
    stats[label] = {"wasm_bytes": bound.stat().st_size, "brotli_bytes": zipped}
stats["brotli_delta"] = stats["modern"]["brotli_bytes"] - stats["bitmap"]["brotli_bytes"]
print(json.dumps(stats, indent=2))
