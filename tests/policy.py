"""Stage 1 R10/R12. Run with Python 3 from the repository root."""
import json
import re
import subprocess
from pathlib import Path

leaves = {"model", "repair"}
allowed = {
    "cli": {"actions"}, "agent": {"actions"}, "desktop": {"actions"},
    "actions": leaves | {"vault", "engine", "fit", "source"},
    "vault": leaves, "model": set(), "repair": set(),
    **{name: leaves | {"vault"} for name in ("source", "engine", "fit")},
}


def check(package):
    name = package["name"].removeprefix("rlq-")
    for dep in package["dependencies"]:
        target = dep["name"].removeprefix("rlq-")
        if (dep.get("path") or dep["name"].startswith("rlq-")) and target not in allowed[name]:
            raise ValueError(f"{name} -> {target}")


def literal(source):
    return re.search(r'\b(?:e?print(?:ln)?|dbg)\s*!\s*[(\[{]|\bwrite(?:ln)?!\s*\([^,]+,\s*r?#*"[^"]*\b[A-Za-z]{2,}\s+[A-Za-z]', source)


if __name__ == "__main__":
    for extra in ({}, {"optional": True}, {"target": "cfg(windows)"}):
        try:
            check({"name": "rlq-cli", "dependencies": [
                dict(name="rlq-vault", rename="actions", **extra)]})
        except ValueError:
            continue
        raise AssertionError(extra)
    assert literal('println! ("hello");') and literal('writeln!(out, "hello world")')
    meta = json.loads(subprocess.check_output([
        "cargo", "metadata", "--offline", "--locked", "--format-version", "1",
        "--no-deps", "--all-features"]))
    for package in meta["packages"]:
        check(package)
        for path in Path(package["manifest_path"]).parent.joinpath("src").rglob("*.rs"):
            if literal(path.read_text(encoding="utf8")):
                raise ValueError(path)
