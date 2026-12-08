#!/usr/bin/env python3
"""Committed Patina Phase 2 3D Milestones M2 & M3 multi-gate verification runner (`ADR-0010` §6)."""

import ast
import hashlib
import os
from pathlib import Path
import re
import shlex
import shutil
import struct
import subprocess
import sys
import tempfile
import zlib

if sys.flags.optimize:
    raise RuntimeError(
        "Refusing to run tools/m2_verify/verify_m2_gates.py under python -O / PYTHONOPTIMIZE"
    )


def ensure(condition: object, message: str) -> None:
    """Fail-closed invariant check immune to `python -O` / `PYTHONOPTIMIZE`."""
    if not condition:
        raise RuntimeError(message)


MAX_RECEIPT_BYTES = 180 * 1024
LOGGED_BYTES = 0


def emit(text: str, end: str = "\n") -> None:
    """Prints to stdout while tracking cumulative output bytes for the `< 180 KiB` receipt cap."""
    global LOGGED_BYTES
    chunk = f"{text}{end}"
    LOGGED_BYTES += len(chunk.encode("utf-8", errors="replace"))
    sys.stdout.write(chunk)
    sys.stdout.flush()


ROOT = Path(__file__).resolve().parents[2]
WORKDIR = Path(os.environ.get("PATINA_WORKDIR", "/home/ubuntu/WorkDIR")).resolve()
BASE_ENGINE_REPO = Path(
    os.environ.get("PATINA_BASE_ENGINE_REPO", str(WORKDIR / "engine"))
).resolve()

PATINA_TMPDIR = Path(
    os.environ.get("TMPDIR", "/home/ubuntu/.cache/patina-tmp")
).resolve()

TARGET_DIR = Path(
    os.environ.get("CARGO_TARGET_DIR", "/home/ubuntu/.cargo-target/p2-3d-m3")
).resolve()
BASE_WASM_TARGET_DIR = Path("/home/ubuntu/.cargo-target/p2-3d-m3-basewasm").resolve()
DOWNSTREAM_TARGET_DIR = Path("/home/ubuntu/.cargo-target/p2-3d-m3-downstream").resolve()

M2_PROOF_STRIP_PNG = Path(
    os.environ.get(
        "M2_PROOF_PNG", "/home/ubuntu/WorkDIR/engine-wt/m2_route_a2_dawn_to_dusk_strip.png"
    )
).resolve()
M3_PROOF_STRIP_PNG = Path(
    os.environ.get(
        "M3_PROOF_PNG", "/home/ubuntu/WorkDIR/engine-wt/m3_glb_hierarchy_mip_strip.png"
    )
).resolve()
WEBGL2_SMOKE_PNG = Path(
    os.environ.get(
        "M2_WEBGL2_PNG", "/home/ubuntu/WorkDIR/engine-wt/m2_webgl2_chromium_smoke.png"
    )
).resolve()
WEBGL2_SMOKE_MJS = ROOT / "tools/m2_verify/webgl2_smoke_m2.mjs"

RUN_WASI = """import { readFile } from 'node:fs/promises';
import { WASI } from 'node:wasi';
import { argv, env } from 'node:process';

const wasmPath = argv[2];
const wasmArgs = ['wasm-test', ...argv.slice(3)];
const tmpHostDir = env.TMPDIR || '/home/ubuntu/.cache/patina-tmp';
const wasi = new WASI({
  version: 'preview1',
  args: wasmArgs,
  env,
  preopens: { '/tmp': tmpHostDir },
});

const wasmBytes = await readFile(wasmPath);
const { instance } = await WebAssembly.instantiate(wasmBytes, wasi.getImportObject());
const code = wasi.start(instance);
process.exit(code ?? 0);
"""


def verify_zero_bare_asserts_in_self() -> None:
    self_path = Path(__file__).resolve()
    tree = ast.parse(self_path.read_text(encoding="utf-8"), filename=str(self_path))
    assert_nodes = [n for n in ast.walk(tree) if isinstance(n, ast.Assert)]
    ensure(
        not assert_nodes,
        f"Found {len(assert_nodes)} bare assert statement(s) in {self_path}; use ensure(...) only",
    )


def format_cmd_line(
    cmd: list[str],
    extra_env: dict[str, str] | None,
    unset_keys: list[str] | None,
) -> str:
    parts: list[str] = []
    if unset_keys:
        parts.append("env")
        for k in unset_keys:
            parts.append(f"-u {shlex.quote(k)}")
    if extra_env:
        for k, v in extra_env.items():
            parts.append(f"{k}={shlex.quote(v)}")
    parts.extend(shlex.quote(c) for c in cmd)
    return " ".join(parts)


def run_step(
    name: str,
    cmd: list[str],
    base_env: dict[str, str],
    cwd: Path = ROOT,
    extra_env: dict[str, str] | None = None,
    unset_keys: list[str] | None = None,
    expect_exit: int | None = 0,
    require_substrings: list[str] | None = None,
    require_regexes: list[str] | None = None,
    require_absent_regexes: list[str] | None = None,
    require_regex_counts: dict[str, int] | None = None,
) -> str:
    env = dict(base_env)
    if unset_keys:
        for k in unset_keys:
            env.pop(k, None)
    if extra_env:
        env.update(extra_env)
    cmd_str = format_cmd_line(cmd, extra_env, unset_keys)
    emit(f"\n>>> STEP [{name}] (cwd={cwd})")
    emit(f">>> CMD: {cmd_str}")

    collected: list[str] = []
    proc = subprocess.Popen(
        cmd,
        cwd=str(cwd),
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        bufsize=1,
    )
    if proc.stdout is None:
        raise RuntimeError(f"Failed to capture stdout pipe for step {name}")
    for line in proc.stdout:
        emit(line, end="")
        collected.append(line)
    rc = proc.wait()
    emit(f"STEP_EXIT[{name}]={rc}")
    if expect_exit is not None:
        if rc != expect_exit:
            raise RuntimeError(
                f"Step {name} expected exit code {expect_exit}, got {rc}: {cmd_str}"
            )
    elif rc == 0:
        raise RuntimeError(f"Step {name} expected non-zero exit code, got 0: {cmd_str}")

    full_out = "".join(collected)
    if require_substrings:
        for needle in require_substrings:
            ensure(
                needle in full_out,
                f"Step {name} output did not contain required marker {needle!r}",
            )
    if require_regexes:
        for pat in require_regexes:
            ensure(
                re.search(pat, full_out) is not None,
                f"Step {name} output did not match required regex {pat!r}",
            )
    if require_absent_regexes:
        for pat in require_absent_regexes:
            ensure(
                re.search(pat, full_out) is None,
                f"Step {name} output matched forbidden regex {pat!r}",
            )
    if require_regex_counts:
        for pat, expected_count in require_regex_counts.items():
            actual_count = len(re.findall(pat, full_out))
            ensure(
                actual_count == expected_count,
                f"Step {name} regex {pat!r} count {actual_count} != expected {expected_count}",
            )
    return full_out


