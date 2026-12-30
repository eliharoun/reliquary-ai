"""Open another computer's vault in a fresh offline gallery and confirm one exact copy."""
from hashlib import sha256
import json
from pathlib import Path
import subprocess
import tempfile

from gallery_host import compile_host
from local_chat import weights


def trial(root):
    vault = root / "Travel"
    proof = root / "Independent records"
    issuer = root / "issuer"
    receiver = root / "receiver"
    issuer.mkdir(mode=0o700)
    receiver.mkdir(mode=0o700)

    def environment(home):
        return dict(HOME=str(home), RELIQUARY_HOME=str(home / "profile"),
                    RELIQUARY_OFFLINE="1", RELIQUARY_LANGUAGE="en", PATH="/usr/bin:/bin")

    def cli(home, *args):
        raw = subprocess.check_output(
            ["target/debug/rlq", "--json", "--vault", vault, *args],
            env=environment(home), stdin=subprocess.DEVNULL, timeout=60)
        return json.loads(raw)["data"]

    cli(issuer, "vault", "create", "--yes")
    for name in ("first", "second"):
        source = issuer / name
        source.mkdir()
        (source / "weights.gguf").write_bytes(weights())
        cli(issuer, "add", source, "--source", "folder-chat", "--yes")
    first, second = cli(issuer, "list")["models"]
    assert first["content_id"] == second["content_id"] and first["id"] != second["id"]
    model = second["id"]
    receipt = cli(issuer, "recovery", "export", model, "--to", proof, "--with-index", "--yes")
    digest = receipt["identity_sha256"]
    assert sha256((proof / "identity.json").read_bytes()).hexdigest() == digest

    def snapshot():
        return {p: (p.stat().st_ino, p.stat().st_mtime_ns, p.read_bytes() if p.is_file() else None)
                for base in (vault, proof, issuer) for p in base.rglob("*")}

    before = snapshot()
    compile_host(root, {})
    subprocess.run([root / "preview", root, "--arrival", vault, proof, model, digest],
                   check=True, env=environment(receiver), timeout=90)
    assert snapshot() == before
    assert {m["id"]: m["confirmed"] for m in cli(receiver, "list")["models"]} == {
        first["id"]: False, model: True}
    assert not (receiver / "profile/identity.key").exists()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        trial(Path(tmp).resolve())
