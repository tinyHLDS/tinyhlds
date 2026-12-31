#!/usr/bin/env python3
"""Puts the archives of a release together.

usage: package.py --version v2027.01.01 [--linux FILE] [--windows FILE] [--out target/dist]

--linux and --windows are the built server programs. The plugins archive is always made, and
SHA256SUMS last. docs/src/contributing/releases.md says what goes where.
"""
import argparse
import hashlib
import io
import json
import re
import shutil
import subprocess
import sys
import tarfile
import time
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
LINUX, WINDOWS = "x86_64-unknown-linux-gnu", "x86_64-pc-windows-gnu"
# Made by a build, not part of the mods.
SKIP = {"__pycache__", "target"}
LICENSE_FILE = re.compile(r"(un)?licen[cs]e|copying|notice|copyright", re.I)

START = """tinyhlds {version}

{what}
How to install, start and write mods:
https://tinyhlds.github.io/tinyhlds/

cstrike   copy it into the server folder: plugins, game settings, bots
modding   examples, editor help and the C header, for writing your own mods

Your own settings are in cstrike/addons/th/configs. The server writes that folder on its first
start, and it is not in this archive, so an update leaves it alone.
"""


def tree(folder, to):
    """The files under a folder of the repository, as {name in the archive: path}."""
    out = {}
    for path in sorted((ROOT / folder).rglob("*")):
        parts = path.relative_to(ROOT / folder).parts
        if path.is_file() and not SKIP & set(parts):
            out["/".join((to, *parts))] = path
    if not out:
        sys.exit(f"package: {folder} has no files")
    return out


def content():
    """What every archive has."""
    files = tree("dist/cstrike", "cstrike")
    plugins = tree("plugins/th", "cstrike/addons/th")
    files |= {k: v for k, v in plugins.items() if not k.startswith("cstrike/addons/th/configs/")}
    files |= tree("plugins/scripts", "modding")
    files |= tree("plugins/example-c", "modding/example-c")
    files |= tree("include", "modding/include")
    files |= {name: ROOT / name for name in ("LICENSE", "NOTICE.md")}
    return files


def third_party(target):
    """The licenses of the libraries inside the program for one system."""
    cmd = ["cargo", "metadata", "--format-version", "1", "--locked", "--features", "dynplugins"]
    data = json.loads(subprocess.check_output([*cmd, "--filter-platform", target], cwd=ROOT))
    packages = {p["id"]: p for p in data["packages"]}
    nodes = {n["id"]: n for n in data["resolve"]["nodes"]}
    # What ends up in the program: no build tools and no test tools, but the C code that a
    # `-src` package builds.
    def inside(dep):
        c_code = packages[dep["pkg"]]["name"].endswith("-src")
        return any(k["kind"] is None or (k["kind"] == "build" and c_code) for k in dep["dep_kinds"])

    todo = [i for i, p in packages.items() if p["name"] == "tinyhlds"]
    seen = set(todo)
    while todo:
        for dep in nodes[todo.pop()]["deps"]:
            if dep["pkg"] not in seen and inside(dep):
                seen.add(dep["pkg"])
                todo.append(dep["pkg"])
    texts, users = {}, {}
    out = ["The program tinyhlds contains these libraries.\n"]
    for p in sorted((packages[i] for i in seen), key=lambda p: (p["name"], p["version"])):
        if not p["source"]:
            continue
        name = f"{p['name']} {p['version']}"
        out.append(f"{name}: {p['license'] or 'see its text'}, {p['repository'] or ''}")
        folder = Path(p["manifest_path"]).parent
        for path in sorted([*folder.glob("*"), *folder.glob("*/COPYRIGHT")]):
            if path.is_file() and LICENSE_FILE.match(path.name):
                text = path.read_text("utf-8", "replace").strip()
                key = hashlib.sha256(text.encode()).hexdigest()
                texts[key] = text
                users.setdefault(key, []).append(name)
    for key, text in texts.items():
        out.append(f"\n{'=' * 80}\n{', '.join(users[key])}\n{'=' * 80}\n\n{text}")
    return "\n".join(out) + "\n"


def write(path, top, files, runs):
    """An archive of files (paths or texts) in the folder `top`; `runs` may be started."""
    now = int(time.time())
    if path.suffix == ".zip":
        with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
            for name, src in files.items():
                info = zipfile.ZipInfo(f"{top}/{name}", time.gmtime(now)[:6])
                info.compress_type = zipfile.ZIP_DEFLATED
                info.external_attr = (0o755 if name in runs else 0o644) << 16
                z.writestr(info, data(src))
        return
    with tarfile.open(path, "w:gz", compresslevel=9) as t:
        for name, src in files.items():
            info = tarfile.TarInfo(f"{top}/{name}")
            body = data(src)
            info.size, info.mtime = len(body), now
            info.mode = 0o755 if name in runs else 0o644
            t.addfile(info, io.BytesIO(body))


def data(src):
    return src.encode() if isinstance(src, str) else Path(src).read_bytes()


def main():
    args = argparse.ArgumentParser()
    args.add_argument("--version", required=True)
    args.add_argument("--linux", type=Path)
    args.add_argument("--windows", type=Path)
    args.add_argument("--out", type=Path, default=ROOT / "target/dist")
    args = args.parse_args()
    if not re.fullmatch(r"[\w.-]+", args.version):
        sys.exit("package: a version has letters, digits, dots and dashes only")

    shutil.rmtree(args.out, ignore_errors=True)
    args.out.mkdir(parents=True)
    common = content()
    systems = [
        ("linux-x86_64", "tar.gz", "tinyhlds", args.linux, LINUX),
        ("windows-x86_64", "zip", "tinyhlds.exe", args.windows, WINDOWS),
    ]
    made = []
    for system, ending, program, built, target in systems:
        if not built:
            continue
        what = f"{program}   the server: copy it into the server folder\n"
        files = {
            program: built,
            "README.txt": START.format(version=args.version, what=what),
            "THIRD-PARTY-LICENSES.txt": third_party(target),
        }
        top = f"tinyhlds-{args.version}-{system}"
        made.append(args.out / f"{top}.{ending}")
        write(made[-1], top, files | common, {program})
    what = "The plugins and everything for writing mods, without the server.\n"
    top = f"tinyhlds-{args.version}-plugins"
    made.append(args.out / f"{top}.zip")
    write(made[-1], top, {"README.txt": START.format(version=args.version, what=what)} | common, set())

    sums = [f"{hashlib.sha256(p.read_bytes()).hexdigest()}  {p.name}\n" for p in made]
    (args.out / "SHA256SUMS").write_text("".join(sums))
    for path in made:
        print(f"{path.name}  {path.stat().st_size / 1e6:.1f} MB")


main()
