#!/usr/bin/env python3
"""verify_l2_gates.py -- T-136 lighting L2a receipt (ADR-0007 amendment "L2: proxy sidecar v1 and the fit tool";
L2a addendum, art-inbox lighting_v1/L2/L2a_ADDENDUM.md, section 3). Follows the verify_m2_gates.py pattern: every
check is fail-closed (ensure), the script refuses `python -O`, works in a --no-local clone of HEAD under
PATINA_TMPDIR (never in the source tree), uses its own CARGO_TARGET_DIR, records the sha256 of every input, and
writes a receipt capped at 180 KB.

usage: python3 tools/lighting_verify/verify_l2_gates.py [--repo DIR] [--out RECEIPT.json] [--steps 1,2,...]
                                                         [--gpu] [--size] [--keepkin]
Steps (addendum 3): 1 identity; 2 Cargo.lock and the feature gate; 3 fmt and the ci.yml clippy, build and test lines;
4 the tool suite; 5 GPU binaries on vulkan and gl (--gpu); 6 xtask size-report +0 B (--size); 7 mutants; 8 gate 7
(the L0 cross-check); 9 Keepkin = baseline (--keepkin); 10 Windows evidence.  Steps 5, 6 and 9 run only when asked
(shared-runner time; never while antigravity's M6 receipt runs).
Environment: PATINA_L2_ROOT (default /home/ubuntu/WorkDIR/engine-wt/t136-l2a) holds PATINA_TMPDIR (receipt/tmp)
and CARGO_TARGET_DIR (receipt/target); PATINA_ART_INBOX (default /home/ubuntu/WorkDIR/art-inbox).
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

if sys.flags.optimize:
    raise SystemExit("verify_l2_gates: refuses python -O (ensure() must run)")

MAIN = "9a824a564b020ab5aaed2e466ca5c14f8e806a4f"
KEEPKIN = "31a6fb7f4b77134a739e8fcbabd5f46af1b7663d"
ROOT = Path(os.environ.get("PATINA_L2_ROOT", "/home/ubuntu/WorkDIR/engine-wt/t136-l2a"))
INBOX = Path(os.environ.get("PATINA_ART_INBOX", "/home/ubuntu/WorkDIR/art-inbox"))
ENGINE_SRC = Path("/home/ubuntu/WorkDIR/engine")
KEEPKIN_SRC = Path("/home/ubuntu/WorkDIR/MonsterGame")
L0 = INBOX / "lighting_v1/L0/proxies"
L2 = INBOX / "lighting_v1/L2"
KIT = INBOX / "mossbank_kit_v1"
ALLOWED_FILES = {"Cargo.toml", "Cargo.lock", ".gitattributes", "CHANGELOG.md", "docs/adr/0007-lighting-v1.md"}
ALLOWED_PREFIXES = ("tools/proxy_fit/", "tools/lighting_verify/")
TOOL_TESTS = [
    "screenfit_matches_reference_on_synthetic_objects", "building_row_helper_reproduces_rows",
    "proxy_coverage_engine", "receiver_mask_rule_matches_reference", "coloured_mask_is_rejected",
    "light_preset_assertion", "sidecar_roundtrip_and_to_light_proxy", "cli_exit_codes",
    "sha256_matches_nist_vectors", "fixtures_are_small_generic_and_provenanced",
]
TOOL_MIN_PASSED = 16
CI_LINES = [
    ["cargo", "clippy", "--workspace", "--all-targets", "--features", "net,debug,steam", "--", "-D", "warnings"],
    ["cargo", "clippy", "--locked", "-p", "engine_platform", "--all-targets", "--features", "linux-portal", "--", "-D",
     "warnings"],
    ["cargo", "clippy", "--workspace", "--lib", "--examples", "--exclude", "xtask", "--exclude", "engine_steam",
     "--target", "wasm32-unknown-unknown", "--", "-D", "warnings"],
    ["cargo", "build", "--locked", "--workspace", "--bins", "--examples", "--features", "debug"],
    ["cargo", "test", "--locked", "--workspace"],
]
GPU_LINES = [
    ["cargo", "test", "--locked", "-p", "engine_render", "-p", "engine_ui", "-p", "engine_text", "-p", "engine_tilemap",
     "--", "--test-threads=1", "--show-output"],
    ["cargo", "test", "--locked", "-p", "engine_render", "--features", "mesh3d", "--test", "gpu_2d_cross_build_pin",
     "--test", "gpu_3d_m2", "--test", "gpu_3d_m3", "--test", "gpu_3d_m4", "--test", "gpu_3d_m5", "--",
     "--test-threads=1", "--show-output"],
]

T1 = ("screenfit_reference", "screenfit_matches_reference_on_synthetic_objects")
T3 = ("screenfit_reference", "building_row_helper_reproduces_rows")
T7 = ("mask_rule", "receiver_mask_rule_matches_reference")
T8 = ("sidecar_schema", "light_preset_assertion")
T9 = ("sidecar_schema", "sidecar_roundtrip_and_to_light_proxy")
T11 = ("cli", "cli_exit_codes")
P = "tools/proxy_fit/src/"
# L2a-1 mutants (addendum 4): (id, mutation, file, old, new, occurrences, tests that must fail with exit 101)
MUTANTS = [
    ("m01", "pivot (x0 + x1) div 2", P + "sprite.rs",
     "[(b.x0 + b.x1 + 1).div_euclid(2), b.y1]", "[(b.x0 + b.x1).div_euclid(2), b.y1]", 1, [T1, T3]),
    ("m02", "opaque threshold alpha >= 8", P + "sprite.rs",
     ".map(|p| p[3] > ALPHA_OPAQUE)", ".map(|p| p[3] >= ALPHA_OPAQUE)", 1, [T1]),
    ("m03", "projection Y + H", P + "project.rs",
     "pub const CAMERA_DIR: [f32; 3] = [0.0, 1.0, 1.0];", "pub const CAMERA_DIR: [f32; 3] = [0.0, -1.0, 1.0];", 1,
     [T1, T3]),
    ("m04a", "(i) uses raw coverage", P + "screenfit.rs",
     "let eff: Vec<bool> = (0..n).map(|i| u[i] | (cr[i] & a[i])).collect();",
     "let eff: Vec<bool> = (0..n).map(|i| u[i] | cr[i]).collect();", 1, [T1]),
    ("m04b", "(iii) skipped for uncarved proxies", P + "screenfit.rs",
     "let unc = (0..n).filter(|&i| a[i] && !raw[i]).count() as u32;",
     "let unc = if carved.iter().any(|&c| c) { (0..n).filter(|&i| a[i] && !raw[i]).count() as u32 } else { 0 };",
     1, [T1]),
    ("m05", "(i) tolerance +-3", P + "screenfit.rs",
     "pass: max_abs.is_some_and(|m| f64::from(m) * s <= EDGE_LIMIT_PX),",
     "pass: max_abs.is_some_and(|m| f64::from(m) * s <= EDGE_LIMIT_PX + 1.0),", 1, [T1]),
    ("m06", "(ii) over bbox area", P + "screenfit.rs",
     "pass: !applies || f64::from(outside) <= OUTSIDE_LIMIT * op,",
     "pass: !applies || f64::from(outside) <= OUTSIDE_LIMIT * f64::from(ab.width() * ab.height()),", 1, [T1]),
    ("m09a", "rule reads G for R", P + "mask.rs", "Self::R => rgba[0],", "Self::R => rgba[1],", 1, [T7]),
    ("m09b", "mask reader >= 127", P + "mask.rs", "out.push(p[0] > 127);", "out.push(p[0] >= 127);", 1, [T7]),
    ("m10", "serde accepts preset fields", P + "sidecar.rs",
     "#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]\n#[serde(deny_unknown_fields)]\npub struct LightAnchor {",
     "#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]\npub struct LightAnchor {", 1, [T8]),
    ("m11", "the tool's part cap > 9", P + "sidecar.rs",
     "if self.proxy.len() > MAX_PARTS {", "if self.proxy.len() > MAX_PARTS + 1 {", 1, [T9, T11]),
    ("m12", "axis-x rows use y1 instead of cy", P + "rows.rs", "py + cy - g.ridge", "py + g.y1 - g.ridge", 2, [T1, T3]),
    ("m14", "attachment tolerance 1.0", P + "screenfit.rs",
     "pass: max_front.is_some_and(|m| m.abs() <= FRONT_LIMIT_PX) && not_below,",
     "pass: max_front.is_some_and(|m| m.abs() <= 1.0) && not_below,", 1, [T1]),
    ("m15", "lowest-row clause dropped", P + "screenfit.rs",
     "let not_below = lowest.is_none_or(|l| l <= foot);", "let not_below = lowest.is_none_or(|_| true);", 1, [T1]),
    ("m16", "depth from the apex row", P + "rows.rs",
     "let depth = (rows.wall_base - rows.back_ridge) - ridge;", "let depth = (rows.wall_base - rows.apex) - ridge;",
     1, [T3]),
]

RECEIPT = {"tool": "verify_l2_gates.py", "steps": {}, "inputs": {}}


def ensure(cond, what):
    if not cond:
        RECEIPT["failed"] = str(what)
        raise SystemExit("verify_l2_gates: FAILED: " + str(what))


def sha(p: Path) -> str:
    return hashlib.sha256(Path(p).read_bytes()).hexdigest()


def note_input(p: Path):
    RECEIPT["inputs"][str(p)] = sha(p)


def run(cmd, cwd, env=None, log=None, check=False):
    t0 = time.time()
    r = subprocess.run(cmd, cwd=cwd, env=env, capture_output=True, text=True)
    out = r.stdout + r.stderr
    if log is not None:
        Path(log).write_text("+ " + " ".join(cmd) + "\n" + out, encoding="utf-8")
    if check:
        ensure(r.returncode == 0, (" ".join(cmd), r.returncode, out[-3000:]))
    return r.returncode, out, round(time.time() - t0, 1)


def git(repo, *args):
    rc, out, _ = run(["git", "-C", str(repo), *args], cwd=repo)
    ensure(rc == 0, ("git", args, out[-500:]))
    return out.strip()


def cargo_env(target):
    env = dict(os.environ)
    env["PATH"] = str(Path.home() / ".cargo/bin") + os.pathsep + env.get("PATH", "")
    env["CARGO_TARGET_DIR"] = str(target)
    env["CARGO_TERM_COLOR"] = "never"
    env.pop("RUSTFLAGS", None)
    return env


def test_totals(out):
    tot = {"passed": 0, "failed": 0, "ignored": 0, "binaries": 0}
    for m in re.finditer(r"test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored", out):
        tot["passed"] += int(m.group(1))
        tot["failed"] += int(m.group(2))
        tot["ignored"] += int(m.group(3))
        tot["binaries"] += 1
    return tot


def clone(src, dst, rev):
    if dst.exists():
        shutil.rmtree(dst)
    run(["git", "clone", "-q", "--no-local", str(src), str(dst)], cwd=dst.parent, check=True)
    git(dst, "checkout", "-q", "--detach", rev)
    return dst


# ----------------------------------------------------------------------------------------------- steps
def step1_identity(repo, tmp):
    head = git(repo, "rev-parse", "HEAD")
    status = git(repo, "status", "--porcelain", "--untracked-files=all")
    ensure(status == "", ("source tree not clean", status[:500]))
    changed = git(repo, "diff", "--name-only", MAIN, "HEAD").splitlines()
    bad = [p for p in changed if p not in ALLOWED_FILES and not p.startswith(ALLOWED_PREFIXES)]
    ensure(not bad, ("paths outside the allowed list", bad))
    ensure(git(repo, "diff", "--stat", MAIN, "HEAD", "--", "crates") == "", "crates/ changed")
    ensure(git(repo, "merge-base", MAIN, "HEAD") == MAIN, "HEAD does not descend from 9a824a5")
    c = clone(repo, tmp / "head", head)
    return {"head": head, "base": MAIN, "changed_paths": changed, "crates_diff": "empty", "clone": str(c)}


def step2_lock_features(head_clone, tmp):
    lock = git(head_clone, "diff", MAIN, "HEAD", "--", "Cargo.lock")
    minus = [l for l in lock.splitlines() if l.startswith("-") and not l.startswith("---")]
    names = re.findall(r'^\+name = "([^"]+)"', lock, re.M)
    ensure(minus == [] and names == ["patina_proxy_fit"], ("Cargo.lock diff", minus[:5], names))
    base = clone(ENGINE_SRC, tmp / "base", MAIN)
    env = cargo_env(tmp / "unused-target")

    def tree(c, fmt):
        args = ["cargo", "tree", "--locked", "--workspace", "--target", "all"]
        args += ["-e", "normal,build,dev", "--prefix", "none", "--format", "{p} [{f}]"] if fmt else \
            ["-e", "features", "--prefix", "none"]
        rc, out, _ = run(args, cwd=c, env=env)
        ensure(rc == 0, ("cargo tree", out[-500:]))
        return sorted(set(l.replace(str(c), "<root>") for l in out.splitlines() if l.strip()))

    res = {}
    for fmt, key in ((True, "packages_features"), (False, "feature_edges")):
        b, h = tree(base, fmt), tree(head_clone, fmt)
        hm = [l for l in h if "patina_proxy_fit" not in l]
        ensure(b == hm, (key, sorted(set(b) ^ set(hm))[:20]))
        res[key] = {"base_lines": len(b), "head_lines": len(h), "added": sorted(set(h) - set(hm))}
    return {"lock_added": names, "lock_removed_lines": 0, **res, "base_clone": str(base)}


def step3_ci(head_clone, tmp, logs):
    env = cargo_env(ROOT / "receipt/target-ci")
    env["RUSTFLAGS"] = "-D warnings"
    rc, out, secs = run(["cargo", "fmt", "--all", "--", "--check"], cwd=head_clone, env=env, log=logs / "fmt.log")
    ensure(rc == 0, ("fmt", out[-1000:]))
    lines = [{"cmd": "cargo fmt --all -- --check", "exit": rc, "seconds": secs}]
    for i, cmd in enumerate(CI_LINES):
        rc, out, secs = run(cmd, cwd=head_clone, env=env, log=logs / f"ci_{i}.log")
        ensure(rc == 0, (" ".join(cmd), out[-3000:]))
        e = {"cmd": " ".join(cmd), "exit": rc, "seconds": secs}
        if cmd[1] == "test":
            e["totals"] = test_totals(out)
            ensure(e["totals"]["failed"] == 0 and e["totals"]["passed"] > 0, ("workspace tests", e["totals"]))
        lines.append(e)
    # ignored tests: HEAD's set equals 9a824a5's
    sets = {}
    for name, c in (("head", head_clone), ("base", tmp / "base")):
        rc, out, _ = run(["cargo", "test", "--locked", "--workspace", "--", "--list", "--ignored"], cwd=c, env=env,
                         log=logs / f"ignored_{name}.log")
        ensure(rc == 0, ("ignored list", name, out[-1000:]))
        sets[name] = sorted(set(l.split(": test")[0] for l in out.splitlines() if l.endswith(": test")))
    ensure(sets["head"] == sets["base"], ("ignored sets differ", sorted(set(sets["head"]) ^ set(sets["base"]))[:20]))
    return {"lines": lines, "ignored_tests": len(sets["head"]), "ignored_equal_to_base": True}


def step4_tool_suite(head_clone, logs):
    env = cargo_env(ROOT / "receipt/target-ci")
    env["RUSTFLAGS"] = "-D warnings"
    rc, out, secs = run(["cargo", "test", "--locked", "-p", "patina_proxy_fit"], cwd=head_clone, env=env,
                        log=logs / "tool_suite.log")
    ensure(rc == 0, ("tool suite", out[-3000:]))
    tot = test_totals(out)
    ok = {n: bool(re.search(r"^test " + re.escape(n) + r" \.\.\. ok$", out, re.M)) for n in TOOL_TESTS}
    ensure(all(ok.values()), ("required tool tests", [n for n, v in ok.items() if not v]))
    ensure(tot["passed"] >= TOOL_MIN_PASSED and tot["failed"] == 0 and tot["ignored"] == 0, ("tool totals", tot))
    return {"totals": tot, "required": ok, "seconds": secs}


def step5_gpu(head_clone, logs):
    out_all = {}
    for backend in ("vulkan", "gl"):
        env = cargo_env(ROOT / "receipt/target-gpu")
        env.update({"ENGINE_GPU_TESTS": "1", "WGPU_BACKEND": backend, "PATINA_EXPECT_GPU_BACKEND": backend,
                    "PATINA_REQUIRE_PINNED_SHA256": "1"})
        if backend == "gl":
            env.update({"EGL_PLATFORM": "surfaceless", "LIBGL_ALWAYS_SOFTWARE": "1"})
        res = []
        for i, cmd in enumerate(GPU_LINES):
            rc, out, secs = run(cmd, cwd=head_clone, env=env, log=logs / f"gpu_{backend}_{i}.log")
            tot = test_totals(out)
            ensure(rc == 0 and tot["failed"] == 0, ("gpu", backend, " ".join(cmd), out[-3000:]))
            res.append({"cmd": " ".join(cmd), "exit": rc, "totals": tot, "seconds": secs})
        out_all[backend] = res
    return out_all


def step6_size(head_clone, tmp, logs):
    env = cargo_env(ROOT / "receipt/target-size")
    reps = {}
    for name, c in (("head", head_clone), ("base", tmp / "base")):
        rc, out, secs = run(["cargo", "run", "--locked", "-p", "xtask", "--", "size-report", "--release"], cwd=c,
                            env=env, log=logs / f"size_{name}.log")
        ensure(rc == 0, ("size-report", name, out[-2000:]))
        reps[name] = [l for l in out.splitlines() if "sprites" in l or ".wasm" in l]
    ensure(reps["head"] == reps["base"], ("size-report differs", reps))
    return {"lines": reps["head"], "equal_to_base": True}


def step7_mutants(head_clone, logs):
    src = head_clone.parent / "mutants"
    if src.exists():
        shutil.rmtree(src)
    clone(head_clone, src, git(head_clone, "rev-parse", "HEAD"))
    env = cargo_env(ROOT / "receipt/target-mut")
    rc, out, _ = run(["cargo", "test", "--locked", "-q", "-p", "patina_proxy_fit"], cwd=src, env=env)
    ensure(rc == 0, ("unmutated suite", out[-2000:]))
    results = []
    for mid, what, rel, old, new, count, tests in MUTANTS:
        f = src / rel
        text = f.read_text(encoding="utf-8")
        ensure(text.count(old) == count, (mid, "mutation site", text.count(old)))
        f.write_text(text.replace(old, new), encoding="utf-8", newline="\n")
        try:
            runs = []
            for tf, name in tests:
                rc, out, secs = run(["cargo", "test", "--locked", "-q", "-p", "patina_proxy_fit", "--test", tf, name,
                                     "--", "--exact"], cwd=src, env=env, log=logs / f"mutant_{mid}_{tf}.log")
                runs.append({"test": f"{tf}::{name}", "exit": rc, "seconds": secs})
        finally:
            f.write_text(text, encoding="utf-8", newline="\n")
        killed = all(r["exit"] == 101 for r in runs)
        results.append({"id": mid, "mutation": what, "runs": runs, "killed": killed})
    ensure(all(r["killed"] for r in results), ("surviving mutants", [r["id"] for r in results if not r["killed"]]))
    rc, out, _ = run(["cargo", "test", "--locked", "-q", "-p", "patina_proxy_fit"], cwd=src, env=env)
    ensure(rc == 0, "restored suite")
    return {"mutants": results, "all_killed": True}


def step8_gate7(head_clone, tmp, logs):
    inputs = json.loads((L2 / "inputs/l0_inputs.json").read_text(encoding="utf-8"))["objects"]
    for p in (L0 / "proxies_reference.json", L0 / "screenfit.json", L0 / "receiver_mask_willow_tree.png",
              KIT / "kit_index.json", L2 / "inputs/scale_char.png", L2 / "inputs/l0_inputs.json",
              L2 / "inputs/l0_light_presets.json"):
        note_input(p)
    ensure(sha(L0 / "proxies_reference.json") == "504294fb126295cf3e8ab587dee81598312d039a568da65e01b16140dd572c69",
           "r2 hash")
    w = tmp / "gate7"
    if w.exists():
        shutil.rmtree(w)
    (w / "art").mkdir(parents=True)
    (w / "lighting_l0/proxies").mkdir(parents=True)
    idx = json.loads((KIT / "kit_index.json").read_text(encoding="utf-8"))["objects"]
    for name, e in inputs.items():
        src = KIT / e["file"] if e["kit_name"] else L2 / "inputs/scale_char.png"
        data = src.read_bytes()
        ensure(hashlib.sha256(data).hexdigest() == e["sha256"], ("image hash", name))
        if e["kit_name"]:
            ensure(idx[e["kit_name"]]["sha256"] == e["sha256"], ("kit index hash", name))
        dst = w / "art" / e["file"]
        dst.parent.mkdir(parents=True, exist_ok=True)
        dst.write_bytes(data)
    shutil.copy(L0 / "receiver_mask_willow_tree.png", w / "lighting_l0/proxies/")
    env = cargo_env(ROOT / "receipt/target-ci")
    env["RUSTFLAGS"] = "-D warnings"
    run(["cargo", "build", "--locked", "-q", "-p", "patina_proxy_fit", "--bin", "patina-proxy-fit"], cwd=head_clone,
        env=env, check=True)
    binp = ROOT / "receipt/target-ci/debug/patina-proxy-fit"
    char = sha(L2 / "inputs/scale_char.png")
    rc, out, _ = run([str(binp), "import-r2", "--r2", str(L0 / "proxies_reference.json"), "--kit-index",
                      str(KIT / "kit_index.json"), "--art-root", str(w / "art"), "--extra",
                      f"traveller=scale_char.png:{char}", "--presets", str(L2 / "inputs/l0_light_presets.json"),
                      "--screenfit", str(L0 / "screenfit.json"), "--out", str(w / "l0.lighting.json")],
                     cwd=w, log=logs / "gate7_import.log")
    ensure(rc == 0, ("import-r2", out[-2000:]))
    rc, out, _ = run([str(binp), "check", str(w / "l0.lighting.json"), "--art-root", str(w / "art"), "--presets",
                      str(L2 / "inputs/l0_light_presets.json"), "--expect", str(L0 / "screenfit.json"), "--report",
                      str(w / "report.json")], cwd=w, log=logs / "gate7_check.log")
    ensure(rc == 0, ("check --expect", out[-3000:]))
    rep = json.loads((w / "report.json").read_text(encoding="utf-8"))
    l0 = json.loads((L0 / "screenfit.json").read_text(encoding="utf-8"))
    ensure(rep["all_pass"] and l0["all_pass"] and set(rep["objects"]) == set(l0["objects"]) and len(l0["objects"]) == 18,
           "18 objects, all pass")
    table = []
    for n, want in l0["objects"].items():
        o = rep["objects"][n]
        e = inputs[n]
        dec = o["decoded_rgba_sha256"] == e["decoded_rgba_sha256"]
        if e.get("crop_to_bbox"):
            dec = dec and o.get("cropped_rgba_sha256") == e["cropped_rgba_sha256"]
        ensure(dec and not o["failures"], ("gate 7 object", n, o["failures"]))
        g = lambda d, *k: (None if d is None else (d.get(k[0]) if len(k) == 1 else g(d.get(k[0]), *k[1:])))  # noqa
        table.append({"object": n, "caster": want["caster"], "pass": o["pass"], "decoded_rgba_equal": dec,
                      "i_diffs": g(o, "i_bbox", "edge_diffs"), "ii": g(o, "ii_outside", "uncarved_px_outside_art"),
                      "iii": g(o, "iii_uncovered", "art_px_covered_by_no_part"),
                      "front": g(o, "attachment", "max_front_y"), "iv": bool(o.get("iv_building_rows")),
                      "mask_inside": o.get("mask_inside")})
    ensure(rep["objects"]["willow_tree"].get("mask_inside") == 1777, "willow mask 1,777 inside texels")
    side = json.loads((w / "l0.lighting.json").read_text(encoding="utf-8"))
    return {"objects": table, "all_pass": True, "sidecar_sha256": sha(w / "l0.lighting.json"),
            "sidecar_source": side["source"]}


def step9_keepkin(head_clone, tmp, logs):
    k = tmp / "keepkin"
    if k.exists():
        shutil.rmtree(k)
    k.mkdir()
    clone(KEEPKIN_SRC, k / "MonsterGame", KEEPKIN)
    clone(head_clone, k / "engine", git(head_clone, "rev-parse", "HEAD"))
    for d in ("xdg-config", "xdg-data", "tmp"):
        (k / d).mkdir()
    env = cargo_env(ROOT / "receipt/target-keepkin")
    env.update({"XDG_CONFIG_HOME": str(k / "xdg-config"), "XDG_DATA_HOME": str(k / "xdg-data"),
                "TMPDIR": str(k / "tmp"), "CARGO_BUILD_JOBS": "8", "CARGO_INCREMENTAL": "0"})
    for v in ("APPDATA", "LOCALAPPDATA", "CARGO_ENCODED_RUSTFLAGS"):
        env.pop(v, None)
    cmds = {
        "fmt": ["cargo", "fmt", "-p", "keepkin-client", "-p", "keepkin-server", "-p", "keepkin-shared", "--", "--check"],
        "clippy_ws": ["cargo", "clippy", "--locked", "--workspace", "--all-targets", "--", "-D", "warnings"],
        "clippy_pins": ["cargo", "clippy", "--locked", "-p", "keepkin-client", "--features", "debug-pins",
                        "--all-targets", "--", "-D", "warnings"],
        "test_ws": ["cargo", "test", "--locked", "--workspace"],
        "test_pins": ["cargo", "test", "--locked", "-p", "keepkin-client", "--features", "debug-pins", "--all-targets"],
        "wasm32": ["cargo", "check", "--locked", "-p", "keepkin-client", "--target", "wasm32-unknown-unknown"],
    }
    baseline = {"test_ws": {"passed": 438, "failed": 0, "ignored": 10, "binaries": 52},
                "test_pins": {"passed": 321, "failed": 0, "ignored": 10, "binaries": 30}}
    res = {}
    for name, cmd in cmds.items():
        rc, out, secs = run(["nice", "-n", "19", *cmd], cwd=k / "MonsterGame", env=env, log=logs / f"keepkin_{name}.log")
        ensure(rc == 0, ("keepkin", name, out[-3000:]))
        res[name] = {"exit": rc, "seconds": secs}
        if name in baseline:
            tot = test_totals(out)
            ensure(tot == baseline[name], ("keepkin totals differ from the 9a824a5 baseline", name, tot))
            res[name]["totals"] = tot
    ensure(git(k / "MonsterGame", "status", "--porcelain") == "", "keepkin clone stayed clean")
    return {"keepkin": KEEPKIN, "results": res, "equal_to_baseline": True}


def step10_windows(head):
    p = L2 / "reports" / f"windows_test_{head[:7]}.txt"
    ensure(p.exists(), ("windows evidence missing", str(p)))
    note_input(p)
    t = p.read_text(encoding="utf-8", errors="replace")
    ensure(head in t, "windows evidence names the commit")
    tot = test_totals(t)
    ensure(tot["failed"] == 0 and tot["passed"] >= TOOL_MIN_PASSED, ("windows totals", tot))
    for n in TOOL_TESTS:
        ensure(re.search(r"test " + re.escape(n) + r" \.\.\. ok", t), ("windows test", n))
    return {"file": str(p), "totals": tot}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--repo", default=str(ROOT / "engine"))
    ap.add_argument("--out", default=None)
    ap.add_argument("--steps", default="1,2,3,4,5,6,7,8,9,10")
    ap.add_argument("--gpu", action="store_true")
    ap.add_argument("--size", action="store_true")
    ap.add_argument("--keepkin", action="store_true")
    a = ap.parse_args()
    steps = {int(s) for s in a.steps.split(",") if s}
    tmp = Path(os.environ.get("PATINA_TMPDIR", str(ROOT / "receipt/tmp")))
    ensure(str(tmp).startswith(str(ROOT)), "PATINA_TMPDIR must be inside the L2a root")
    tmp.mkdir(parents=True, exist_ok=True)
    logs = tmp / "logs"
    logs.mkdir(exist_ok=True)
    repo = Path(a.repo)
    RECEIPT["started_utc"] = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
    RECEIPT["cargo"] = run(["cargo", "--version"], cwd=repo, env=cargo_env(tmp))[1].strip()
    note_input(Path(__file__))
    out_path = Path(a.out) if a.out else None
    try:
        s1 = step1_identity(repo, tmp)
        RECEIPT["steps"]["1_identity"] = s1
        hc = Path(s1["clone"])
        if 2 in steps:
            RECEIPT["steps"]["2_lock_features"] = step2_lock_features(hc, tmp)
        if 3 in steps:
            ensure(2 in steps, "step 3 needs step 2's base clone")
            RECEIPT["steps"]["3_ci"] = step3_ci(hc, tmp, logs)
        if 4 in steps:
            RECEIPT["steps"]["4_tool_suite"] = step4_tool_suite(hc, logs)
        RECEIPT["steps"]["5_gpu"] = step5_gpu(hc, logs) if (5 in steps and a.gpu) else "not run (--gpu)"
        if 6 in steps and a.size:
            ensure(2 in steps, "step 6 needs step 2's base clone")
            RECEIPT["steps"]["6_size"] = step6_size(hc, tmp, logs)
        else:
            RECEIPT["steps"]["6_size"] = "not run (--size)"
        if 7 in steps:
            RECEIPT["steps"]["7_mutants"] = step7_mutants(hc, logs)
        if 8 in steps:
            RECEIPT["steps"]["8_gate7"] = step8_gate7(hc, tmp, logs)
        RECEIPT["steps"]["9_keepkin"] = step9_keepkin(hc, tmp, logs) if (9 in steps and a.keepkin) \
            else "not run (--keepkin)"
        if 10 in steps:
            RECEIPT["steps"]["10_windows"] = step10_windows(s1["head"])
        RECEIPT["result"] = "pass"
    finally:
        RECEIPT["finished_utc"] = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
        RECEIPT.setdefault("result", "FAIL")
        text = json.dumps(RECEIPT, indent=1) + "\n"
        if len(text.encode("utf-8")) > 180 * 1024:
            RECEIPT["steps"] = {k: (v if len(json.dumps(v)) < 20000 else "truncated") for k, v in RECEIPT["steps"].items()}
            text = json.dumps(RECEIPT, indent=1) + "\n"
        if out_path:
            out_path.write_text(text, encoding="utf-8")
        print(text[-4000:])


if __name__ == "__main__":
    main()
