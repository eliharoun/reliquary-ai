"""Opt-in native starter reviews. Only --save-and-chat approves a download."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

from gallery_host import compile_host
import live_pair
import live_qwen


def starter(root, spec, size, approve):
    if not __debug__:
        raise RuntimeError("Run without Python optimization")
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root / "state"))

    def cli(*args):
        result = subprocess.run(["target/debug/rlq", "--json", "--vault", root / "vault", *args],
                                env=dict(env, RELIQUARY_OFFLINE="1"), stdin=subprocess.DEVNULL,
                                capture_output=True, check=True, timeout=60)
        return json.loads(result.stdout)["data"]

    mode = "--starter-save" if approve else "--starter-review"
    subprocess.run([root / "preview", root, mode, spec.REPO, spec.REV,
                    spec.FILE, spec.PIN[0], str(spec.PIN[1]), str(size)],
                   env=env, check=True, timeout=1200 if approve else 180, stdin=subprocess.DEVNULL)
    models = cli("list")["models"]
    if approve:
        model, = models
        assert model["confirmed"]
        return model["id"]
    assert models == []


def prepare(root):
    created = subprocess.run(["target/debug/rlq", "--json", "--vault", root / "vault", "vault", "create", "--yes"],
                   env=dict(HOME=str(root), RELIQUARY_HOME=str(root / "state"), RELIQUARY_OFFLINE="1"),
                   stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, check=True, timeout=60)
    compile_host(root, {})
    return json.loads(created.stdout)["data"]["vault_id"]


def exercise(root, save):
    prepare(root)
    starter(root, live_pair, 144821399, False)
    model = starter(root, live_qwen, 491416231, save)
    if save:
        live_qwen.exercise(root, model, native_import=True)


if __name__ == "__main__":
    if not __debug__ or sys.argv[1:] not in ([], ["--save-and-chat"]):
        raise SystemExit("Use enabled assertions and optionally --save-and-chat")
    if os.environ.get("RELIQUARY_OFFLINE") == "1":
        raise SystemExit("Online review requires offline mode off.")
    save = sys.argv[1:] == ["--save-and-chat"]
    if save:
        if os.environ.get("RLQ_LIVE_BROWSER") == "1":
            chrome = os.environ.get("RLQ_TEST_CHROME")
            if not chrome or not Path(chrome).is_absolute() or not os.access(chrome, os.X_OK):
                raise SystemExit("Set RLQ_TEST_CHROME to the installed Chrome executable")
            subprocess.run(["node", "-e", "require('playwright').chromium.executablePath()"],
                           check=True, timeout=10, stdin=subprocess.DEVNULL)
        live_qwen.verify()
    with tempfile.TemporaryDirectory(dir="/private/tmp") as tmp:
        exercise(Path(tmp).resolve(), save)
