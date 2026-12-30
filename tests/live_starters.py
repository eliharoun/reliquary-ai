"""Opt-in native review of the two pinned GGUF cards. No download approval."""
import os
from pathlib import Path
import subprocess
import tempfile

from gallery_finish import cli, environment
from gallery_host import compile_host
import live_pair
import live_qwen


def exercise(root):
    cli(root, "vault", "create", "--yes")
    compile_host(root, {})
    env = environment(root)
    del env["RELIQUARY_OFFLINE"]
    for spec, size in [(live_pair, 144821399), (live_qwen, 491416231)]:
        subprocess.run([root / "preview", root, "--starter-review", spec.REPO, spec.REV,
                        spec.FILE, spec.PIN[0], str(spec.PIN[1]), str(size)],
                       env=env, check=True, timeout=180, stdin=subprocess.DEVNULL)


if __name__ == "__main__":
    if os.environ.get("RELIQUARY_OFFLINE") == "1":
        raise SystemExit("Online review requires offline mode off.")
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve())
