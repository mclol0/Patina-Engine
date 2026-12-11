#!/usr/bin/env python3
"""Run the Browser 2D verify scripts across Playwright engines and both wgpu browser backends.

The example list comes from .github/workflows/browser-2d.yml so CI and this runner cannot drift.
Each run is classified as pass, unavailable (WebGPU requested, but the engine selected GL because
the browser offered no usable WebGPU adapter) or fail. Results go to <out>/matrix.json and
<out>/matrix.md.
"""
import argparse
import json
import os
import re
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
WORKFLOW = ROOT / ".github/workflows/browser-2d.yml"
# Needs an export through patina-mcp before its bundle exists; see the workflow step.
NEEDS_EXPORT = {"authored_scene"}
# These scripts drive IME composition or read the accessibility tree through the Chrome DevTools
# Protocol, which Playwright offers only for Chromium.
CHROMIUM_ONLY = {"polyglot_menu": "IME composition via CDP", "harbor_menu": "accessibility tree via CDP"}


def matrix_entries():
    text = WORKFLOW.read_text()
    pairs = re.findall(r"- example: (\S+)\s+verify: (\S+)", text)
    if not pairs:
        sys.exit(f"no example/verify pairs found in {WORKFLOW}")
    return pairs


def build(example, log):
    cmd = ["cargo", "run", "--locked", "-p", "xtask", "--", "web-build", "--example", example]
    return subprocess.run(cmd, cwd=ROOT, stdout=log, stderr=subprocess.STDOUT).returncode == 0


def run_one(example, verify, browser, backend, out, timeout):
    env = dict(os.environ, PATINA_BROWSER=browser, PATINA_SOFTWARE_GPU="1",
               PATINA_BROWSER_ARTIFACTS=str(out / "evidence"))
    cmd = ["node", verify, f"target/web-dist/{example}", backend]
    # Chromium's WebGL2 run stays headless as in CI; everything else presents through Xvfb.
    if backend == "webgpu" or browser != "chromium":
        env["PATINA_HEADED_GPU"] = "1"
        cmd = ["xvfb-run", "-a", "--server-args=-screen 0 1280x800x24"] + cmd
    started = time.monotonic()
    try:
        proc = subprocess.run(cmd, cwd=ROOT, env=env, capture_output=True, text=True, timeout=timeout)
        code, output = proc.returncode, proc.stdout + proc.stderr
    except subprocess.TimeoutExpired as err:
        code, output = None, f"timed out after {timeout}s\n{err.stdout or ''}{err.stderr or ''}"
    seconds = round(time.monotonic() - started, 1)
    selected = re.search(r"wgpu selected (\w+) \((.*?)\)", output)
    if code == 0:
        outcome = "pass"
    elif "BackendUnavailable" in output:
        outcome = "unavailable"
    elif "AudioOutputUnavailable" in output:
        outcome = "blocked"
    else:
        outcome = "fail"
    named = re.search(r"(BackendUnavailable|AudioOutputUnavailable): (.*)", output)
    detail = "" if code == 0 else named.group(0) if named else "\n".join(output.strip().splitlines()[-6:])
    return {"example": example, "browser": browser, "backend": backend, "outcome": outcome,
            "seconds": seconds, "selected": selected.group(1) if selected else None, "detail": detail}


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--browsers", default="chromium,firefox,webkit")
    parser.add_argument("--backends", default="webgpu,webgl2")
    parser.add_argument("--examples", help="comma-separated subset of the workflow examples")
    parser.add_argument("--build", action="store_true", help="rebuild each web bundle first")
    parser.add_argument("--out", default="target/browser-matrix")
    parser.add_argument("--timeout", type=int, default=420)
    args = parser.parse_args()

    out = (ROOT / args.out).resolve()
    out.mkdir(parents=True, exist_ok=True)
    entries = matrix_entries()
    if args.examples:
        wanted = set(args.examples.split(","))
        entries = [e for e in entries if e[0] in wanted]
        missing = wanted - {e[0] for e in entries}
        if missing:
            sys.exit(f"not in the Browser 2D workflow: {', '.join(sorted(missing))}")

    results = []
    with open(out / "build.log", "a") as log:
        for example, verify in entries:
            bundle = ROOT / "target/web-dist" / example
            # authored.mjs reads the export path that tools/distribution/authored_smoke.py writes.
            if example in NEEDS_EXPORT and not (ROOT / "target/authored-export-path.txt").exists():
                results.append({"example": example, "outcome": "skipped",
                                "detail": "run tools/distribution/authored_smoke.py first, as the workflow does"})
                continue
            if args.build and example not in NEEDS_EXPORT and not build(example, log):
                results.append({"example": example, "outcome": "fail", "detail": "web-build failed, see build.log"})
                continue
            for browser in args.browsers.split(","):
                for backend in args.backends.split(","):
                    if browser != "chromium" and example in CHROMIUM_ONLY:
                        results.append({"example": example, "browser": browser, "backend": backend,
                                        "outcome": "chromium-only", "detail": CHROMIUM_ONLY[example]})
                        continue
                    r = run_one(example, verify, browser, backend, out, args.timeout)
                    results.append(r)
                    print(f"{r['outcome']:>11}  {example} {browser} {backend} ({r['seconds']}s)", flush=True)
                    (out / "matrix.json").write_text(json.dumps(results, indent=2) + "\n")

    lines = ["| Example | Browser | Backend | Outcome | Seconds |", "|---|---|---|---|---:|"]
    for r in results:
        lines.append(f"| {r['example']} | {r.get('browser', '')} | {r.get('backend', '')} | {r['outcome']} | {r.get('seconds', '')} |")
    (out / "matrix.md").write_text("\n".join(lines) + "\n")
    (out / "matrix.json").write_text(json.dumps(results, indent=2) + "\n")
    failed = [r for r in results if r["outcome"] == "fail"]
    for r in results:
        if r["outcome"] == "blocked":
            print(f"blocked: {r['example']} {r['browser']} {r['backend']}: {r['detail']}")
    print(f"{len(results)} runs, {len(failed)} failed; report in {out}/matrix.md")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
