#!/usr/bin/env python3
"""Build the release fixtures used by bench-native.py from a clean Git baseline."""

import argparse
import json
import os
import shutil
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
BASE = "08d9b59063939791aad3e2c1ed5ebd4477bf2fab"


def require_baseline():
    check = subprocess.run(
        ["git", "cat-file", "-e", f"{BASE}^{{commit}}"], cwd=ROOT.parents[1], stderr=subprocess.DEVNULL,
    )
    if check.returncode:
        raise SystemExit(
            f"Missing baseline commit {BASE}. Fetch the main branch's history "
            "(for a shallow clone, run git fetch --unshallow origin main) and retry."
        )


def baseline(folder):
    require_baseline()
    # Keep production code and the pinned dependency graph at the old commit.
    archive = subprocess.check_output([
        "git", "archive", BASE, "apps/native", "skills/sheet-design-guide",
        "extensions/browser-capture",
    ], cwd=ROOT.parents[1])
    subprocess.run(["tar", "-xf", "-"], cwd=folder, input=archive, check=True)
    native = folder / "apps/native"
    app = native / "apps/sheet"
    shutil.copy2(ROOT / "apps/sheet/src/benchmarks.rs", app / "src")
    with (app / "src/main.rs").open("a") as out:
        out.write("\n#[cfg(test)]\nmod benchmarks;\n")
    with (app / "Cargo.toml").open("a") as out:
        out.write('\n[dev-dependencies]\ntempfile = "3"\n')
    lock = native / "Cargo.lock"
    text = lock.read_text()
    marker = ' "sheet-shaders",\n "ureq",\n "whoami",'
    if text.count(marker) != 1:
        raise RuntimeError("The baseline lockfile does not match the Sheet test fixture")
    lock.write_text(text.replace(marker, ' "sheet-shaders",\n "tempfile",\n "ureq",\n "whoami",'))
    return native


def build(source, dest, motion):
    dest.mkdir(parents=True, exist_ok=True)
    commands = [
        (["test", "--no-run"], {"sheet": "sheet-test", "sheet_server": "sheet_server-test"}),
        (["build"], {"sheet-mcp": "sheet-mcp"}),
    ]
    if motion:
        commands.append((["build", "--features", "sheet/tooling"], {"sheet": "sheet-tooling"}))
    for args, targets in commands:
        packages = ["-p", "sheet"]
        if "--features" not in args:
            packages.extend(["-p", "sheet-server"])
        output = subprocess.check_output([
            "cargo", *args, "--locked", "--release", *packages,
            "--message-format=json-render-diagnostics",
        ], cwd=source)
        for line in output.splitlines():
            item = json.loads(line)
            if item.get("executable") and item["target"]["name"] in targets:
                shutil.copy2(item["executable"], dest / targets.pop(item["target"]["name"]))
        if targets:
            raise RuntimeError(f"Missing Cargo targets: {list(targets)}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--motion", action="store_true", help="also build Rune's headless replay tools")
    args = parser.parse_args()
    os.environ["CARGO_TARGET_DIR"] = str(Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")).resolve())
    with tempfile.TemporaryDirectory() as folder:
        build(baseline(Path(folder)), args.output / "base", args.motion)
    build(ROOT, args.output / "head", args.motion)


if __name__ == "__main__":
    main()
