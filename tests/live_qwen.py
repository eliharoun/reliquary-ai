"""Opt-in macOS live trial. Uses a new vault and provider store for one pinned model."""
import json
from pathlib import Path
import subprocess
import sys
import tempfile
from uuid import UUID

from contracts.live_ollama import fingerprint, import_copy, isolated_server, own, verify
from contracts.qwen_gallery import exercise as chat
from contracts.switch_gallery import SwitchingGallery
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


def import_in_window(root, vault, models, model, source, server, *, trial="qwen", pin=PIN):
    if not __debug__ or trial not in {"qwen", "smollm", "deepseek", "qwen35"} or fingerprint(source) != pin:
        raise RuntimeError("Expected an independently verified public model")
    gallery = SwitchingGallery(root, vault, models, server, own)
    # Ollama binds the port before its startup checks finish.
    assert gallery._inventory("/api/tags", timeout=30) == []
    assert gallery._inventory("/api/ps") == []
    assert not list(models.glob("manifests/**/latest"))
    own(server)
    subprocess.run([root / "preview", root, f"--ollama-{trial}-import", models, model],
                   env=dict(HOME=str(root), RELIQUARY_HOME=str(root / "state")),
                   stdin=subprocess.DEVNULL, check=True, timeout=420)
    return verify_import(root, models, source, gallery, trial, pin)


def verify_import(root, models, source, gallery, trial, pin):
    assert gallery._inventory("/api/ps") == []
    row, = gallery._inventory("/api/tags")
    manifest, = models.glob("manifests/registry.ollama.ai/reliquary/*/latest")
    key = manifest.parent.name
    assert UUID(key).version == 7 and str(UUID(key)) == key
    assert row["name"] == row["model"] == f"reliquary/{key}:latest"
    assert row["digest"] == fingerprint(manifest)[0]
    layer, = [entry for entry in json.loads(manifest.read_bytes())["layers"]
              if entry["mediaType"] == "application/vnd.ollama.image.model"]
    assert layer["digest"] == "sha256:" + pin[0] and layer["size"] == pin[1]
    blob = models / "blobs" / ("sha256-" + pin[0])
    assert not blob.samefile(source) and fingerprint(blob) == pin
    assert not (root / "state/chat-history").exists()
    print(f"Verified separate {trial} copy, native answer, empty memory and no history", flush=True)
    return manifest.relative_to(models).as_posix()


def exercise(root, model, *, native_import=False):
    if not __debug__:
        raise RuntimeError("Run without Python optimization")
    vault = root / "vault"
    source, = vault.glob("models/*/*/files/" + FILE)
    before = source.stat()
    assert fingerprint(source) == PIN
    print("Verified the archived Qwen GGUF against its independent pin", flush=True)
    compile_host(root, {})
    with tempfile.TemporaryDirectory(dir=root) as tmp, isolated_server(Path(tmp) / "ollama") as (models, server):
        if native_import:
            item = import_in_window(root, vault, models, model, source, server)
        else:
            item = import_copy(root, vault, models, model, source, server, by_id=True)
        chat(root, vault, models, model, item, server, own)
    assert source.stat() == before and fingerprint(source) == PIN
    assert not list((root / "state").glob("session-*"))
    print("Original Qwen weights intact and private provider stopped")


if __name__ == "__main__":
    if not __debug__ or sys.argv[1:] not in (["--download-and-run"], ["--download-and-run-in-app"]):
        raise SystemExit("Requires --download-and-run or --download-and-run-in-app and enabled assertions")
    verify()
    with tempfile.TemporaryDirectory(dir="/private/tmp") as folder:
        root = Path(folder)
        exercise(root, download(root), native_import=sys.argv[1] == "--download-and-run-in-app")
