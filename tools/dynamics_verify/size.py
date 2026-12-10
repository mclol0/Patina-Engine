"""Measure the same depot with and without optional dynamics, using the shared Cargo target."""
import json
import os
from pathlib import Path
import shutil
import subprocess

root = Path(__file__).resolve().parents[2]
target = Path(os.environ.get("CARGO_TARGET_DIR", root / "target")).resolve()
project = target / "dynamics-size"
project.mkdir(exist_ok=True)
(project / "Cargo.toml").write_text(f"""
[package]
name = "patina-dynamics-size"
version = "0.0.0"
edition = "2024"
[workspace]
[features]
dynamic-physics = ["engine/dynamic-physics"]
[dependencies]
engine = {{ path = {json.dumps(str(root / 'crates/engine'))} }}
serde_json = "1"
[[bin]]
name = "dynamics_depot"
path = {json.dumps(str(root / 'crates/engine/examples/dynamics_depot.rs'))}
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
for label, flags in [("kinematic", []), ("dynamic", ["--features", "dynamic-physics"])]:
    subprocess.run(["cargo", "build", "--offline", "--manifest-path", str(project / "Cargo.toml"),
                    "--profile", "wasm-release", "--target", "wasm32-unknown-unknown", *flags], env=env, check=True)
    wasm = target / "wasm32-unknown-unknown/wasm-release/dynamics_depot.wasm"
    out = project / label
    subprocess.run(["wasm-bindgen", "--target", "web", "--out-dir", str(out), str(wasm)], check=True)
    binary = out / "dynamics_depot_bg.wasm"
    if shutil.which("wasm-opt"):
        opt = out / "optimized.wasm"
        subprocess.run(["wasm-opt", "-Oz", "--enable-bulk-memory", "--enable-nontrapping-float-to-int",
                        "--enable-sign-ext", "--enable-mutable-globals", str(binary), "-o", str(opt)], check=True)
        opt.replace(binary)
    compress = """const {brotliCompressSync,constants}=require('node:zlib');
      const bytes=require('node:fs').readFileSync(process.argv[1]);
      process.stdout.write(String(brotliCompressSync(bytes,{params:{[constants.BROTLI_PARAM_QUALITY]:11,
      [constants.BROTLI_PARAM_LGWIN]:22}}).length));"""
    zipped = int(subprocess.check_output(["node", "-e", compress, str(binary)]))
    stats[label] = {"wasm_bytes": binary.stat().st_size, "brotli_bytes": zipped}
stats["brotli_delta"] = stats["dynamic"]["brotli_bytes"] - stats["kinematic"]["brotli_bytes"]
print(json.dumps(stats, indent=2))
if stats["dynamic"]["brotli_bytes"] > 5_000_000:
    raise SystemExit("Optional dynamics exceeds the 5 MB export budget")
