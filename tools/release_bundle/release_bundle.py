"""Pack and verify the version-1 Patina web release format using Python's standard library."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import stat
import tempfile
import unicodedata
import zipfile


MANIFEST = "patina.release.json"
MODE = stat.S_IFREG | 0o644
EPOCH = (1980, 1, 1, 0, 0, 0)
RESERVED = re.compile(r"CON|PRN|AUX|NUL|CONIN\$|CONOUT\$|COM[1-9¹²³]|LPT[1-9¹²³]", re.I)
HEX_DIGEST = re.compile(r"[0-9a-f]{64}")


def canonical_json(value):
    return (json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":"),
                       allow_nan=False) + "\n").encode("utf-8")


def relative_name(name):
    if not isinstance(name, str):
        raise ValueError("expected a relative file path")
    for part in name.split("/"):
        if (not part or part in {".", ".."} or part.endswith((".", " "))
                or any(ch in '<>:"\\|?*' or ord(ch) < 32 or ord(ch) == 127 for ch in part)
                or RESERVED.fullmatch(part.split(".")[0].rstrip(" "))):
            raise ValueError(f"invalid portable relative path: {name!r}")
    return name


def register_path(seen, name, directory=False):
    """Check every prefix so aliases and file/directory conflicts are both rejected."""
    parts = relative_name(name).split("/")
    for i in range(len(parts)):
        prefix = "/".join(parts[:i + 1])
        is_dir = directory or i + 1 < len(parts)
        key = unicodedata.normalize("NFC", unicodedata.normalize("NFC", prefix).casefold())
        previous = seen.get(key)
        if previous is not None and (previous != (prefix, is_dir) or not is_dir):
            raise ValueError(f"duplicate or conflicting paths: {previous[0]!r}, {prefix!r}")
        seen[key] = (prefix, is_dir)


def identifier(value, field):
    if (not isinstance(value, str) or not value or value != value.strip()
            or any(unicodedata.category(c) in {"Cc", "Cs"} for c in value)):
        raise ValueError(f"{field} must be a nonempty string without surrounding space or control characters")
    return value


def node_stat(path):
    info = path.lstat()
    # Name-surrogate reparse points include Windows junctions and symbolic links.
    if stat.S_ISLNK(info.st_mode) or getattr(info, "st_reparse_tag", 0) & 0x20000000:
        raise ValueError(f"links and junctions are not supported: {path}")
    return info


def check_dirs(path):
    for parent in (*reversed(path.parents), path):
        if not stat.S_ISDIR(node_stat(parent).st_mode):
            raise ValueError(f"expected a directory: {parent}")


def open_regular(path):
    check_dirs(path.parent)
    before = node_stat(path)
    if not stat.S_ISREG(before.st_mode):
        raise ValueError(f"expected a regular file: {path}")
    flags = os.O_RDONLY | getattr(os, "O_BINARY", 0) | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0)
    stream = os.fdopen(os.open(path, flags), "rb")
    if not os.path.samestat(before, os.fstat(stream.fileno())):
        stream.close()
        raise ValueError(f"file changed while opening: {path}")
    return stream


def source_files(root):
    check_dirs(root)
    paths, seen = [], {}
    pending = [root]
    while pending:
        folder = pending.pop()
        check_dirs(folder)
        for item in folder.iterdir():
            mode = node_stat(item).st_mode
            name = item.relative_to(root).as_posix()
            register_path(seen, name, stat.S_ISDIR(mode))
            if stat.S_ISDIR(mode):
                pending.append(item)
            elif stat.S_ISREG(mode):
                paths.append(name)
            else:
                raise ValueError(f"expected a regular file: {item}")
    return sorted(paths)


def digest(stream, copy_to=None):
    sha = hashlib.sha256()
    size = 0
    while chunk := stream.read(1024 * 1024):
        sha.update(chunk)
        size += len(chunk)
        if copy_to is not None:
            copy_to.write(chunk)
    return size, sha.hexdigest()


def record(name, measured):
    return {"path": name, "size": measured[0], "sha256": measured[1]}


def member(name, size):
    info = zipfile.ZipInfo(name, EPOCH)
    info.create_system = 3
    info.external_attr = MODE << 16
    info.file_size = size
    return info


def pack(args):
    root = Path(args.root).absolute()
    output = Path(args.output).absolute()
    if output.resolve().is_relative_to(root.resolve()):
        raise ValueError("output must be outside the source directory")
    check_dirs(output.parent)
    entry = relative_name(args.entry)
    names = source_files(root)
    if entry not in names:
        raise ValueError(f"entry does not exist in the source: {entry!r}")
    rows = []
    for name in names:
        with open_regular(root / name) as src:
            rows.append(record(name, digest(src)))
    manifest = {"schema_version": 1, "game_id": identifier(args.game_id, "game_id"),
                "version": identifier(args.version, "version"),
                "targets": [{"kind": "web", "entry": entry, "files": rows}]}
    data = canonical_json(manifest)
    with tempfile.NamedTemporaryFile(dir=output.parent, prefix=".patina-", delete=False) as tmp:
        stage = Path(tmp.name)
    try:
        with zipfile.ZipFile(stage, "w") as archive:
            archive.writestr(member(MANIFEST, len(data)), data)
            for row in rows:
                name = row["path"]
                info = member("web/" + name, row["size"])
                with open_regular(root / name) as src, archive.open(info, "w") as dest:
                    if record(name, digest(src, dest)) != row:
                        raise ValueError(f"source changed while packing: {name!r}")
        with open_regular(stage) as src:
            expected = digest(src)
        try:
            # Both operations publish atomically and fail if the destination already exists.
            if os.name == "nt":
                os.rename(stage, output)
            else:
                os.link(stage, output)
        except FileExistsError:
            with open_regular(output) as src:
                if digest(src) != expected:
                    raise ValueError(f"refusing to replace a different release: {output}") from None
        return expected[1]
    finally:
        stage.unlink(missing_ok=True)


def fields(obj, keys, location):
    if not isinstance(obj, dict) or obj.keys() != set(keys.split()):
        raise ValueError(f"invalid fields in {location} (expected {keys})")


def parse_manifest(raw):
    data = json.loads(raw.decode("utf-8"))
    fields(data, "schema_version game_id version targets", "manifest")
    if type(data["schema_version"]) is not int or data["schema_version"] != 1:
        raise ValueError("unsupported schema_version")
    identifier(data["game_id"], "game_id")
    identifier(data["version"], "version")
    targets = data["targets"]
    if not isinstance(targets, list) or len(targets) != 1:
        raise ValueError("v1 requires exactly one web target")
    target = targets[0]
    fields(target, "kind entry files", "target")
    if target["kind"] != "web" or not isinstance(target["files"], list):
        raise ValueError("expected a web target with a file list")
    entry = relative_name(target["entry"])
    seen, names = {}, []
    for row in target["files"]:
        fields(row, "path size sha256", "file record")
        name = row["path"]
        register_path(seen, name)
        if type(row["size"]) is not int or row["size"] < 0:
            raise ValueError(f"invalid size: {name!r}")
        if not isinstance(row["sha256"], str) or not HEX_DIGEST.fullmatch(row["sha256"]):
            raise ValueError(f"invalid SHA-256: {name!r}")
        names.append(name)
    if entry not in names or names != sorted(names):
        raise ValueError("entry must be listed and file records must be sorted by path")
    if raw != canonical_json(data):
        raise ValueError("manifest must use canonical UTF-8 JSON")
    return target["files"]


def verify(args):
    path = Path(args.file).absolute()
    expected = args.expected_sha256
    if expected is not None and not HEX_DIGEST.fullmatch(expected.lower()):
        raise ValueError("--expected-sha256 must contain 64 hexadecimal digits")
    with open_regular(path) as src:
        actual = digest(src)[1]
        if expected is not None and actual != expected.lower():
            raise ValueError(f"whole archive SHA-256 mismatch: expected {expected.lower()}, got {actual}")
        src.seek(0)
        with zipfile.ZipFile(src) as archive:
            entries = archive.infolist()
            if not entries or entries[0].orig_filename != MANIFEST:
                raise ValueError(f"first ZIP member must be {MANIFEST}")
            for info in entries:
                if (info.orig_filename != info.filename or info.compress_type != zipfile.ZIP_STORED
                        or info.compress_size != info.file_size
                        or info.flag_bits != (0 if info.filename.isascii() else 0x800)
                        or info.create_system != 3 or info.external_attr != MODE << 16
                        or info.date_time != EPOCH):
                    raise ValueError(f"invalid ZIP member metadata: {info.orig_filename!r}")
            rows = parse_manifest(archive.read(entries[0]))
            if [e.filename for e in entries[1:]] != ["web/" + row["path"] for row in rows]:
                raise ValueError("ZIP members do not match the ordered manifest file list")
            for row, info in zip(rows, entries[1:]):
                if row["size"] != info.file_size:
                    raise ValueError(f"payload size mismatch: {info.filename!r}")
                with archive.open(info) as payload:
                    if digest(payload) != (row["size"], row["sha256"]):
                        raise ValueError(f"payload SHA-256 mismatch: {info.filename!r}")
        return actual


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    build = commands.add_parser("pack", help="publish a reproducible web release")
    for flag in ("root", "game-id", "version", "entry", "output"):
        build.add_argument("--" + flag, required=True)
    inspect = commands.add_parser("verify", help="check the manifest and every payload")
    inspect.add_argument("file")
    inspect.add_argument("--expected-sha256", metavar="HEX", help="compare against an independently supplied archive digest")
    args = parser.parse_args()
    try:
        checksum = pack(args) if args.command == "pack" else verify(args)
        print(f"SHA256 {checksum}")
    except (OSError, ValueError, RuntimeError, zipfile.BadZipFile, zipfile.LargeZipFile) as error:
        parser.exit(1, f"error: {error}\n")


if __name__ == "__main__":
    main()
