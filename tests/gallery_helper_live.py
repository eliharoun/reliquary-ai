"""Explicitly opted-in, disposable Mac gallery download. No model execution."""
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile

from gallery_host import compile_host

DIGEST = "aaf42c8b7c3cab2bf3d69c355048d4a0ee9973d48f16c731c0520ee914699223"


def main():
    if sys.platform != "darwin" or sys.argv[1:] != ["--download", DIGEST] or not __debug__:
        raise SystemExit("Requires explicit Mac download consent for the pinned Qwen weight")
    if b"RLQ_FIXTURE_PORT" in Path("target/debug/examples/gallery").read_bytes():
        raise SystemExit("Build the ordinary HTTPS gallery first")
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp).resolve()
        vault = root / "Travel"
        env = dict(HOME=str(root), RELIQUARY_HOME=str(root / "profile"))
        compile_host(root, env)

        def offline(*args):
            result = subprocess.run(
                ["target/debug/rlq", "--offline", "--json", "--vault", vault, *args],
                env=env, stdin=subprocess.DEVNULL, check=True, capture_output=True, timeout=240,
            )
            return json.loads(result.stdout)["data"]

        drive = offline("vault", "create", "--yes")["vault_id"]
        subprocess.run([root / "preview", root, "--download-qwen", drive],
                       env=env, check=True, timeout=1500)
        weight, = (vault / "models").rglob("Qwen3.5-2B-Q4_K_M.gguf")
        assert weight.stat().st_size == 1280835840
        with weight.open("rb") as stream:
            assert hashlib.file_digest(stream, "sha256").hexdigest() == DIGEST
        report = offline("ask", "Review helper candidates", "--dry-run")
        candidate, = (c for c in report["helper"]["inventory"]["candidates"] if c["sha256"] == DIGEST)
        assert candidate["weight_verified_locally"] and candidate["pinned_entry_verified"]
        assert report["helper"]["selected"] is None and not report["execution"]
        print("Independent weight hash and offline pinned entry passed. No inference.")


if __name__ == "__main__":
    main()
