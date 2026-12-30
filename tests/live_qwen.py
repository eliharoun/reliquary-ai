"""Opt-in macOS live trial. Uses a new vault and provider store for one pinned model."""
import json
from pathlib import Path
import subprocess
import sys
import tempfile

from contracts.live_ollama import fingerprint, import_copy, isolated_server, own, verify
from contracts.qwen_gallery import exercise as chat
from gallery_host import compile_host

REPO = "Qwen/Qwen2.5-0.5B-Instruct-GGUF"
REV = "9217f5db79a29953eb74d5343926648285ec7e67"
FILE = "qwen2.5-0.5b-instruct-q4_k_m.gguf"
PIN = ("74a4da8c9fdbcd15bd1f6d01d621410d31c6fc00986f5eb687824e7b93d7a9db", 491400032)


def download(root):
    def cli(*args):
        result = subprocess.run(["target/debug/rlq", "--json", "--vault", root / "vault", *args],
                                env=dict(HOME=str(root), RELIQUARY_HOME=str(root / "state")),
                                stdin=subprocess.DEVNULL, capture_output=True, check=True, timeout=1200)
        return json.loads(result.stdout)["data"]

    cli("vault", "create", "--yes")
    save = ["save", REPO, "--revision", REV, "--variant", "Q4_K_M", "--name", "qwen-trial"]
    plan = cli(*save, "--dry-run")
    assert plan["download_bytes"] == 491416231 and not plan["execution"]
    assert plan["input"]["repo"] == REPO and plan["remote"]["revision"] == REV
    licence, card, weights = plan["remote"]["selected"]
    assert licence == dict(path="LICENSE", size=11343, role="licence", algorithm="git-blob-sha1",
                           hash="6634c8cc3133b3848ec74b9f275acaaa1ea618ab")
    assert card == dict(path="README.md", size=4856, role="card", algorithm="git-blob-sha1",
                        hash="6c5b52e47b307cc84626fe22508f95e1cf617488")
    assert weights == dict(algorithm="sha256", hash=PIN[0], path=FILE, role="weights", size=PIN[1])
    review = root / "plan.json"
    review.write_text(json.dumps(plan))
    return cli("--apply-plan", review, "--yes", *save)["model_id"]


def exercise(root, model):
    if not __debug__:
        raise RuntimeError("Run without Python optimization")
    vault = root / "vault"
    source, = vault.glob("models/*/*/files/" + FILE)
    before = source.stat()
    assert fingerprint(source) == PIN
    print("Verified the archived Qwen GGUF against its independent pin", flush=True)
    compile_host(root, {})
    with tempfile.TemporaryDirectory(dir=root) as tmp, isolated_server(Path(tmp) / "ollama") as (models, server):
        item = import_copy(root, vault, models, model, source, server, by_id=True)
        chat(root, vault, models, model, item, server, own)
    assert source.stat() == before and fingerprint(source) == PIN
    assert not list((root / "state").glob("session-*"))
    print("Original Qwen weights intact and private provider stopped")


if __name__ == "__main__":
    if not __debug__ or sys.argv[1:] != ["--download-and-run"]:
        raise SystemExit("Requires --download-and-run and enabled assertions")
    verify()
    with tempfile.TemporaryDirectory(dir="/private/tmp") as folder:
        root = Path(folder)
        exercise(root, download(root))
