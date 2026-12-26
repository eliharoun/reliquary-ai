"""Opt-in disposable Qwen weight trial only. Requires prior public download approval."""
from pathlib import Path
import hashlib
import json
import subprocess
import sys
import tempfile
import time

binary = Path(sys.argv[1]).resolve(strict=True)
expected = json.loads(Path("data/helpers.json").read_bytes())["candidates"][0]
assert expected["repo"] == "unsloth/Qwen3.5-2B-GGUF" and 1<<30 <= expected["weight_bytes"] <= 2<<30
with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp).resolve()
    vault = root/"vault"
    env = dict(PATH="/usr/bin:/bin", HOME=str(root), RELIQUARY_HOME=str(root/"home"))

    def run(*args):
        result = subprocess.run([binary, "--json", "--vault", vault, *args], env=env,
                                capture_output=True, timeout=1200)
        response = json.loads(result.stdout)
        if result.returncode:
            raise RuntimeError((result.returncode, response.get("error", {}).get("code")))
        return response["data"]

    run("vault", "create", "--yes")
    def preview():
        view = run("--offline", "ask", "review", "--dry-run")
        assert not view["disclosed"] and not view["execution"] and not view["qualified"]
        helper = view["helper"]
        assert helper["selected"] is None
        item, = [c for c in helper["inventory"]["candidates"] if c["sha256"]==expected["sha256"]]
        return item

    candidate = preview()
    assert not candidate["pinned_entry_verified"]
    args = candidate["save_preview"][1:-1]
    assert args == ["save", expected["repo"], "--revision", expected["revision"],
                    "--variant", expected["path"]]
    plan = run(*args, "--dry-run")
    selected = plan["remote"]["selected"]
    weights, = [f for f in selected if f["role"]=="weights"]
    assert plan["remote"]["revision"]==expected["revision"]
    assert weights["algorithm"]=="sha256" and weights["hash"]==expected["sha256"]
    assert weights["path"]==expected["path"] and weights["size"]==expected["weight_bytes"]
    assert plan["download_bytes"] <= 2<<30 and not plan["execution"]
    assert plan["peak_bytes"]+(2<<30)>=candidate["minimum_free_bytes"]
    print("Pinned public plan", plan["download_bytes"], plan["peak_bytes"], flush=True)
    approved = root/"plan.json"
    approved.write_text(json.dumps(plan))
    start = time.monotonic()
    run("--apply-plan", approved, "--yes", *args)
    print("Sealed in seconds", round(time.monotonic()-start, 2), flush=True)
    weight, = (vault/"models").rglob(expected["path"])
    with weight.open("rb") as f:
        assert hashlib.file_digest(f, "sha256").hexdigest() == expected["sha256"]
    item = preview()
    assert item["weight_verified_locally"] and item["pinned_entry_verified"] and "save_preview" not in item
    with weight.open("r+b") as f:
        f.write(b"bad!")
    item = preview()
    assert not item["weight_verified_locally"] and not item["pinned_entry_verified"]
    print("Pinned Qwen entry, independent digest and damage refusal passed. No inference.")
