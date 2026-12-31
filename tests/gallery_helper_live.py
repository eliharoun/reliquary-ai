"""Disposable Mac helper trial. Only --download omits isolated local inference.

Use --catalog-chat with the Qwen digest to start in Browse. --receipt-chat
starts from Local AI helpers. Each downloads a separate disposable copy.
"""
import hashlib
import json
import os
from pathlib import Path
import select
import stat
import subprocess
import sys
import tempfile
from uuid import UUID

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
        "--download", "--save-and-chat", "--receipt-chat", "--catalog-chat", "--cpu-preflight", "--cpu-pairs", "--cpu-pairs-review", "--cpu-rehearsal", "--cpu-review"
    ) or (args[0] in ("--save-and-chat", "--receipt-chat", "--catalog-chat") and args[1] != DIGEST):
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


def verify_entry(vault, env, digest):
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
    return model["id"], weight


def verify_saved(root, vault, env, drive, digest=DIGEST):
    model, _ = verify_entry(vault, env, digest)
    flag = "--verified-helper" if digest == DIGEST else "--verified-gemma"
    subprocess.run([root / "preview", root, flag, drive, model],
                   env=dict(env, RELIQUARY_OFFLINE="1"), check=True, timeout=360)
    return model


def receipt_chat(root, vault, env, drive, *, catalog=False):
    model = run_receipt(root, vault, env, drive, "qwen35", (DIGEST, WEIGHTS[DIGEST][1]),
                        lambda: verify_entry(vault, env, DIGEST), catalog=catalog)
    assert verify_saved(root, vault, env, drive) == model
    print("Single-window Qwen download, receipt, import, answer and unload passed")


def run_receipt(root, vault, env, drive, trial, pin, inspect, *, catalog=False):
    if not __debug__ or trial not in ("qwen25", "qwen35", "deepseek"):
        raise RuntimeError("Requires a pinned model and enabled assertions")
    from contracts.live_ollama import fingerprint, isolated_server, own
    from contracts.switch_gallery import SwitchingGallery
    from live_qwen import verify_import

    with isolated_server(root / "provider") as (models, server):
        gallery = SwitchingGallery(root, vault, models, server, own)

        def require_empty():
            own(server)
            assert gallery._inventory("/api/tags", timeout=30) == []
            assert gallery._inventory("/api/ps") == []
            assert not list(models.glob("manifests/**/latest"))

        require_empty()
        route = "qwen35-catalog" if catalog and trial == "qwen35" else trial
        with subprocess.Popen([root / "preview", root, f"--{route}-journey", models, drive],
                              env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, bufsize=0) as window:
            try:
                if not select.select([window.stdout], [], [], 1500)[0] or window.stdout.read(128) != b"CHECK_RECEIPT\n":
                    raise RuntimeError("Expected a verified receipt before provider review")
                model, source = inspect()
                assert UUID(model).version == 7 and str(UUID(model)) == model
                before = source.stat()
                require_empty()
                window.stdin.write((model + "\n").encode("ascii"))
                window.stdin.close()
                if window.wait(timeout=540):
                    # Only expose known operation names and UI states, never WebKit exceptions.
                    trace = window.stdout.read(2048).decode("ascii", errors="ignore")
                    allowed = {"list", "helpers", "helperdownload", "repository", "hub", "approve", "providercheck",
                               "ollamafolder", "ollamaimport", "ollamamemory", "askpreview",
                               "ollamaask", "ollamachat", "ollamaturn", "ollamaend", "cancel"}
                    steps = [item for item in trace.split('"') if item in allowed]
                    states = {"PLAN_CHANGED", "PLAN_EXPIRED", "CHECK_INCOMPLETE", "UNKNOWN_IDENTITY",
                              "INVALID_INPUT", "UNSUPPORTED", "OFFLINE", "BUSY", "INSUFFICIENT_SPACE",
                              "providerError", "providerResults", "ollamaMemoryReview", "ollamaMemoryError",
                              "ollamaLoaded", "ollamaUnloaded", "ollamaConversation", "ollamaImported",
                              "ollamaReview", "ollamaAskResult", "ollamaAskError", "ollamaAskReview"}
                    state = next((key for key in states if "Public window state " + key in trace), "unknown")
                    raise RuntimeError(f"Native receipt trial failed ({window.returncode}, {state}, {steps})")
            finally:
                if window.poll() is None:
                    window.kill()
                    window.wait()
        verify_import(root, models, source, gallery, trial, pin)
    assert source.stat() == before and fingerprint(source) == pin
    assert not list((root / "state").glob("session-*"))
    return model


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
    journey = sys.argv[1] in ("--receipt-chat", "--catalog-chat")
    chat = journey or sys.argv[1] == "--save-and-chat"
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
        if journey:
            return receipt_chat(root, vault, env, drive, catalog=sys.argv[1] == "--catalog-chat")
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
