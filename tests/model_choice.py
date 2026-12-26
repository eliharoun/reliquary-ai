"""Model names can collide. Only choose an exact stable identity."""
import json
import os
from pathlib import Path
import subprocess
import tempfile


def check(root, binary):
    vault = root / "vault"
    env = dict(RELIQUARY_HOME=str(root / "home"), RELIQUARY_VAULT=str(vault),
               RELIQUARY_OFFLINE="1", HOME=str(root))

    def call(*args, code=0, plain=False):
        p = subprocess.run([binary, "--plain" if plain else "--json", *args],
                           env=env, capture_output=True, timeout=20)
        assert p.returncode == code, (args, p.returncode, p.stdout[:400], p.stderr[:300])
        if plain:
            return p.stdout + p.stderr
        return json.loads(p.stdout)["error" if code else "data"]

    def add(label, data):
        src = root / data
        src.mkdir()
        (src / "payload").write_text(data)
        return call("add", src, "--name", label, "--yes")["model_id"]

    call("vault", "create", "--yes")
    a = add("shared", "one")
    b = add("shared", "two")
    ids = sorted([a, b])
    def snapshot():
        return {p: p.stat().st_mtime_ns for p in root.rglob("*")}

    before = snapshot()
    for args in [("remove", "shared", "--yes"), ("check", "shared", "--quick"),
                 ("fit", "shared"), ("list", "shared")]:
        error = call(*args, code=4)
        assert error["code"] == "MODEL_AMBIGUOUS" and error["model_ids"] == ids, error
        assert error["next"] == ["rlq list " + i for i in ids]
    text = call("list", "shared", code=4, plain=True)
    assert all(i.encode() in text for i in ids) and b"\x1b" not in text
    assert before == snapshot()
    other = add(a, "third")
    assert [m["id"] for m in call("list", a)["models"]] == [a]
    assert call("check", a, "--quick")["model"]["id"] == a
    vault.rename(root / "disconnected")
    assert call("list", "shared", code=4)["model_ids"] == ids
    assert [m["id"] for m in call("list", a)["models"]] == [a]
    (root / "disconnected").rename(vault)
    call("remove", a, "--yes")
    assert sorted(m["id"] for m in call("list")["models"]) == sorted([b, other])
    call("remove", a, "--yes", code=3)


for alias in ("rlq", "reliquary"):
    with tempfile.TemporaryDirectory() as tmp:
        check(Path(tmp).resolve(), Path("target/debug") / alias)
print("Ambiguous write refusal, read guidance, offline history and UUID names passed")
