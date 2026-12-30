"""Disposable Mac helper trial. Only --download omits isolated local inference."""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

from gallery_host import compile_host

DIGEST = "aaf42c8b7c3cab2bf3d69c355048d4a0ee9973d48f16c731c0520ee914699223"
FILE = "Qwen3.5-2B-Q4_K_M.gguf"


def offline(vault, env, *args):
    result = subprocess.run(
        ["target/debug/rlq", "--offline", "--json", "--vault", vault, *args],
        env=env, stdin=subprocess.DEVNULL, check=True, capture_output=True, timeout=240,
    )
    return json.loads(result.stdout)["data"]


def verify_cache(vault, env, model):
    for tokens, cache in [(512, 26492928), (513, 29638656), (8192, 120864768)]:
        row, = offline(vault, env, "fit", model, "--context", str(tokens), "--on", "16GB Mac")["estimates"]
        estimate = row["estimate"]
        assert not estimate["qualified"] and estimate["kv_bytes"] == cache
        assert estimate["minimum_bytes"] == 1280835840 + 2**30 + cache
    print("Offline single-sequence hybrid cache estimates passed")


def verify_saved(root, vault, env, drive):
    weight, = (vault / "models").rglob(FILE)
    assert weight.stat().st_size == 1280835840
    with weight.open("rb") as stream:
        assert hashlib.file_digest(stream, "sha256").hexdigest() == DIGEST
    report = offline(vault, env, "ask", "Review helper candidates", "--dry-run")
    candidate, = (c for c in report["helper"]["inventory"]["candidates"] if c["sha256"] == DIGEST)
    assert candidate["weight_verified_locally"] and candidate["pinned_entry_verified"]
    assert report["helper"]["selected"] is None and not report["execution"]
    print("Independent weight hash and offline pinned entry passed. No inference.")
    model, = offline(vault, env, "list")["models"]
    assert model["confirmed"]
    verify_cache(vault, env, model["id"])
    subprocess.run([root / "preview", root, "--verified-helper", drive, model["id"]],
                   env=dict(env, RELIQUARY_OFFLINE="1"), check=True, timeout=360)
    return model["id"]


def main():
    if sys.platform != "darwin" or not __debug__ or sys.argv[1:] not in (
        ["--download", DIGEST], ["--save-and-chat", DIGEST], ["--cpu-preflight", DIGEST], ["--cpu-rehearsal", DIGEST],
        ["--cpu-review", DIGEST]
    ):
        raise SystemExit("Requires --download, --save-and-chat, --cpu-preflight, --cpu-rehearsal or --cpu-review followed by the pinned Qwen SHA-256")
    reviewing = sys.argv[1] == "--cpu-review"
    if reviewing:
        from contracts.cpu_rehearsal import require_terminal
        require_terminal()
    if os.environ.get("RELIQUARY_OFFLINE") == "1":
        raise SystemExit("Online review requires offline mode off.")
    if b"RLQ_FIXTURE_PORT" in Path("target/debug/examples/gallery").read_bytes():
        raise SystemExit("Build the ordinary HTTPS gallery first")
    chat = sys.argv[1] == "--save-and-chat"
    cpu = reviewing or sys.argv[1] in ("--cpu-preflight", "--cpu-rehearsal")
    if chat or cpu:
        from contracts.live_ollama import verify
        import live_smollm
        verify()
    with tempfile.TemporaryDirectory(dir="/private/tmp") as tmp:
        root = Path(tmp).resolve()
        vault = root / "vault"
        env = dict(HOME=str(root), RELIQUARY_HOME=str(root / "state"))
        compile_host(root, env)

        drive = offline(vault, env, "vault", "create", "--yes")["vault_id"]
        subprocess.run([root / "preview", root, "--download-qwen", drive],
                       env=env, check=True, timeout=1500)
        model = verify_saved(root, vault, env, drive)
        if cpu:
            import helper_residency
            helper_residency.exercise(root, model, rehearsal=reviewing or sys.argv[1] == "--cpu-rehearsal",
                                      review_replies=reviewing)
        elif chat:
            live_smollm.exercise(root, model, filename=FILE, pin=(DIGEST, 1280835840), native_import="qwen35")


if __name__ == "__main__":
    main()
