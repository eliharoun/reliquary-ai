"""Explicit Apple silicon trial with two real models in a disposable store."""
import json
from pathlib import Path
import subprocess
import sys
import tempfile

from contracts.live_ollama import fingerprint, import_copy, isolated_server, own, verify
from contracts.live_switch import exercise as switch, router_binary
import live_qwen

REPO = "bartowski/SmolLM2-135M-Instruct-GGUF"
REV = "09816acd5d99df7be770d85ea30822623dab342c"
FILE = "SmolLM2-135M-Instruct-Q8_0.gguf"
PIN = ("5a1395716f7913741cc51d98581b9b1228d80987a9f7d3664106742eb06bba83", 144811360)


def second(root):
    def cli(*args):
        result = subprocess.run(["target/debug/rlq", "--json", "--vault", root / "vault", *args],
                                env=dict(HOME=str(root), RELIQUARY_HOME=str(root / "state")),
                                stdin=subprocess.DEVNULL, capture_output=True, timeout=1200)
        report = json.loads(result.stdout)
        if result.returncode:
            raise RuntimeError(report["error"]["code"])
        return report["data"]

    save = ["save", REPO, "--revision", REV, "--variant", FILE, "--name", "smollm-trial"]
    plan = cli(*save, "--dry-run")
    assert plan["download_bytes"] == 144821399 and not plan["execution"]
    assert plan["input"]["repo"] == REPO and plan["remote"]["revision"] == REV
    card, weights = plan["remote"]["selected"]
    assert card == dict(path="README.md", size=10039, role="card", algorithm="git-blob-sha1",
                        hash="21ee370e26e197f591ef3e1d288b9d91eb8ce3e7")
    assert weights == dict(algorithm="sha256", hash=PIN[0], path=FILE, role="weights", size=PIN[1])
    review = root / "smollm-plan.json"
    review.write_text(json.dumps(plan))
    return cli("--apply-plan", review, "--yes", *save)["model_id"]


def exercise(root, first, other):
    vault = root / "vault"
    originals = []
    entries = []
    with tempfile.TemporaryDirectory(dir=root) as tmp, isolated_server(Path(tmp) / "ollama") as (models, server):
        for model, name, pin in [(first, live_qwen.FILE, live_qwen.PIN), (other, FILE, PIN)]:
            source, = vault.glob("models/*/*/files/" + name)
            assert fingerprint(source) == pin
            originals.append((source, source.stat(), pin))
            own(server)
            item = import_copy(root, vault, models, model, source, server, by_id=True)
            entries.append((model, item))
        switch(root, vault, models, server, own, entries, public=True)
    for source, before, pin in originals:
        assert source.stat() == before and fingerprint(source) == pin
    assert not list((root / "state").glob("session-*"))
    print("Qwen and SmolLM2 archives intact, private provider stopped")


if __name__ == "__main__":
    import os
    if not __debug__ or sys.argv[1:] != ["--download-and-run"] or os.environ.get("RLQ_LIVE_SWITCH") != "1":
        raise SystemExit("Requires RLQ_LIVE_SWITCH=1, --download-and-run and enabled assertions")
    verify()
    router_binary()
    with tempfile.TemporaryDirectory(dir="/private/tmp") as folder:
        root = Path(folder)
        first = live_qwen.download(root)
        exercise(root, first, second(root))
