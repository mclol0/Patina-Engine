#!/usr/bin/env python3
"""Clean stale Cargo and per-slice scratch artifacts strictly inside this repo's target/ dir.

Preserves:
- source code and .git
- target/release, target/web-dist, target/proxy-browser, target/wasmtime, and target/*.log
- the newest hashed .rlib/.rmeta/.so/.a/.d per crate in target/debug/deps (keeps warm dep cache)
- active top-level binaries in target/debug/ (e.g. patina-studio, patina-mcp, xtask)

Never run while a cargo build or test is executing.
"""
from __future__ import annotations

import argparse
import os
import re
import shutil
import subprocess
from collections import defaultdict
from pathlib import Path

HASHED_DEP_RE = re.compile(r"^(.+)-([0-9a-f]{16})(\.(?:rlib|rmeta|d|so|dylib|dll|a|pdb|o))$")
HASHED_BIN_RE = re.compile(r"^(.+)-([0-9a-f]{16})(\.exe)?$")

SCRATCH_DIRS = (
    "check-src",
    "preview-downloads",
    "studio-smoke",
    "release-proof",
    "authored-release-downloads",
    "authored-project",
    "authored-particle-smoke",
)
SCRATCH_PREFIXES = ("source-",)
WASM_INTERMEDIATE_DIRS = (
    "wasm32-unknown-unknown",
    "wasm32-wasip1",
    "wasm-release",
)


def fmt_bytes(n: int) -> str:
    units = ("B", "KiB", "MiB", "GiB", "TiB")
    val = float(n)
    for u in units:
        if val < 1024.0 or u == units[-1]:
            return f"{val:.1f} {u}"
        val /= 1024.0
    return f"{n} B"


def dir_size(path: Path) -> int:
    total = 0
    if path.is_symlink() or path.is_file():
        try:
            return path.lstat().st_size
        except OSError:
            return 0
    for root, _, files in os.walk(path, followlinks=False):
        for name in files:
            try:
                total += (Path(root) / name).lstat().st_size
            except OSError:
                pass
    return total


def df_root() -> str:
    return subprocess.check_output(["df", "-h", "/"], text=True).strip()


def remove_path(path: Path, dry_run: bool) -> int:
    if not path.exists() and not path.is_symlink():
        return 0
    size = dir_size(path)
    if not dry_run:
        if path.is_dir() and not path.is_symlink():
            shutil.rmtree(path, ignore_errors=False)
        else:
            path.unlink()
    return size


def prune_debug_deps(deps_dir: Path, dry_run: bool) -> tuple[int, int, int]:
    """Delete unlinked test/bin executables and older duplicate crate hashes in target/debug/deps."""
    if not deps_dir.is_dir():
        return (0, 0, 0)
    reclaimed = 0
    removed_bins = 0
    removed_old_hashes = 0

    grouped: dict[tuple[str, str], list[tuple[float, Path, int]]] = defaultdict(list)

    for entry in os.scandir(deps_dir):
        if entry.is_dir(follow_symlinks=False):
            continue
        try:
            st = entry.stat(follow_symlinks=False)
        except OSError:
            continue
        p = Path(entry.path)
        m_dep = HASHED_DEP_RE.match(entry.name)
        if m_dep:
            stem, _hash, ext = m_dep.groups()
            grouped[(stem, ext)].append((st.st_mtime, p, st.st_size))
            continue
        if HASHED_BIN_RE.match(entry.name):
            # Keep binaries still hardlinked into target/debug/<bin> (nlink > 1); prune stale test executables.
            if st.st_nlink <= 1:
                reclaimed += st.st_size
                removed_bins += 1
                if not dry_run:
                    p.unlink(missing_ok=True)

    for (_stem, _ext), items in grouped.items():
        if len(items) <= 1:
            continue
        items.sort(key=lambda item: item[0], reverse=True)
        for _mtime, p, size in items[1:]:
            reclaimed += size
            removed_old_hashes += 1
            if not dry_run:
                p.unlink(missing_ok=True)

    return (reclaimed, removed_bins, removed_old_hashes)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dry-run", action="store_true", help="Report what would be deleted without deleting.")
    parser.add_argument("--keep-wasm", action="store_true", help="Keep target/wasm32-* intermediate build dirs.")
    args = parser.parse_args()

    repo_root = Path(__file__).resolve().parent.parent
    target = repo_root / "target"
    if not (repo_root / "Cargo.toml").is_file() or not target.is_dir():
        raise SystemExit(f"Refusing to run: expected repo target/ under {repo_root}")

    print("=== Disk BEFORE ===")
    print(df_root())

    summary: list[str] = []
    total_reclaimed = 0

    # 1. Per-slice scratch & stale proof/download dirs
    scratch_bytes = 0
    scratch_count = 0
    for child in sorted(target.iterdir()):
        if child.name in SCRATCH_DIRS or any(child.name.startswith(p) for p in SCRATCH_PREFIXES):
            scratch_bytes += remove_path(child, args.dry_run)
            scratch_count += 1
    if scratch_count:
        total_reclaimed += scratch_bytes
        summary.append(f"scratch/proof dirs ({scratch_count}): {fmt_bytes(scratch_bytes)}")

    # 2. Incremental caches
    inc_bytes = 0
    for profile in ("debug", "release"):
        inc = target / profile / "incremental"
        if inc.exists():
            inc_bytes += remove_path(inc, args.dry_run)
    if inc_bytes:
        total_reclaimed += inc_bytes
        summary.append(f"incremental caches: {fmt_bytes(inc_bytes)}")

    # 3. Wasm intermediates (preserving target/web-dist)
    if not args.keep_wasm:
        wasm_bytes = 0
        wasm_names = []
        for name in WASM_INTERMEDIATE_DIRS:
            p = target / name
            if p.exists():
                wasm_bytes += remove_path(p, args.dry_run)
                wasm_names.append(name)
        if wasm_names:
            total_reclaimed += wasm_bytes
            summary.append(f"wasm intermediates ({', '.join(wasm_names)}): {fmt_bytes(wasm_bytes)}")

    # 4. Debug example binaries
    ex_dir = target / "debug" / "examples"
    if ex_dir.is_dir():
        ex_bytes = remove_path(ex_dir, args.dry_run)
        if ex_bytes:
            total_reclaimed += ex_bytes
            summary.append(f"target/debug/examples: {fmt_bytes(ex_bytes)}")

    # 5. Stale test binaries and duplicate older dep hashes in target/debug/deps
    deps_bytes, n_bins, n_old = prune_debug_deps(target / "debug" / "deps", args.dry_run)
    if deps_bytes:
        total_reclaimed += deps_bytes
        summary.append(
            f"target/debug/deps ({n_bins} stale test/bin executables, {n_old} older duplicate dep artifacts): {fmt_bytes(deps_bytes)}"
        )

    action = "Would reclaim" if args.dry_run else "Reclaimed"
    print(f"\n=== {action}: {fmt_bytes(total_reclaimed)} ===")
    for line in summary:
        print(f"  - {line}")
    if not args.dry_run:
        print("\n=== Disk AFTER ===")
        print(df_root())
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
