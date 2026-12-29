"""Explicit local chat imports with inert GGUF data. No model execution."""
from hashlib import sha256
import json
from pathlib import Path
import struct
import subprocess
import tempfile

from fit import text
from shrink import gguf


def weights(name="tensor", shard=None, *, tokenizer=True, template=True):
    # Add embedded metadata to the existing small F16 fixture before its tensor table.
    raw = gguf(name, attention=True, shard=shard)
    entries = []
    if tokenizer:
        entries.append(("tokenizer.ggml.model", "fixture"))
    if template:
        entries.append(("tokenizer.chat_template", "inert"))
    at = raw.index(text(name), 24)
    count, = struct.unpack_from("<Q", raw, 16)
    out = raw[:16] + struct.pack("<Q", count + len(entries)) + raw[24:at]
    for key, value in entries:
        out += text(key) + struct.pack("<I", 8) + text(value)
    out += raw[at:at + len(text(name)) + struct.calcsize("<IQQIQ")]
    return out + bytes(-len(out) % 32) + raw[-64:]


def exercise(root):
    vault = root / "vault"
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root / "state"), RELIQUARY_OFFLINE="1")

    def call(*args, status=0, plain=False, drive=vault):
        process = subprocess.run(
            ["target/debug/rlq", "--vault", drive, "--plain" if plain else "--json", *args],
            env=env, stdin=subprocess.DEVNULL, capture_output=True, timeout=45,
        )
        assert process.returncode == status, (args, process.returncode, process.stdout[:450], process.stderr[:150])
        if plain:
            return (process.stdout + process.stderr).decode()
        response = json.loads(process.stdout)
        return response["error" if status else "data"]

    def snapshot():
        return {p: (p.lstat().st_ino, p.lstat().st_mtime_ns) for p in root.rglob("*")}

    call("vault", "create", "--yes")
    source = root / "sample"
    source.mkdir()
    file = source / "model.gguf"
    file.write_bytes(weights())
    (source / "LICENSE").write_text("fixture")
    add = ["add", source]
    chat = [*add, "--source", "folder-chat"]
    before = snapshot()
    plan = call(*chat, "--dry-run")
    assert plan["input"]["kind"] == "folder-chat" and plan["offline"]
    assert not any(plan[k] for k in ("execution", "network", "disclosure", "trust_change", "permanent"))
    assert len(plan["files"]) == 2
    archive = call(*add, "--dry-run")
    assert archive["input"]["kind"] == "folder" and archive["baseline"] != plan["baseline"]
    assert call("save", source, "--dry-run")["input"]["kind"] == "folder"
    assert "folder-chat" in call("--help", plain=True)
    preview = call(*chat, "--dry-run", plain=True)
    assert "local chat checks" in preview and "Chat has not been tested" in preview
    assert "Archive only" in call(*add, "--dry-run", plain=True)
    assert call(*chat, status=4)["code"] == "NEEDS_APPROVAL"
    call(*chat, "--item", file.name, "--dry-run", status=2)
    assert before == snapshot()

    saved = root / "approval.json"
    saved.write_text(json.dumps(plan))
    apply = ["--apply-plan", saved, "--yes"]
    before = snapshot()
    assert call(*apply, *add, status=4)["code"] == "PLAN_CHANGED"
    assert snapshot() == before
    file.write_bytes(weights(name="other"))
    before = snapshot()
    assert call(*apply, *chat, status=4)["code"] == "PLAN_CHANGED"
    assert snapshot() == before
    file.write_bytes(weights())

    for index, order in enumerate(((add, chat), (chat, add))):
        name = "sample" if index == 0 else "second"
        ids = {}
        for command in order:
            mode = "ready" if command == chat else "archive"
            args = [*command, "--name", name, "--yes"]
            ids[mode] = call(*args)["model_id"]
            assert call(*args)["model_id"] == ids[mode]
        assert ids["archive"] != ids["ready"]
        models = [json.loads(p.read_bytes()) for p in (vault / "models" / name).glob("*/model.json")]
        assert len(models) == 2 and len({m["content_id"] for m in models}) == 1
        for record in models:
            purpose = record["variant"]["purpose"]
            assert record["id"] == ids[purpose] and record["source"]["kind"] == "folder"
            assert record["capabilities"]["chat"] == "unknown"
            assert str(source) not in json.dumps(record) and not record["licence"]["allows_sharing"]
        before = snapshot()
        assert call("run", ids["archive"], "--dry-run")["status"] == "archive_only"
        report = call("run", ids["ready"], "--context", "512", "--dry-run")
        assert report["status"] == "missing_runtime" and not report["execution"] and not report["history"]
        assert report["inputs"]["template_sha256"] == sha256(b"inert").hexdigest()
        assert report["inputs"]["weight_files"] == 1 and report["inputs"]["context"] == 512
        call("run", ids["ready"], "--context", "4097", "--dry-run", status=2)
        assert snapshot() == before

    # A local selection can be checked against an existing provider without
    # talking to a running server. The comparison must use the exact bytes.
    probe = ["run", ids["ready"], "--dry-run", "--engine", "lmstudio", "--provider-folder", source]
    before = snapshot()
    matched = call(*probe)
    assert matched["provider"]["weight_match"] and not matched["execution"] and snapshot() == before
    file.write_bytes(weights(name="altered"))
    before = snapshot()
    assert call(*probe)["provider"]["weight_match"] is False and snapshot() == before
    file.write_bytes(weights())

    def reject(name, files):
        folder = root / name
        folder.mkdir()
        for member, content in files.items():
            (folder / member).write_bytes(content)
        before = snapshot()
        args = ["add", folder, "--source", "folder-chat"]
        error = call(*args, "--dry-run", status=2)
        assert error["code"] == "INVALID_INPUT" and "one complete GGUF" in error["message"]
        call(*args, "--yes", status=2)
        assert snapshot() == before

    reject("bad", {"model.gguf": b"truncated"})
    reject("wrong-format", {"model.safetensors": weights()})
    reject("adapter-only", {"adapter.gguf": weights()})
    reject("projector-only", {"mmproj.gguf": weights()})
    reject("other", {"LICENSE": b"notice"})
    reject("no-tokenizer", {"model.gguf": weights(tokenizer=False)})
    reject("external", {"model.gguf": weights(template=False), "tokenizer_config.json": b'{"chat_template":"inert"}'})
    reject("ambiguous", {"a.gguf": weights(), "b.gguf": weights()})
    first, second = "part-00001-of-00002.gguf", "part-00002-of-00002.gguf"
    reject("partial", {first: weights("a", 0)})
    reject("duplicate", {first: weights("a", 0), second: weights("a", 1)})
    split = root / "split"
    split.mkdir()
    (split / first).write_bytes(weights("a", 0))
    (split / second).write_bytes(weights("b", 1))
    item = call("add", split, "--source", "folder-chat", "--yes")
    initial = call("run", item["model_id"], "--dry-run")
    assert initial["inputs"]["weight_files"] == 2
    backup = root / "backup"
    call("vault", "create", "--yes", drive=backup)
    call("copy", backup, "--model", item["model_id"], "--yes")
    copied = call("run", item["model_id"], "--dry-run", drive=backup)
    assert copied["inputs"] == initial["inputs"] and copied["status"] == "missing_runtime"


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve())
    print("Local archive and chat import, purpose separation, approval and offline run checks passed")
