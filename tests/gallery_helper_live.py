"""Disposable Mac helper trial. Only --download omits isolated local inference."""
import hashlib
import json
import os
from pathlib import Path
import stat
import subprocess
import sys
import tempfile

from gallery_host import compile_host

DIGEST = "aaf42c8b7c3cab2bf3d69c355048d4a0ee9973d48f16c731c0520ee914699223"
FILE = "Qwen3.5-2B-Q4_K_M.gguf"
GEMMA = "8e30dff3ac4c8434c49a7036fa15564bdbb6044e42bf04550bf1a096ad7e6a52"
WEIGHTS = {
    DIGEST: (FILE, 1280835840),
    GEMMA: ("gemma-4-E2B-it-Q4_0.gguf", 2841481184),
}


def check_import_worker(worker):
    # Fail before downloading. The actual import independently checks every ancestor.
    worker = worker.resolve(strict=True)
    for entry in (worker, *worker.parents):
        meta = entry.lstat()
        kind = stat.S_ISREG if entry == worker else stat.S_ISDIR
        if not kind(meta.st_mode) or meta.st_uid not in (0, os.geteuid()) or meta.st_mode & 0o022:
            raise SystemExit("Build the gallery under a trusted directory before importing.")


def selection(args):
    if len(args) != 2 or args[1] not in WEIGHTS or args[0] not in (
        "--download", "--save-and-chat", "--cpu-preflight", "--cpu-pairs", "--cpu-pairs-review", "--cpu-rehearsal", "--cpu-review"
    ) or (args[0] == "--save-and-chat" and args[1] != DIGEST):
        raise SystemExit("Choose a trial and an exact pinned SHA-256. The chat trial requires Qwen.")
    return args[1]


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


def verify_saved(root, vault, env, drive, digest=DIGEST):
    filename, size = WEIGHTS[digest]
    weight, = (vault / "models").rglob(filename)
    assert weight.stat().st_size == size
    with weight.open("rb") as stream:
        assert hashlib.file_digest(stream, "sha256").hexdigest() == digest
    report = offline(vault, env, "ask", "Review helper candidates", "--dry-run")
    candidate, = (c for c in report["helper"]["inventory"]["candidates"] if c["sha256"] == digest)
    assert candidate["weight_verified_locally"] and candidate["pinned_entry_verified"]
    assert report["helper"]["selected"] is None and not report["execution"]
    print("Independent weight hash and offline pinned entry passed. No inference.")
    model, = offline(vault, env, "list")["models"]
    assert model["confirmed"]
    if digest == DIGEST:
        verify_cache(vault, env, model["id"])
    flag = "--verified-helper" if digest == DIGEST else "--verified-gemma"
    subprocess.run([root / "preview", root, flag, drive, model["id"]],
                   env=dict(env, RELIQUARY_OFFLINE="1"), check=True, timeout=360)
    return model["id"]


def main():
    if sys.platform != "darwin" or not __debug__:
        raise SystemExit("Requires macOS with assertions enabled")
    digest = selection(sys.argv[1:])
    reviewing = sys.argv[1] == "--cpu-review"
    pair_review = sys.argv[1] == "--cpu-pairs-review"
    if reviewing or pair_review:
        from contracts.cpu_rehearsal import require_terminal
        require_terminal()
    if os.environ.get("RELIQUARY_OFFLINE") == "1":
        raise SystemExit("Online review requires offline mode off.")
    if b"RLQ_FIXTURE_PORT" in Path("target/debug/examples/gallery").read_bytes():
        raise SystemExit("Build the ordinary HTTPS gallery first")
    chat = sys.argv[1] == "--save-and-chat"
    cpu = reviewing or sys.argv[1] in ("--cpu-preflight", "--cpu-pairs", "--cpu-pairs-review", "--cpu-rehearsal")
    if chat:
        check_import_worker(Path("target/debug/examples/gallery"))
        if os.environ.get("RLQ_GALLERY_CACHED_ASK") == "1":
            fixture = Path("target/fixture-rlq")
            if not fixture.is_file() or b"RLQ_FIXTURE_PORT" not in fixture.read_bytes():
                raise SystemExit("Build target/fixture-rlq before the cached estimate trial.")
    if chat or cpu:
        from contracts.live_ollama import require_free_port, verify
        import live_smollm
        verify()
        require_free_port()
    with tempfile.TemporaryDirectory(dir="/private/tmp") as tmp:
        root = Path(tmp).resolve()
        vault = root / "vault"
        env = dict(HOME=str(root), RELIQUARY_HOME=str(root / "state"))
        compile_host(root, env)

        drive = offline(vault, env, "vault", "create", "--yes")["vault_id"]
        flag = "--download-qwen" if digest == DIGEST else "--download-gemma"
        subprocess.run([root / "preview", root, flag, drive],
                       env=env, check=True, timeout=1500)
        model = verify_saved(root, vault, env, drive, digest)
        if cpu:
            import helper_residency
            helper_residency.exercise(root, model, rehearsal=reviewing or sys.argv[1] == "--cpu-rehearsal",
                                      review_replies=reviewing, weight_digest=digest,
                                      pairs=pair_review or sys.argv[1] == "--cpu-pairs", pair_review=pair_review)
        elif chat:
            live_smollm.exercise(root, model, filename=FILE, pin=(DIGEST, 1280835840), native_import="qwen35")


if __name__ == "__main__":
    main()
