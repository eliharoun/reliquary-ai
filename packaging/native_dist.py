"""Private cargo-dist assembly for separately built commands and offline recovery."""

import gzip
import hashlib
import io
import json
import os
from pathlib import Path
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile
import zipfile

from brew_formula import BINARIES, DOCUMENTS, TARGETS as UNIX, VERSION

DIST = "0.34.0"
WINDOWS = "x86_64-pc-windows-msvc"
TARGETS = (*UNIX, WINDOWS)


def digest(data):
    return hashlib.sha256(data).hexdigest()


def programs(target):
    if target not in TARGETS:
        raise ValueError("unknown platform")
    return tuple(name + (".exe" if target == WINDOWS else "") for name in BINARIES)


def archive_name(target):
    return f"reliquary-ai-{target}" + (".zip" if target == WINDOWS else ".tar.gz")


def validate(doc, targets):
    (release,) = doc["releases"]
    if (doc["dist_version"], release["app_name"], release["app_version"]) != (
        DIST,
        "reliquary-ai",
        VERSION,
    ):
        raise ValueError("incorrect package or tool")
    expected = set()
    for target in targets:
        name = archive_name(target)
        item = doc["artifacts"][name]
        expected.update((name, name + ".sha256"))
        assets = item["assets"]
        if (
            item["kind"] != "executable-zip"
            or item["target_triples"] != [target]
            or item["checksum"] != name + ".sha256"
            or doc["artifacts"][name + ".sha256"]["kind"] != "checksum"
            or sorted(a["path"] for a in assets)
            != sorted((*programs(target), *DOCUMENTS))
            or sorted(a["path"] for a in assets if a["kind"] == "executable")
            != sorted(programs(target))
        ):
            raise ValueError("incorrect target contents")
    if targets == TARGETS:
        expected.add("sha256.sum")
    if set(doc["artifacts"]) != expected:
        raise ValueError("unexpected artifact")


def invoke(work, target=None):
    tool = os.environ.get("RLQ_DIST") or shutil.which("dist")
    if not tool or not Path(tool).is_absolute():
        raise ValueError("set RLQ_DIST to an absolute cargo-dist path")
    env = {
        k: os.environ[k]
        for k in (
            "PATH",
            "SYSTEMROOT",
            "SystemRoot",
            "WINDIR",
            "PATHEXT",
            "RUSTUP_HOME",
        )
        if k in os.environ
    }
    env.update(HOME=str(work), USERPROFILE=str(work), CARGO_NET_OFFLINE="true")

    def run(*args):
        return subprocess.check_output([tool, *args], cwd=work, env=env, timeout=120)

    if run("--version").decode().strip() != "cargo-dist " + DIST:
        raise ValueError("wrong cargo-dist version")
    # The two regular binaries and the feature-isolated recovery executable
    # have already been built. Never let dist rebuild them as one feature set.
    (work / "dist-workspace.toml").write_text(f"""[workspace]
members = ["dist:."]
[dist]
cargo-dist-version = "{DIST}"
targets = {json.dumps(TARGETS)}
installers = []
source-tarball = false
auto-includes = false
include = {json.dumps(DOCUMENTS)}
unix-archive = ".tar.gz"
windows-archive = ".zip"
checksum = "sha256"
""")
    command = [
        sys.executable,
        "-I",
        "-B",
        "-c",
        "import os,sys; sys.exit(os.environ['CARGO_DIST_TARGET'] != sys.argv[1])",
        target or "plan-only",
    ]
    (work / "dist.toml").write_text(f"""[package]
name = "reliquary-ai"
version = "{VERSION}"
binaries = {json.dumps(BINARIES)}
build-command = {json.dumps(command)}
""")
    args = (
        ["manifest", "--artifacts=all"]
        if target is None
        else ["build", "--artifacts=local", "--target", target]
    )
    doc = json.loads(run(*args, "--output-format=json", "--no-local-paths"))
    validate(doc, TARGETS if target is None else (target,))
    return doc


def plan():
    with tempfile.TemporaryDirectory() as tmp:
        return invoke(Path(tmp))


def contents(path, target, expected):
    """Consume only local dist output. Reject aliases, duplicate or unexpected paths."""
    data = {}

    def accept(name, size, stream):
        if name in data or name not in expected or size != len(expected[name]):
            raise ValueError("unexpected archive member")
        data[name] = stream.read(size + 1)

    if target == WINDOWS:
        with zipfile.ZipFile(path) as archive:
            for entry in archive.infolist():
                if stat.S_IFMT(entry.external_attr >> 16) not in (0, stat.S_IFREG):
                    raise ValueError("non-file in ZIP")
                with archive.open(entry) as stream:
                    accept(entry.filename, entry.file_size, stream)
    else:
        folder = "reliquary-ai-" + target
        with tarfile.open(path, "r:gz") as archive:
            for entry in archive:
                if entry.isdir() and entry.name == folder:
                    continue
                if not entry.isfile() or not entry.name.startswith(folder + "/"):
                    raise ValueError("unexpected tar entry")
                accept(
                    entry.name[len(folder) + 1 :],
                    entry.size,
                    archive.extractfile(entry),
                )
    if data != expected:
        raise ValueError("packaged bytes changed")
    return data


def assemble(files, target, output):
    names = programs(target)
    if set(files) != set((*names, *DOCUMENTS)) or any(
        not p.is_file() or p.is_symlink() for p in files.values()
    ):
        raise ValueError("unexpected staging inventory")
    if output.exists() or output.is_symlink():
        raise FileExistsError(output)
    expected = {k: p.read_bytes() for k, p in files.items()}
    record = json.loads(expected["provenance.json"])
    if (
        record["kind"] != "private-rehearsal"
        or record["target"] != target
        or record["outputs"] != {k: digest(expected[k]) for k in names}
        or record["inventory_sha256"] != digest(expected["dependencies.json"])
        or record["source_inventory_sha256"] != digest(expected["source-digests.json"])
    ):
        raise ValueError("build evidence mismatch")
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        for name, raw in expected.items():
            (work / name).write_bytes(raw)
            (work / name).chmod(0o700 if name in names else 0o600)
        doc = invoke(work, target)
        name = archive_name(target)
        path = work / "target" / "distrib" / name
        checksum = digest(path.read_bytes())
        if (
            doc["artifacts"][name]["checksums"]["sha256"] != checksum
            or (path.parent / (name + ".sha256")).read_text().strip()
            != f"{checksum} *{name}"
        ):
            raise ValueError("dist checksum mismatch")
        data = contents(path, target, expected)
    # dist preserves local owner and timestamp metadata. Only sign the
    # normalized archive, with the same flat layout as the recovery rehearsals.
    with output.open("xb") as file:
        if target == WINDOWS:
            with zipfile.ZipFile(file, "w") as archive:
                for name, raw in sorted(data.items()):
                    archive.writestr(
                        zipfile.ZipInfo(name), raw, compress_type=zipfile.ZIP_DEFLATED
                    )
        else:
            with gzip.GzipFile(filename="", fileobj=file, mode="wb", mtime=0) as stream:
                with tarfile.open(fileobj=stream, mode="w") as archive:
                    for name, raw in sorted(data.items()):
                        entry = tarfile.TarInfo(name)
                        entry.mode = 0o700 if name in names else 0o600
                        entry.size = len(raw)
                        archive.addfile(entry, io.BytesIO(raw))