def find_downstream_repo(workdir: Path) -> Path:
    override = os.environ.get("PATINA_DOWNSTREAM_REPO")
    if override:
        return Path(override).resolve()
    for child in sorted(workdir.iterdir()):
        cargo_toml = child / "Cargo.toml"
        if child.is_dir() and cargo_toml.is_file():
            txt = cargo_toml.read_text(encoding="utf-8", errors="ignore")
            if "../engine/crates/" in txt:
                return child.resolve()
    raise RuntimeError(f"No downstream workspace referencing ../engine/crates/ found in {workdir}")


def discover_workspace_packages(repo_dir: Path) -> tuple[list[str], str | None, dict[str, str]]:
    crates_dir = repo_dir / "crates"
    pkg_names: list[str] = []
    client_pkg: str | None = None
    mute_env: dict[str, str] = {"PATINA_MUTE": "1"}
    if crates_dir.is_dir():
        for sub in sorted(crates_dir.iterdir()):
            ct = sub / "Cargo.toml"
            if sub.is_dir() and ct.is_file():
                m = re.search(r'^name\s*=\s*"([^"]+)"', ct.read_text(encoding="utf-8"), re.M)
                if m:
                    name = m.group(1)
                    pkg_names.append(name)
                    prefix = name.split("-")[0].upper()
                    mute_env[f"{prefix}_MUTE"] = "1"
                    if name.endswith("-client"):
                        client_pkg = name
    pkg_names.sort()
    return pkg_names, client_pkg, mute_env


def decode_png_distinct_rgb5(png_path: Path) -> tuple[int, int, int]:
    png_raw = png_path.read_bytes()
    ensure(png_raw[:8] == b"\x89PNG\r\n\x1a\n", f"Invalid PNG header in {png_path}")
    pos = 8
    idat = bytearray()
    w = h = color_type = 0
    while pos < len(png_raw):
        ln = struct.unpack(">I", png_raw[pos : pos + 4])[0]
        tag = png_raw[pos + 4 : pos + 8]
        payload = png_raw[pos + 8 : pos + 8 + ln]
        pos += 12 + ln
        if tag == b"IHDR":
            w, h, _bit_depth, color_type = struct.unpack(">IIBB", payload[:10])
        elif tag == b"IDAT":
            idat.extend(payload)
    decomp = zlib.decompress(bytes(idat))
    bpp = 4 if color_type == 6 else 3
    stride = w * bpp
    prev_row = bytearray(stride)
    distinct_buckets = set()
    for y in range(h):
        f_type = decomp[y * (stride + 1)]
        row = bytearray(decomp[y * (stride + 1) + 1 : (y + 1) * (stride + 1)])
        if f_type == 1:
            for i in range(bpp, stride):
                row[i] = (row[i] + row[i - bpp]) & 0xFF
        elif f_type == 2:
            for i in range(stride):
                row[i] = (row[i] + prev_row[i]) & 0xFF
        elif f_type == 3:
            for i in range(stride):
                left = row[i - bpp] if i >= bpp else 0
                row[i] = (row[i] + ((left + prev_row[i]) >> 1)) & 0xFF
        elif f_type == 4:
            for i in range(stride):
                a = row[i - bpp] if i >= bpp else 0
                b = prev_row[i]
                c = prev_row[i - bpp] if i >= bpp else 0
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                pr = a if (pa <= pb and pa <= pc) else (b if pb <= pc else c)
                row[i] = (row[i] + pr) & 0xFF
        prev_row = row
        if y % 4 == 0:
            for x in range(0, w, 4):
                off = x * bpp
                distinct_buckets.add((row[off] >> 3, row[off + 1] >> 3, row[off + 2] >> 3))
    return w, h, len(distinct_buckets)


