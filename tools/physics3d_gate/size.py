"""Measure the 3D rigid-body gate module for the web: rapier3d 0.36.1, parry3d, Patina's
boundary and the gate scene, with std and alloc, as one bare wasm32 module, using the shared
Cargo target. It is an upper bound on what 3D loose-piece physics adds to a web export, which
already carries std and alloc. Brotli quality 11, window 22, like tools/dynamics_verify/size.py."""
import json
import os
from pathlib import Path
import subprocess

root = Path(__file__).resolve().parents[2]
target = Path(os.environ.get("CARGO_TARGET_DIR", root / "target")).resolve()
# The 2D export budget (docs/dynamics-spike.md) and the measured depot with 2D dynamics.
BUDGET_BROTLI = 5_000_000
DEPOT_WITH_2D_BROTLI = 1_351_379
stats = {}
for label, strip in [("names_kept", "none"), ("stripped", "symbols")]:
    env = {**os.environ, "CARGO_TARGET_DIR": str(target), "CARGO_PROFILE_WASM_RELEASE_STRIP": strip}
    subprocess.run(["cargo", "build", "--offline", "--locked", "-p", "engine_physics_rapier3d",
                    "--features", "solver", "--example", "gate_wasm", "--target", "wasm32-unknown-unknown",
                    "--profile", "wasm-release"], cwd=root, env=env, check=True)
    wasm = target / "wasm32-unknown-unknown/wasm-release/examples/gate_wasm.wasm"
    compress = """const {brotliCompressSync,constants}=require('node:zlib');
      const bytes=require('node:fs').readFileSync(process.argv[1]);
      process.stdout.write(String(brotliCompressSync(bytes,{params:{[constants.BROTLI_PARAM_QUALITY]:11,
      [constants.BROTLI_PARAM_LGWIN]:22}}).length));"""
    zipped = int(subprocess.check_output(["node", "-e", compress, str(wasm)]))
    stats[label] = {"wasm_bytes": wasm.stat().st_size, "brotli_bytes": zipped}
stats["depot_with_2d_and_3d_brotli_upper_bound"] = DEPOT_WITH_2D_BROTLI + stats["stripped"]["brotli_bytes"]
print(json.dumps(stats, indent=2))
if stats["depot_with_2d_and_3d_brotli_upper_bound"] > BUDGET_BROTLI:
    raise SystemExit("2D and 3D dynamics together exceed the 5 MB export budget")
