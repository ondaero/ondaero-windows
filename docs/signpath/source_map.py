"""Write a pinned inventory to stdout or --out. Read only, no network. Python 3.9+."""
import argparse
import csv
import io
import subprocess
import sys
from pathlib import Path

ISLE = "6d86c1755d3e33ee14f47f5c823ce18f2c953779"
ORIGINAL = "c231ab6b798a63d701806316bd3053ae2c493883"
IMPORT = "db1136142ff44afcd1ca984101aa854e92fb622d"
WIN = "a39c371a43ce50230aff280a5da22bdc8ef23f57"
CORE = "b3d6529dececbbbe7ac261d757bc3c4fff9bef41"


def git(repo, *args, data=None):
    return subprocess.run(["git", "--no-replace-objects", "-C", str(repo), *args],
                          input=data, stdout=subprocess.PIPE, check=True).stdout


def snapshot(repo, ref, prefixes=()):
    paths = {}
    for entry in git(repo, "ls-tree", "-rz", ref).split(b"\0"):
        if not entry:
            continue
        meta, path = entry.split(b"\t", 1)
        path = path.decode("utf-8")
        if prefixes and not path.startswith(prefixes):
            continue
        _, kind, oid = meta.split()
        if kind != b"blob":
            raise ValueError("Review non-blob " + path)
        paths[path] = oid
    objects = sorted(set(paths.values()))
    raw = io.BytesIO(git(repo, "cat-file", "--batch", data=b"\n".join(objects) + b"\n"))
    content = {}
    for oid in objects:
        header = raw.readline().split()
        if header[:2] != [oid, b"blob"]:
            raise ValueError("Missing Git object")
        content[oid] = raw.read(int(header[2]))
        if raw.read(1) != b"\n":
            raise ValueError("Unexpected object boundary")
    return {path: content[oid] for path, oid in paths.items()}


def candidate(path):
    assets = "crates/ondaero-core/assets/"
    if path.startswith(assets):
        name = path[len(assets):]
        return "gnome-extension/" + ("" if name.startswith("icons/") else "src/") + name
    if path.startswith("packaging/windows/notices/"):
        return "gnome-extension/" + path.rsplit("/", 1)[1]
    return path.replace("crates/ondaero-", "crates/isle-", 1).replace(
        "packaging/windows/ondaero.", "packaging/windows/isle.", 1)


def lf(data):
    return data.replace(b"\r\n", b"\n")


def compare(path, current, previous):
    if path not in previous:
        return "no path"
    old = previous[path]
    if old == current:
        return "identical"
    if b"\0" not in current + old and lf(old) == lf(current):
        return "CRLF only"
    if path.endswith(".rs"):
        renamed = lf(old).replace(b"isle_core", b"ondaero_core").replace(
            b"isle_assistant", b"ondaero_assistant")
        if renamed == lf(current):
            return "crate text only"
    return "different"


def run(args, out):
    if git(args.original, "rev-parse", ORIGINAL + "^").decode().strip() != ISLE:
        raise ValueError("Unexpected original parent")
    win = snapshot(args.windows, WIN)
    core = snapshot(args.core, CORE)
    imported = snapshot(args.windows, IMPORT)
    if ("ondaero/ondaero-core#" + CORE).encode() not in win["Cargo.lock"]:
        raise ValueError("Unexpected shared-code revision")
    scope = ("crates/isle-windows/", "crates/isle-assistant/", "crates/isle-core/",
             "packaging/windows/", "gnome-extension/icons/", "gnome-extension/NOTICE-",
             "gnome-extension/src/botMascots.js", "gnome-extension/src/palette.js",
             ".cargo/", ".editorconfig", ".gitignore", "LICENSE", "Cargo.", "README.md",
             "docs/tasks-map.md", "install-local.ps1")
    upstream = snapshot(args.isle, ISLE, scope + ("crates/", "tests/", "scripts/"))
    original = snapshot(args.original, ORIGINAL, scope)
    # Search every upstream Rust file, including any outside the mapped directories.
    rust = {}
    for entry in git(args.isle, "ls-tree", "-rz", ISLE).split(b"\0"):
        if not entry.endswith(b".rs"):
            continue
        path = entry.split(b"\t", 1)[1].decode()
        data = upstream[path] if path in upstream else git(args.isle, "show", ISLE + ":" + path)
        rust.setdefault(lf(data), []).append(path)
    writer = csv.writer(out, lineterminator="\n")
    writer.writerow(["repository", "current_path", "candidate_path", "vs_Isle_1.8.6",
                     "vs_original_c231ab6", "vs_windows_import_db11361", "same_Rust_content_in_Isle_LF"])
    for name, files in [("ondaero-windows", win), ("ondaero-core", core)]:
        for path, data in sorted(files.items()):
            ref = candidate(path)
            if not ref.startswith(scope):
                raise ValueError("Check path mapping for " + ref)
            matches = rust.get(lf(data), []) if path.endswith(".rs") else []
            writer.writerow([name, path, ref, compare(ref, data, upstream),
                             compare(ref, data, original),
                             compare(path, data, imported) if files is win else "n/a",
                             " | ".join(sorted(matches))])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for repo in ("isle", "original", "windows", "core"):
        parser.add_argument("--" + repo, type=Path, required=True)
    parser.add_argument("--out", type=Path)
    options = parser.parse_args()
    if options.out:
        with options.out.open("w", encoding="utf-8", newline="") as handle:
            run(options, handle)
    else:
        sys.stdout.reconfigure(encoding="utf-8", newline="")
        run(options, sys.stdout)