def main() -> None:
    verify_zero_bare_asserts_in_self()
    emit("VERIFY_RUNNER_ZERO_BARE_ASSERTS=PASS")

    PATINA_TMPDIR.mkdir(parents=True, exist_ok=True)
    ensure(
        not str(PATINA_TMPDIR).startswith("/tmp"),
        f"TMPDIR must not point inside /tmp: got {PATINA_TMPDIR}",
    )

    wasi_runner_fd, wasi_runner_str = tempfile.mkstemp(
        prefix="patina_wasi_m3_", suffix=".mjs", dir=str(PATINA_TMPDIR)
    )
    os.close(wasi_runner_fd)
    wasi_runner = Path(wasi_runner_str)
    wasi_runner.write_bytes(RUN_WASI.encode("utf-8"))

    base_env = dict(os.environ)
    base_env["PATH"] = f"/home/ubuntu/.cargo/bin:/opt/node24/bin:{base_env.get('PATH', '')}"
    base_env["CARGO_TARGET_DIR"] = str(TARGET_DIR)
    base_env["TMPDIR"] = str(PATINA_TMPDIR)
    base_env["TEMP"] = str(PATINA_TMPDIR)
    base_env["TMP"] = str(PATINA_TMPDIR)
    base_env["CARGO_TARGET_WASM32_WASIP1_RUNNER"] = f"/opt/node24/bin/node {wasi_runner}"
    base_env["PATINA_MUTE"] = "1"

    try:
        # Filtered environment & toolchain provenance banner
        filtered_keys = (
            "CARGO_TARGET_DIR",
            "TMPDIR",
            "PATINA_MUTE",
            "RUSTFLAGS",
            "REQUIRE_CLEAN_ENGINE_FOR_RECEIPT",
        )
        env_summary = " ".join(
            f"{k}={base_env.get(k, '<unset>')!r}" for k in filtered_keys
        )
        emit(f"VERIFY_FILTERED_ENV: {env_summary}")
        for tool_name, tool_cmd in [
            ("rustc", ["rustc", "-V"]),
            ("cargo", ["cargo", "-V"]),
            ("node", ["/opt/node24/bin/node", "-v"]),
            ("wasm_bindgen", ["/home/ubuntu/.cargo/bin/wasm-bindgen", "-V"]),
        ]:
            ver = (
                subprocess.check_output(tool_cmd, env=base_env, cwd=str(ROOT))
                .decode("utf-8", errors="replace")
                .strip()
            )
            emit(f"TOOL_VERSION[{tool_name}]={ver}")

        head_sha = run_step("engine_rev_parse_head", ["git", "rev-parse", "HEAD"], base_env).strip()
        status_out = run_step("engine_git_status_short", ["git", "status", "--short"], base_env).strip()
        emit(f"ENGINE_HEAD_SHA={head_sha}")
        emit(f"ENGINE_STATUS_LINES={0 if not status_out else len(status_out.splitlines())}")
        if os.environ.get("REQUIRE_CLEAN_ENGINE_FOR_RECEIPT") == "1":
            ensure(
                status_out == "",
                f"Expected clean engine worktree for receipt, got:\n{status_out}",
            )

        run_step(
            "m3_verify_tool_sha256",
            [
                "sha256sum",
                "tools/m2_verify/verify_m2_gates.py",
                "tools/m2_verify/webgl2_smoke_m2.mjs",
            ],
            base_env,
        )

        # Negative probe for `-O` / `PYTHONOPTIMIZE` guard (#1993 Item 4)
        run_step(
            "negative_probe_python_optimize_refused",
            [sys.executable, "-O", "tools/m2_verify/verify_m2_gates.py"],
            base_env,
            expect_exit=None,
            require_substrings=[
                "Refusing to run tools/m2_verify/verify_m2_gates.py under python -O / PYTHONOPTIMIZE"
            ],
        )

        # 0. LF & zero-game-name hygiene across M1/M2/M3 crates, ADR-0010, ci.yml, and tools/m2_verify.
        banned = (
            "keep" + "kin",
            "monster" + "game",
            "wen" + "dle",
            "moss" + "let",
            "kil" + "nip",
            "fizz" + "bill",
        )
        banned_hits: list[tuple[str, str]] = []
        for dirpath, dirnames, filenames in os.walk(ROOT):
            if ".git" in dirnames:
                dirnames.remove(".git")
            for fn in filenames:
                if not fn.endswith((".rs", ".toml", ".wgsl", ".md", ".py", ".mjs", ".yml")):
                    continue
                p = Path(dirpath) / fn
                raw = p.read_bytes()
                if b"\r" in raw:
                    raise RuntimeError(f"CR byte found in {p}")
                rel = p.relative_to(ROOT).as_posix()
                if rel.startswith(
                    (
                        ".github/workflows/",
                        "crates/engine_mesh/",
                        "crates/engine_render/",
                        "crates/engine_core/",
                        "crates/engine/src/",
                        "crates/engine/examples/first_light_3d.rs",
                        "docs/adr/0010",
                        "tools/m2_verify/",
                    )
                ):
                    low = raw.decode("utf-8", errors="replace").lower()
                    for b in banned:
                        if b in low:
                            banned_hits.append((rel, b))
        ensure(not banned_hits, f"Banned proper nouns found: {banned_hits}")
        emit("ENGINE_LF_AND_GAME_NAME_HYGIENE=PASS (0 CR, 0 game names)")

        # 1. Formatting & Truly Fresh Clippy (#1993 Item 2):
        #    Pre-warm third-party dependency artifacts quietly once so `cargo clean -p ...` followed
        #    by `cargo clippy` prints ONLY the fresh workspace crate checks (`Checking` / `Compiling`)
        #    instead of 150+ lines of third-party crates, keeping total receipt output < 180 KiB.
        #    Note: Cargo prints `"Compiling engine_render v0.1.0"` during `cargo clippy` because
        #    `engine_render` has a `build.rs` script and `--all-targets` / `--examples` emit a
        #    linkable `.rlib` via `clippy-driver`, whereas a stale cache hit prints neither
        #    `Checking` nor `Compiling`.
        run_step("cargo_fmt_check", ["cargo", "fmt", "--all", "--", "--check"], base_env)

        run_step(
            "prewarm_clippy_deps_native_and_wasm32",
            [
                "cargo",
                "check",
                "-q",
                "--locked",
                "-p",
                "engine_mesh",
                "-p",
                "engine_render",
                "-p",
                "engine",
                "--features",
                "engine/mesh3d,engine_render/mesh3d",
                "--all-targets",
            ],
            base_env,
        )
        run_step(
            "prewarm_clippy_deps_wasm32",
            [
                "cargo",
                "check",
                "-q",
                "--locked",
                "--target",
                "wasm32-unknown-unknown",
                "-p",
                "engine_mesh",
                "-p",
                "engine_render",
                "-p",
                "engine",
                "--features",
                "engine/mesh3d,engine_render/mesh3d",
                "--lib",
                "--examples",
            ],
            base_env,
        )

        fresh_clippy_regexes = [
            r"(Checking|Compiling) engine_mesh v0\.1\.0",
            r"(Checking|Compiling) engine_render v0\.1\.0",
            r"(Checking|Compiling) engine v0\.1\.0",
        ]

        # 1a. Native default clippy
        run_step(
            "clean_before_clippy_default_native",
            ["cargo", "clean", "-p", "engine_mesh", "-p", "engine_render", "-p", "engine"],
            base_env,
        )
        run_step(
            "clippy_default_native",
            [
                "cargo",
                "clippy",
                "--locked",
                "-p",
                "engine_mesh",
                "-p",
                "engine_render",
                "-p",
                "engine",
                "--all-targets",
                "--",
                "-D",
                "warnings",
            ],
            base_env,
            require_regexes=fresh_clippy_regexes,
        )

        # 1b. Native `mesh3d` clippy (matches new CI step in `.github/workflows/ci.yml`)
        run_step(
            "clean_before_clippy_mesh3d_native",
            ["cargo", "clean", "-p", "engine_mesh", "-p", "engine_render", "-p", "engine"],
            base_env,
        )
        run_step(
            "clippy_mesh3d_native",
            [
                "cargo",
                "clippy",
                "--locked",
                "-p",
                "engine_mesh",
                "-p",
                "engine_render",
                "-p",
                "engine",
                "--features",
                "engine/mesh3d,engine_render/mesh3d",
                "--all-targets",
                "--",
                "-D",
                "warnings",
            ],
            base_env,
            require_regexes=fresh_clippy_regexes,
        )

        # 1c. Wasm32 default clippy
        run_step(
            "clean_before_clippy_default_wasm32",
            [
                "cargo",
                "clean",
                "--target",
                "wasm32-unknown-unknown",
                "-p",
                "engine_mesh",
                "-p",
                "engine_render",
                "-p",
                "engine",
            ],
            base_env,
        )
        run_step(
            "clippy_default_wasm32",
            [
                "cargo",
                "clippy",
                "--locked",
                "--target",
                "wasm32-unknown-unknown",
                "-p",
                "engine_mesh",
                "-p",
                "engine_render",
                "-p",
                "engine",
                "--lib",
                "--examples",
                "--",
                "-D",
                "warnings",
            ],
            base_env,
            require_regexes=fresh_clippy_regexes,
        )

        # 1d. Wasm32 `mesh3d` clippy (matches new CI step in `.github/workflows/ci.yml`)
        run_step(
            "clean_before_clippy_mesh3d_wasm32",
            [
                "cargo",
                "clean",
                "--target",
                "wasm32-unknown-unknown",
                "-p",
                "engine_mesh",
                "-p",
                "engine_render",
                "-p",
                "engine",
            ],
            base_env,
        )
        run_step(
            "clippy_mesh3d_wasm32",
            [
                "cargo",
                "clippy",
                "--locked",
                "--target",
                "wasm32-unknown-unknown",
                "-p",
                "engine_mesh",
                "-p",
                "engine_render",
                "-p",
                "engine",
                "--features",
                "engine/mesh3d,engine_render/mesh3d",
                "--lib",
                "--examples",
                "--",
                "-D",
                "warnings",
            ],
            base_env,
            require_regexes=fresh_clippy_regexes,
        )

        # 2. Fresh Rustdoc (`$CARGO_TARGET_DIR/doc` deleted first + echoed `RUSTDOCFLAGS="-D warnings"`)
        run_step("clean_rustdoc_cache", ["rm", "-rf", str(TARGET_DIR / "doc")], base_env)
        run_step(
            "rustdoc_fresh_workspace_all_features",
            ["cargo", "doc", "--locked", "--no-deps", "--workspace", "--all-features"],
            base_env,
            extra_env={"RUSTDOCFLAGS": "-D warnings"},
            require_substrings=[
                "Documenting engine_mesh",
                "Documenting engine_render",
                "Documenting engine ",
            ],
        )

        # 3. Pure-CPU & WASI Tests (`world_space`, native `engine_mesh`, WASI `engine_mesh`, `engine_render --lib`, `engine` facade)
        run_step(
            "test_engine_core_world_space",
            ["cargo", "test", "-q", "--locked", "-p", "engine_core", "--lib", "world_space"],
            base_env,
            require_regexes=[r"\b0 ignored;"],
        )
        run_step(
            "test_native_engine_mesh",
            ["cargo", "test", "--locked", "-p", "engine_mesh"],
            base_env,
            require_absent_regexes=[r"\b[1-9]\d*\s+ignored;"],
            require_regexes=[r"\b0 ignored;"],
            require_substrings=[
                "glb_rejects_reused_accessor_and_bufferview_amplification_bombs_pre_read ... ok",
                "glb_multi_node_hierarchy_propagates_trs_and_single_vs_double_mirror_winding ... ok",
            ],
        )
        run_step(
            "test_wasi_engine_mesh",
            ["cargo", "test", "--locked", "--target", "wasm32-wasip1", "-p", "engine_mesh"],
            base_env,
            require_absent_regexes=[r"\b[1-9]\d*\s+ignored;"],
            require_regexes=[r"\b0 ignored;"],
            require_substrings=[
                "glb_rejects_reused_accessor_and_bufferview_amplification_bombs_pre_read ... ok",
                "glb_multi_node_hierarchy_propagates_trs_and_single_vs_double_mirror_winding ... ok",
            ],
        )
        run_step(
            "test_engine_render_lib_mesh3d",
            [
                "cargo",
                "test",
                "-q",
                "--locked",
                "-p",
                "engine_render",
                "--features",
                "mesh3d",
                "--lib",
            ],
            base_env,
            require_regexes=[r"\b0 ignored;"],
        )
        run_step(
            "test_engine_facade_default",
            ["cargo", "test", "-q", "--locked", "-p", "engine"],
            base_env,
        )
        run_step(
            "test_engine_facade_mesh3d",
            ["cargo", "test", "-q", "--locked", "-p", "engine", "--features", "mesh3d"],
            base_env,
        )

        # 4. Live Fail-Closed & `PATINA_SIMULATE_UNPINNED_FOR_TEST=1` Probes
        run_step(
            "build_gpu_2d_pin_test_binary",
            [
                "cargo",
                "test",
                "-q",
                "--locked",
                "--no-run",
                "-p",
                "engine_render",
                "--test",
                "gpu_2d_cross_build_pin",
            ],
            base_env,
            extra_env={"ENGINE_GPU_TESTS": "1"},
        )
        run_step(
            "negative_probe_fail_closed_unset_backend_env",
            [
                "cargo",
                "test",
                "-q",
                "--locked",
                "-p",
                "engine_render",
                "--test",
                "gpu_2d_cross_build_pin",
                "cross_build_2d_frame_matches_checked_in_sha256_on_vulkan_and_gl",
                "--",
                "--nocapture",
                "--test-threads=1",
            ],
            base_env,
            extra_env={"ENGINE_GPU_TESTS": "1"},
            unset_keys=["PATINA_EXPECT_GPU_BACKEND", "WGPU_BACKEND"],
            expect_exit=101,
            require_substrings=[
                "GPU test fail-closed: neither PATINA_EXPECT_GPU_BACKEND nor WGPU_BACKEND is set"
            ],
        )
        run_step(
            "negative_probe_fail_closed_live_backend_mismatch",
            [
                "cargo",
                "test",
                "-q",
                "--locked",
                "-p",
                "engine_render",
                "--test",
                "gpu_2d_cross_build_pin",
                "cross_build_2d_frame_matches_checked_in_sha256_on_vulkan_and_gl",
                "--",
                "--nocapture",
                "--test-threads=1",
            ],
            base_env,
            extra_env={
                "WGPU_BACKEND": "vulkan",
                "PATINA_EXPECT_GPU_BACKEND": "gl",
                "ENGINE_GPU_TESTS": "1",
            },
            expect_exit=101,
            require_substrings=["PATINA_EXPECT_GPU_BACKEND required Gl adapter, got Vulkan"],
        )
        # Live probe A: `PATINA_SIMULATE_UNPINNED_FOR_TEST=1` with REQUIRE unset -> exits 0 and
        # prints 2 single-space SKIP banners (`frame=canonical_d1` & `frame=frac_d2`) with
        # `digest_matches_pinned=true`!
        sim_out = run_step(
            "live_probe_simulated_unpinned_skip_banner",
            [
                "cargo",
                "test",
                "-q",
                "--locked",
                "-p",
                "engine_render",
                "--test",
                "gpu_2d_cross_build_pin",
                "--",
                "--nocapture",
                "--test-threads=1",
            ],
            base_env,
            extra_env={
                "WGPU_BACKEND": "vulkan",
                "PATINA_EXPECT_GPU_BACKEND": "vulkan",
                "PATINA_SIMULATE_UNPINNED_FOR_TEST": "1",
                "ENGINE_GPU_TESTS": "1",
            },
            unset_keys=["PATINA_REQUIRE_PINNED_SHA256"],
            require_absent_regexes=[r"\b[1-9]\d*\s+ignored;"],
            require_regexes=[r"\b0 ignored;"],
            require_regex_counts={
                r"\[gpu_2d_cross_build_pin\] SKIP exact SHA-256 digest check on unpinned adapter/driver: [^\n]+ digest_matches_pinned=true": 2,
            },
        )
        for line in sim_out.splitlines():
            if "[gpu_2d_cross_build_pin] SKIP " in line:
                ensure(
                    "  " not in line,
                    f"Simulated unpinned SKIP banner contained multi-space run: {line!r}",
                )

        # Live probe B: `PATINA_SIMULATE_UNPINNED_FOR_TEST=1` + `PATINA_REQUIRE_PINNED_SHA256=1` -> fail-closed exit 101!
        run_step(
            "negative_probe_fail_closed_simulated_unpinned_with_require",
            [
                "cargo",
                "test",
                "-q",
                "--locked",
                "-p",
                "engine_render",
                "--test",
                "gpu_2d_cross_build_pin",
                "cross_build_2d_frame_matches_checked_in_sha256_on_vulkan_and_gl",
                "--",
                "--nocapture",
                "--test-threads=1",
            ],
            base_env,
            extra_env={
                "WGPU_BACKEND": "vulkan",
                "PATINA_EXPECT_GPU_BACKEND": "vulkan",
                "PATINA_SIMULATE_UNPINNED_FOR_TEST": "1",
                "PATINA_REQUIRE_PINNED_SHA256": "1",
                "ENGINE_GPU_TESTS": "1",
            },
            expect_exit=101,
            require_substrings=[
                "PATINA_REQUIRE_PINNED_SHA256=1 required pinned Mesa llvmpipe (LLVM 21.1.8)"
            ],
        )

        # 5. Live `WGPU_BACKEND` Fallback Runs (`PATINA_EXPECT_GPU_BACKEND` unset) Across BOTH Backends
        vk_fallback_env = {
            "WGPU_BACKEND": "vulkan",
            "PATINA_REQUIRE_PINNED_SHA256": "1",
            "ENGINE_GPU_TESTS": "1",
        }
        gl_fallback_env = {
            "WGPU_BACKEND": "gl",
            "PATINA_REQUIRE_PINNED_SHA256": "1",
            "ENGINE_GPU_TESTS": "1",
            "EGL_PLATFORM": "surfaceless",
            "LIBGL_ALWAYS_SOFTWARE": "1",
        }
        run_step(
            "fallback_wgpu_backend_vulkan_gpu_2d_pin",
            [
                "cargo",
                "test",
                "-q",
                "--locked",
                "-p",
                "engine_render",
                "--test",
                "gpu_2d_cross_build_pin",
                "--",
                "--nocapture",
                "--test-threads=1",
            ],
            base_env,
            extra_env=vk_fallback_env,
            unset_keys=["PATINA_EXPECT_GPU_BACKEND"],
            require_absent_regexes=[r"\b[1-9]\d*\s+ignored;"],
            require_regexes=[r"\b0 ignored;", r"\[gpu_backend\] backend=Vulkan "],
            require_regex_counts={
                r"\[gpu_2d_cross_build_pin\] STRICT SHA-256 verified on pinned driver: frame=(?:canonical_d1|frac_d2) backend=Vulkan mesh3d=false ": 2,
            },
        )
        run_step(
            "fallback_wgpu_backend_gl_gpu_2d_pin",
            [
                "cargo",
                "test",
                "-q",
                "--locked",
                "-p",
                "engine_render",
                "--test",
                "gpu_2d_cross_build_pin",
                "--",
                "--nocapture",
                "--test-threads=1",
            ],
            base_env,
            extra_env=gl_fallback_env,
            unset_keys=["PATINA_EXPECT_GPU_BACKEND"],
            require_absent_regexes=[r"\b[1-9]\d*\s+ignored;"],
            require_regexes=[r"\b0 ignored;", r"\[gpu_backend\] backend=Gl "],
            require_regex_counts={
                r"\[gpu_2d_cross_build_pin\] STRICT SHA-256 verified on pinned driver: frame=(?:canonical_d1|frac_d2) backend=Gl mesh3d=false ": 2,
            },
        )

        # 6. Targeted `PATINA_REQUIRE_PINNED_SHA256=1` Pin Runs (`gpu_2d_cross_build_pin`, `gpu_3d_m2`,
        #    `gpu_3d_m3`) + Exact `.github/workflows/ci.yml` `gpu-tests` Steps + Full `-p engine_render --tests`
        #    Suites Across BOTH Builds & Backends
        vk_env = {
            "WGPU_BACKEND": "vulkan",
            "PATINA_EXPECT_GPU_BACKEND": "vulkan",
            "PATINA_REQUIRE_PINNED_SHA256": "1",
            "ENGINE_GPU_TESTS": "1",
        }
        gl_env = {
            "WGPU_BACKEND": "gl",
            "PATINA_EXPECT_GPU_BACKEND": "gl",
            "PATINA_REQUIRE_PINNED_SHA256": "1",
            "ENGINE_GPU_TESTS": "1",
            "EGL_PLATFORM": "surfaceless",
            "LIBGL_ALWAYS_SOFTWARE": "1",
        }
        ci_vk_env = {
            "RUSTFLAGS": "-Dwarnings",
            "ENGINE_GPU_TESTS": "1",
            "WGPU_BACKEND": "vulkan",
            "PATINA_EXPECT_GPU_BACKEND": "vulkan",
        }
        ci_gl_env = {
            "RUSTFLAGS": "-Dwarnings",
            "ENGINE_GPU_TESTS": "1",
            "WGPU_BACKEND": "gl",
            "PATINA_EXPECT_GPU_BACKEND": "gl",
            "EGL_PLATFORM": "surfaceless",
            "LIBGL_ALWAYS_SOFTWARE": "1",
        }

        # 6a. Vulkan
        run_step(
            "pin_1_gpu_2d_cross_build_pin_default_vulkan",
            [
                "cargo",
                "test",
                "--locked",
                "-p",
                "engine_render",
                "--test",
                "gpu_2d_cross_build_pin",
                "--",
                "--nocapture",
                "--test-threads=1",
            ],
            base_env,
            extra_env=vk_env,
            require_absent_regexes=[r"\b[1-9]\d*\s+ignored;"],
            require_regexes=[r"\b0 ignored;", r"\[gpu_backend\] backend=Vulkan "],
            require_regex_counts={
                r"\[gpu_2d_cross_build_pin\] STRICT SHA-256 verified on pinned driver: frame=(?:canonical_d1|frac_d2) backend=Vulkan mesh3d=false ": 2,
            },
        )
        run_step(
            "ci_step_default_4crates_show_output_vulkan",
            [
                "cargo",
                "test",
                "-q",
                "--locked",
                "-p",
                "engine_render",
                "-p",
                "engine_ui",
                "-p",
                "engine_text",
                "-p",
                "engine_tilemap",
                "--",
                "--test-threads=1",
                "--show-output",
            ],
            base_env,
            extra_env=ci_vk_env,
            require_regexes=[r"\b0 ignored;", r"\[gpu_backend\] backend=Vulkan "],
            require_regex_counts={
                r"\[gpu_2d_cross_build_pin\] STRICT SHA-256 verified on pinned driver: frame=(?:canonical_d1|frac_d2) backend=Vulkan mesh3d=false ": 2,
            },
        )
        run_step(
            "pin_2_gpu_2d_cross_build_pin_mesh3d_vulkan",
            [
                "cargo",
                "test",
                "--locked",
                "-p",
                "engine_render",
                "--features",
                "mesh3d",
                "--test",
                "gpu_2d_cross_build_pin",
                "--",
                "--nocapture",
                "--test-threads=1",
            ],
            base_env,
            extra_env=vk_env,
            require_absent_regexes=[r"\b[1-9]\d*\s+ignored;"],
            require_regexes=[r"\b0 ignored;", r"\[gpu_backend\] backend=Vulkan "],
            require_regex_counts={
                r"\[gpu_2d_cross_build_pin\] STRICT SHA-256 verified on pinned driver: frame=(?:canonical_d1|frac_d2) backend=Vulkan mesh3d=true ": 2,
            },
        )
        run_step(
            "pin_3_gpu_3d_m2_mesh3d_vulkan",
            [
                "cargo",
                "test",
                "--locked",
                "-p",
                "engine_render",
                "--features",
                "mesh3d",
                "--test",
                "gpu_3d_m2",
                "--",
                "--nocapture",
                "--test-threads=1",
            ],
            base_env,
            extra_env={**vk_env, "M2_PROOF_PNG": str(M2_PROOF_STRIP_PNG)},
            require_absent_regexes=[r"\b[1-9]\d*\s+ignored;"],
            require_regexes=[r"\b0 ignored;", r"\[gpu_backend\] backend=Vulkan "],
            require_regex_counts={
                r"\[gpu_3d_m2\] STRICT SHA-256 verified on pinned driver: backend=Vulkan ": 1,
            },
        )
        run_step(
            "pin_4_gpu_3d_m3_mesh3d_vulkan",
            [
                "cargo",
                "test",
                "--locked",
                "-p",
                "engine_render",
                "--features",
                "mesh3d",
                "--test",
                "gpu_3d_m3",
                "--",
                "--nocapture",
                "--test-threads=1",
            ],
            base_env,
            extra_env={**vk_env, "M3_PROOF_PNG": str(M3_PROOF_STRIP_PNG)},
            require_absent_regexes=[r"\b[1-9]\d*\s+ignored;"],
            require_regexes=[r"\b0 ignored;", r"\[gpu_backend\] backend=Vulkan "],
            require_regex_counts={
                r"\[gpu_3d_m3\] STRICT SHA-256 verified on pinned driver: frame=(?:canonical_d1|frac_d2) backend=Vulkan ": 2,
            },
        )
        ensure(
            M2_PROOF_STRIP_PNG.is_file() and M2_PROOF_STRIP_PNG.stat().st_size > 50_000,
            f"Missing M2 dawn-to-dusk strip PNG at {M2_PROOF_STRIP_PNG}",
        )
        ensure(
            M3_PROOF_STRIP_PNG.is_file() and M3_PROOF_STRIP_PNG.stat().st_size > 50_000,
            f"Missing M3 proof strip PNG at {M3_PROOF_STRIP_PNG}",
        )
        mw, mh, mbuckets = decode_png_distinct_rgb5(M3_PROOF_STRIP_PNG)
        emit(
            f"M3_PROOF_STRIP={M3_PROOF_STRIP_PNG} ({M3_PROOF_STRIP_PNG.stat().st_size} B, {mw}x{mh}, rgb5_buckets={mbuckets})"
        )
        ensure((mw, mh) == (1928, 360) and mbuckets >= 30, f"Invalid M3 strip {mw}x{mh} buckets={mbuckets}")

        run_step(
            "ci_step_mesh3d_show_output_vulkan",
            [
                "cargo",
                "test",
                "-q",
                "--locked",
                "-p",
                "engine_render",
                "--features",
                "mesh3d",
                "--test",
                "gpu_2d_cross_build_pin",
                "--test",
                "gpu_3d_m2",
                "--test",
                "gpu_3d_m3",
                "--",
                "--test-threads=1",
                "--show-output",
            ],
            base_env,
            extra_env=ci_vk_env,
            require_absent_regexes=[r"\b[1-9]\d*\s+ignored;"],
            require_regexes=[r"\b0 ignored;"],
            require_regex_counts={
                r"\[gpu_2d_cross_build_pin\] STRICT SHA-256 verified on pinned driver:": 2,
                r"\[gpu_3d_m2\] STRICT SHA-256 verified on pinned driver:": 1,
                r"\[gpu_3d_m3\] STRICT SHA-256 verified on pinned driver:": 2,
            },
        )
        run_step(
            "gpu_engine_render_all_tests_mesh3d_vulkan",
            [
                "cargo",
                "test",
                "-q",
                "--locked",
                "-p",
                "engine_render",
                "--features",
                "mesh3d",
                "--tests",
                "--",
                "--test-threads=1",
            ],
            base_env,
            extra_env=vk_env,
            require_regexes=[r"\b0 ignored;"],
        )

        # 6b. GL
        run_step(
            "pin_5_gpu_2d_cross_build_pin_default_gl",
            [
                "cargo",
                "test",
                "--locked",
                "-p",
                "engine_render",
                "--test",
                "gpu_2d_cross_build_pin",
                "--",
                "--nocapture",
                "--test-threads=1",
            ],
            base_env,
            extra_env=gl_env,
            require_absent_regexes=[r"\b[1-9]\d*\s+ignored;"],
            require_regexes=[r"\b0 ignored;", r"\[gpu_backend\] backend=Gl "],
            require_regex_counts={
                r"\[gpu_2d_cross_build_pin\] STRICT SHA-256 verified on pinned driver: frame=(?:canonical_d1|frac_d2) backend=Gl mesh3d=false ": 2,
            },
        )
        run_step(
            "ci_step_default_4crates_show_output_gl",
            [
                "cargo",
                "test",
                "-q",
                "--locked",
                "-p",
                "engine_render",
                "-p",
                "engine_ui",
                "-p",
                "engine_text",
                "-p",
                "engine_tilemap",
                "--",
                "--test-threads=1",
                "--show-output",
            ],
            base_env,
            extra_env=ci_gl_env,
            require_regexes=[r"\b0 ignored;", r"\[gpu_backend\] backend=Gl "],
            require_regex_counts={
                r"\[gpu_2d_cross_build_pin\] STRICT SHA-256 verified on pinned driver: frame=(?:canonical_d1|frac_d2) backend=Gl mesh3d=false ": 2,
            },
        )
        run_step(
            "pin_6_gpu_2d_cross_build_pin_mesh3d_gl",
            [
                "cargo",
                "test",
                "--locked",
                "-p",
                "engine_render",
                "--features",
                "mesh3d",
                "--test",
                "gpu_2d_cross_build_pin",
                "--",
                "--nocapture",
                "--test-threads=1",
            ],
            base_env,
            extra_env=gl_env,
            require_absent_regexes=[r"\b[1-9]\d*\s+ignored;"],
            require_regexes=[r"\b0 ignored;", r"\[gpu_backend\] backend=Gl "],
            require_regex_counts={
                r"\[gpu_2d_cross_build_pin\] STRICT SHA-256 verified on pinned driver: frame=(?:canonical_d1|frac_d2) backend=Gl mesh3d=true ": 2,
            },
        )
        run_step(
            "pin_7_gpu_3d_m2_mesh3d_gl",
            [
                "cargo",
                "test",
                "--locked",
                "-p",
                "engine_render",
                "--features",
                "mesh3d",
                "--test",
                "gpu_3d_m2",
                "--",
                "--nocapture",
                "--test-threads=1",
            ],
            base_env,
            extra_env=gl_env,
            require_absent_regexes=[r"\b[1-9]\d*\s+ignored;"],
            require_regexes=[r"\b0 ignored;", r"\[gpu_backend\] backend=Gl "],
            require_regex_counts={
                r"\[gpu_3d_m2\] STRICT SHA-256 verified on pinned driver: backend=Gl ": 1,
            },
        )
        run_step(
            "pin_8_gpu_3d_m3_mesh3d_gl",
            [
                "cargo",
                "test",
                "--locked",
                "-p",
                "engine_render",
                "--features",
                "mesh3d",
                "--test",
                "gpu_3d_m3",
                "--",
                "--nocapture",
                "--test-threads=1",
            ],
            base_env,
            extra_env=gl_env,
            require_absent_regexes=[r"\b[1-9]\d*\s+ignored;"],
            require_regexes=[r"\b0 ignored;", r"\[gpu_backend\] backend=Gl "],
            require_regex_counts={
                r"\[gpu_3d_m3\] STRICT SHA-256 verified on pinned driver: frame=(?:canonical_d1|frac_d2) backend=Gl ": 2,
            },
        )
        run_step(
            "ci_step_mesh3d_show_output_gl",
            [
                "cargo",
                "test",
                "-q",
                "--locked",
                "-p",
                "engine_render",
                "--features",
                "mesh3d",
                "--test",
                "gpu_2d_cross_build_pin",
                "--test",
                "gpu_3d_m2",
                "--test",
                "gpu_3d_m3",
                "--",
                "--test-threads=1",
                "--show-output",
            ],
            base_env,
            extra_env=ci_gl_env,
            require_absent_regexes=[r"\b[1-9]\d*\s+ignored;"],
            require_regexes=[r"\b0 ignored;"],
            require_regex_counts={
                r"\[gpu_2d_cross_build_pin\] STRICT SHA-256 verified on pinned driver:": 2,
                r"\[gpu_3d_m2\] STRICT SHA-256 verified on pinned driver:": 1,
                r"\[gpu_3d_m3\] STRICT SHA-256 verified on pinned driver:": 2,
            },
        )
        run_step(
            "gpu_engine_render_all_tests_mesh3d_gl",
            [
                "cargo",
                "test",
                "-q",
                "--locked",
                "-p",
                "engine_render",
                "--features",
                "mesh3d",
                "--tests",
                "--",
                "--test-threads=1",
            ],
            base_env,
            extra_env=gl_env,
            require_regexes=[r"\b0 ignored;"],
        )

        # 7. In-Run Default 2D `sprites.wasm` Baseline Build From `main` vs `HEAD` (`+0 B`)
        try:
            base_main_sha = run_step(
                "base_engine_rev_parse_head",
                ["git", "rev-parse", "HEAD"],
                base_env,
                cwd=BASE_ENGINE_REPO,
            ).strip()
            base_main_status = run_step(
                "base_engine_git_status_short",
                ["git", "status", "--short"],
                base_env,
                cwd=BASE_ENGINE_REPO,
            ).strip()
            ensure(
                base_main_status == "",
                f"Expected clean base engine main worktree, got:\n{base_main_status}",
            )
            run_step(
                "verify_base_main_is_ancestor_of_head",
                ["git", "merge-base", "--is-ancestor", base_main_sha, "HEAD"],
                base_env,
                cwd=ROOT,
            )

            run_step(
                "build_base_main_2d_sprites_wasm",
                [
                    "cargo",
                    "build",
                    "-q",
                    "--locked",
                    "--target",
                    "wasm32-unknown-unknown",
                    "--profile",
                    "wasm-release",
                    "-p",
                    "engine",
                    "--example",
                    "sprites",
                ],
                base_env,
                cwd=BASE_ENGINE_REPO,
                extra_env={"CARGO_TARGET_DIR": str(BASE_WASM_TARGET_DIR)},
            )
            run_step(
                "build_head_default_2d_sprites_wasm",
                [
                    "cargo",
                    "build",
                    "-q",
                    "--locked",
                    "--target",
                    "wasm32-unknown-unknown",
                    "--profile",
                    "wasm-release",
                    "-p",
                    "engine",
                    "--example",
                    "sprites",
                ],
                base_env,
                cwd=ROOT,
                extra_env={"CARGO_TARGET_DIR": str(TARGET_DIR)},
            )
            base_wasm = (
                BASE_WASM_TARGET_DIR / "wasm32-unknown-unknown/wasm-release/examples/sprites.wasm"
            )
            head_wasm = (
                TARGET_DIR / "wasm32-unknown-unknown/wasm-release/examples/sprites.wasm"
            )
            base_bytes = base_wasm.stat().st_size
            head_bytes = head_wasm.stat().st_size
            base_sha256 = hashlib.sha256(base_wasm.read_bytes()).hexdigest()
            head_sha256 = hashlib.sha256(head_wasm.read_bytes()).hexdigest()
            wasm_delta = head_bytes - base_bytes
            emit(
                f"WASM_2D_BASE_MAIN_SHA={base_main_sha} WASM_2D_BASE_BYTES={base_bytes} WASM_2D_BASE_SHA256={base_sha256}"
            )
            emit(
                f"WASM_2D_HEAD_SHA={head_sha} WASM_2D_HEAD_BYTES={head_bytes} WASM_2D_HEAD_SHA256={head_sha256}"
            )
            emit(f"WASM_2D_DELTA_BYTES={wasm_delta:+d}")
            ensure(
                wasm_delta == 0,
                f"Expected +0 B default 2D sprites.wasm delta vs {base_main_sha}, got {wasm_delta:+d}",
            )
            emit("STEP_EXIT[wasm_2d_in_run_size_delta_zero]=0")
        finally:
            shutil.rmtree(BASE_WASM_TARGET_DIR, ignore_errors=True)

        # 8. Build `first_light_3d.wasm` & Run Headless Chromium WebGL2 Runtime Smoke Test
        run_step(
            "build_first_light_3d_wasm",
            [
                "cargo",
                "build",
                "-q",
                "--locked",
                "--target",
                "wasm32-unknown-unknown",
                "--profile",
                "wasm-release",
                "-p",
                "engine",
                "--features",
                "mesh3d",
                "--example",
                "first_light_3d",
            ],
            base_env,
        )
        fl_wasm = (
            TARGET_DIR / "wasm32-unknown-unknown/wasm-release/examples/first_light_3d.wasm"
        )
        web_dir = Path(tempfile.mkdtemp(prefix="patina_m3_web_", dir=str(PATINA_TMPDIR)))
        try:
            run_step(
                "wasm_bindgen_first_light_3d",
                [
                    "/home/ubuntu/.cargo/bin/wasm-bindgen",
                    "--target",
                    "web",
                    "--no-typescript",
                    "--out-dir",
                    str(web_dir),
                    str(fl_wasm),
                ],
                base_env,
            )
            index_html = """<!doctype html>
<html>
<head>
  <meta charset="utf-8">
  <title>Patina M3 First Light WebGL2 Smoke</title>
  <style>html, body { margin: 0; padding: 0; background: #0e121c; overflow: hidden; }</style>
</head>
<body>
  <canvas id="engine-canvas" style="display:block;width:960px;height:540px;image-rendering:pixelated;"></canvas>
  <script type="module">
    import init from './first_light_3d.js';
    init().catch((err) => {
      if (!String(err).includes('Using exceptions for control flow')) {
        console.error(err);
      }
    });
  </script>
</body>
</html>
"""
            (web_dir / "index.html").write_bytes(index_html.encode("utf-8"))
            run_step(
                "headless_chromium_webgl2_smoke",
                [
                    "/opt/node24/bin/node",
                    str(WEBGL2_SMOKE_MJS),
                    str(web_dir),
                    str(WEBGL2_SMOKE_PNG),
                ],
                base_env,
                require_substrings=["backend=Some(Gl)", "WEBGL2_SMOKE_PASS=1"],
            )
            ensure(
                WEBGL2_SMOKE_PNG.is_file() and WEBGL2_SMOKE_PNG.stat().st_size > 10_000,
                f"WebGL2 smoke PNG too small at {WEBGL2_SMOKE_PNG}",
            )
            w, h, bucket_count = decode_png_distinct_rgb5(WEBGL2_SMOKE_PNG)
            emit(f"WEBGL2_PNG_DECODED={w}x{h} DISTINCT_RGB5_BUCKETS={bucket_count}")
            ensure((w, h) == (960, 540), f"Unexpected WebGL2 PNG dimensions {w}x{h}")
            ensure(
                bucket_count >= 25,
                f"Expected >= 25 distinct shaded colours in WebGL2 frame, got {bucket_count}",
            )
            emit("STEP_EXIT[webgl2_nonblank_pixel_verify]=0")
        finally:
            shutil.rmtree(web_dir, ignore_errors=True)

        # 9. Detached Read-Only Downstream Workspace CI Gate (With Echoed `git status --short`)
        downstream_repo = find_downstream_repo(WORKDIR)
        check_root = PATINA_TMPDIR / "m3-downstream-check"
        downstream_wt = check_root / downstream_repo.name
        if check_root.exists():
            subprocess.run(
                ["git", "-C", str(downstream_repo), "worktree", "remove", "--force", str(downstream_wt)],
                check=False,
            )
            shutil.rmtree(check_root, ignore_errors=True)
        check_root.mkdir(parents=True, exist_ok=True)
        (check_root / "engine").symlink_to(ROOT)

        ds_head_target = (
            subprocess.check_output(["git", "-C", str(downstream_repo), "rev-parse", "HEAD"])
            .decode()
            .strip()
        )
        subprocess.run(
            [
                "git",
                "-C",
                str(downstream_repo),
                "worktree",
                "add",
                "--detach",
                str(downstream_wt),
                ds_head_target,
            ],
            check=True,
        )
        try:
            ds_head = run_step(
                "downstream_rev_parse_head",
                ["git", "rev-parse", "HEAD"],
                base_env,
                cwd=downstream_wt,
            ).strip()
            ds_status = run_step(
                "downstream_git_status_short",
                ["git", "status", "--short"],
                base_env,
                cwd=downstream_wt,
            ).strip()
            resolved_engine = run_step(
                "downstream_sibling_engine_readlink",
                ["readlink", "-f", "../engine"],
                base_env,
                cwd=downstream_wt,
            ).strip()
            sibling_engine_sha = run_step(
                "downstream_sibling_engine_rev_parse",
                ["git", "-C", "../engine", "rev-parse", "HEAD"],
                base_env,
                cwd=downstream_wt,
            ).strip()
            sibling_engine_status = run_step(
                "downstream_sibling_engine_status_short",
                ["git", "-C", "../engine", "status", "--short"],
                base_env,
                cwd=downstream_wt,
            ).strip()

            emit(f"DOWNSTREAM_CHECK_HEAD_SHA={ds_head}")
            emit(
                f"DOWNSTREAM_WORKTREE_STATUS_LINES={0 if not ds_status else len(ds_status.splitlines())}"
            )
            emit(f"DOWNSTREAM_SIBLING_ENGINE_READLINK={resolved_engine}")
            emit(f"DOWNSTREAM_SIBLING_ENGINE_REV_PARSE={sibling_engine_sha}")
            ensure(
                ds_status == "",
                f"Expected clean detached downstream worktree, got:\n{ds_status}",
            )
            ensure(
                Path(resolved_engine) == ROOT.resolve(),
                f"readlink ../engine {resolved_engine} != {ROOT.resolve()}",
            )
            ensure(
                sibling_engine_sha == head_sha,
                f"sibling engine SHA {sibling_engine_sha} != {head_sha}",
            )
            if os.environ.get("REQUIRE_CLEAN_ENGINE_FOR_RECEIPT") == "1":
                ensure(
                    sibling_engine_status == "",
                    f"Expected clean sibling ../engine in receipt, got:\n{sibling_engine_status}",
                )

            pkg_names, client_pkg, mute_env = discover_workspace_packages(downstream_wt)
            ds_env = {"CARGO_TARGET_DIR": str(DOWNSTREAM_TARGET_DIR), **mute_env}
            fmt_cmd = ["cargo", "fmt"]
            for pkg in pkg_names:
                fmt_cmd.extend(["-p", pkg])
            fmt_cmd.extend(["--", "--check"])

            run_step("downstream_fmt_check", fmt_cmd, base_env, cwd=downstream_wt, extra_env=ds_env)
            run_step(
                "downstream_clippy_locked",
                ["cargo", "clippy", "-q", "--locked", "--workspace", "--all-targets", "--", "-D", "warnings"],
                base_env,
                cwd=downstream_wt,
                extra_env=ds_env,
            )
            run_step(
                "downstream_test_locked",
                ["cargo", "test", "-q", "--locked", "--workspace"],
                base_env,
                cwd=downstream_wt,
                extra_env=ds_env,
            )
            if client_pkg:
                run_step(
                    "downstream_wasm32_check_locked",
                    [
                        "cargo",
                        "check",
                        "-q",
                        "--locked",
                        "-p",
                        client_pkg,
                        "--target",
                        "wasm32-unknown-unknown",
                    ],
                    base_env,
                    cwd=downstream_wt,
                    extra_env=ds_env,
                )
        finally:
            subprocess.run(
                ["git", "-C", str(downstream_repo), "worktree", "remove", "--force", str(downstream_wt)],
                check=False,
            )
            shutil.rmtree(check_root, ignore_errors=True)
            shutil.rmtree(DOWNSTREAM_TARGET_DIR, ignore_errors=True)

        emit(f"VERIFY_TOTAL_OUTPUT_BYTES={LOGGED_BYTES} MAX_RECEIPT_BYTES={MAX_RECEIPT_BYTES}")
        ensure(
            LOGGED_BYTES < MAX_RECEIPT_BYTES,
            f"Verification output {LOGGED_BYTES} B exceeded < 180 KiB ({MAX_RECEIPT_BYTES} B) receipt cap!",
        )
        emit(f"\nALL_M3_GATES_PASSED=1 ENGINE_HEAD_SHA={head_sha}")
    finally:
        wasi_runner.unlink(missing_ok=True)


if __name__ == "__main__":
    main()
