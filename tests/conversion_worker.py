"""Publish an inert calibrated GGUF through the isolated Mac test worker."""
from hashlib import sha256
import json
import os
from pathlib import Path
import platform
import subprocess
import tempfile

from gallery_finish import cli, environment
from gallery_output import fixture_key
from imatrix import matrix
from runtime_selection import signed_tools
from shrink import calibrated_candidate, gguf


TEST = "local::fit::sizing::convert::native::fixture::publish"


def actions_binary():
    result = subprocess.run(
        ["cargo", "test", "--offline", "--locked", "-p", "rlq-actions", "--features", "https",
         "--lib", "--no-run", "--message-format=json"],
        env=dict(os.environ, CARGO_INCREMENTAL="0"), check=True, stdout=subprocess.PIPE,
    )
    executable, = (
        artifact["executable"] for artifact in map(json.loads, result.stdout.splitlines())
        if artifact.get("reason") == "compiler-artifact" and artifact["target"]["name"] == "rlq_actions"
        and artifact.get("executable")
    )
    return Path(executable)


def digest(path):
    h = sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def snapshot(folder):
    return {p.relative_to(folder): (st.st_ino, st.st_mode, st.st_mtime_ns,
                                    digest(p) if p.is_file() else None)
            for p in folder.rglob("*") for st in [p.lstat()]}


def exercise(root, executable):
    root.mkdir(mode=0o700)
    drive = cli(root, "vault", "create", "--yes")["vault_id"]
    parent = root / "parent"
    parent.mkdir()
    shape = (1024, 32768)
    weights = parent / "model.gguf"
    weights.write_bytes(gguf("example", attention=True, shape=shape))
    assert weights.stat().st_size > 64 << 20
    (parent / "LICENSE").write_bytes(b"fixture licence\n")
    (parent / "README.md").write_bytes(b"fixture model card\n")
    model = cli(root, "add", parent, "--yes")["model_id"]
    sealed, = (root / "vault/models/parent").iterdir()
    assert json.loads((sealed / "model.json").read_bytes())["id"] == model

    calibration = root / "matrix/imatrix.gguf"
    calibration.parent.mkdir()
    calibration.write_bytes(matrix("example", width=shape[0], chunks=1, dataset="private-corpus"))
    expected = root / "expected.gguf"
    expected.write_bytes(calibrated_candidate(gguf("example", tag=2, attention=True, shape=shape), 1))

    _, sign, key = fixture_key()
    install, target, _ = signed_tools(root, lambda *args: cli(root, *args), key, sign)
    release = "v1.9.0"
    install(release, "13.3")
    cli(root, "engines", "cache", release, target, "--verify-key", key, "--yes")
    fixture = dict(root=str(root), model=model, key=key,
                   manifest=digest(root / release / target / "engine.json"),
                   weights=digest(weights), matrix=digest(calibration), output=digest(expected))
    original = snapshot(sealed)
    inputs = snapshot(parent), snapshot(calibration.parent)
    result = subprocess.run(
        [executable, "--exact", TEST, "--ignored", "--nocapture"],
        env=dict(environment(root), RLQ_CONVERSION_FIXTURE=json.dumps(fixture)),
        stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, timeout=300, check=True,
    )
    assert b"1 passed" in result.stdout, result.stdout

    # Creation and exact reuse must leave one child, alongside its original.
    child, = (p for p in sealed.parent.iterdir() if p != sealed)
    record = (child / "model.json").read_bytes()
    assert b"private-corpus" not in record and os.fsencode(root) not in record
    metadata = json.loads(record)
    child_id = metadata["id"]
    assert child_id != model
    files = child / "files"
    assert {p.name for p in files.iterdir()} == {"model.gguf", "README.md", "LICENSE"}
    assert digest(files / "model.gguf") == fixture["output"]
    for name in ("README.md", "LICENSE"):
        assert (files / name).read_bytes() == (parent / name).read_bytes()
    assert snapshot(sealed) == original
    report = cli(root, "shrink", model, "--check-derived", child_id, "--context", "512",
                 "--on", "4GB", "--dry-run")
    candidate = report["candidate"]
    assert not report["execution"] and not candidate["measured"]
    assert candidate["derived_model_id"] == child_id
    assert candidate["projected_content_id"] == metadata["content_id"]
    assert candidate["sha256"] == fixture["output"]

    tasks = root / "compare.yaml"
    tasks.write_text("""name: Conversion
settings: {temperature: 0, seed: 42, max_tokens: 800}
tasks:
  - id: example
    prompt: "private-task"
    checks: [{valid_json: true}]
""")
    preview = cli(root, "compare", tasks, "--model", model, "--model", child_id,
                  "--repeat", "1", "--blind", "--dry-run")
    assert preview["model_count"] == 2 and preview["generations"] == 2
    assert preview["blind"] and not preview["execution"] and not preview["runtime_verified"]
    assert "private-task" not in json.dumps(preview)

    # Reuse must not supersede the inverse for the first publication.
    plan = cli(root, "undo", "--dry-run")
    assert plan["vault_id"] == drive and plan["inverse"]["kind"] == "added"
    assert plan["inverse"]["model"] == child_id
    cli(root, "undo", "--yes")
    assert not child.exists() and [m["id"] for m in cli(root, "list")["models"]] == [model]
    item, = json.loads((root / "local/drives.json").read_bytes())["trash"]
    assert item["from_add"] and item["original"]["id"] == child_id
    assert snapshot(sealed) == original
    assert (snapshot(parent), snapshot(calibration.parent)) == inputs
    assert digest(expected) == fixture["output"]
    cli(root, "trash", "restore", "--model", child_id, "--yes")
    restored = cli(root, "shrink", model, "--check-derived", child_id,
                   "--context", "512", "--on", "4GB", "--dry-run")
    assert restored["candidate"] == candidate and not restored["execution"]
    assert snapshot(sealed) == original
    assert not any((root / "local").glob("session-*"))
    print("Inert conversion worker verified approval binding, storage, reuse, comparison, Undo and restore")


if __name__ == "__main__":
    if not __debug__ or platform.system() != "Darwin" or platform.machine() != "arm64":
        raise SystemExit("This fixture requires Apple silicon macOS and enabled assertions.")
    binary = actions_binary()
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve() / "conversion-fixture", binary)
