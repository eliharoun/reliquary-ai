"""Exercise the signed rehearsal grants without an inference service."""
from contextlib import nullcontext
import os
import sys
from pathlib import Path
import subprocess
import tempfile

from cpu_fixtures import prepare
from unittest.mock import patch

from contracts.live_ollama import server_environment
from contracts.trial_watch import watch
from helper_residency import check_cpu_options, test_binary


def exercise():
    with patch.dict(os.environ, LLAMA_ARG_CACHE_RAM="8192", GGML_METAL_DEVICES="1"):
        ordinary = server_environment("home", "models", cpu_trial=False)
        cpu = server_environment("home", "models", cpu_trial=True)
    assert "GGML_METAL_DEVICES" not in ordinary and "LLAMA_ARG_CACHE_RAM" not in ordinary
    assert cpu == dict(ordinary, GGML_METAL_DEVICES="0", LLAMA_ARG_CACHE_RAM="0")
    check_cpu_options(["-ngl", "0"])
    for extra in (["--cache-ram", "100"], ["-cram", "1"], ["--cache-ram=64"], ["-ngl", "1"]):
        try:
            check_cpu_options(["-ngl", "0", *extra])
        except AssertionError:
            continue
        raise AssertionError("Accepted an overridden CPU trial setting")
    harness = test_binary()
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp).resolve()
        ids = prepare(root)
        env = dict(os.environ, RELIQUARY_OFFLINE="1", RLQ_CPU_FIXTURE=str(root), **ids)
        test = [harness, "brain::evaluation::provider::rehearsal::scenario::signed_previews",
                "--exact", "--ignored"]
        def snapshot():
            return {p: (s.st_ino, s.st_size, s.st_mtime_ns, s.st_mode)
                    for p in (root / "scenario").rglob("*") for s in [p.lstat()]}
        observer = watch([root / "scenario"]) if sys.platform == "darwin" else nullcontext()
        with observer:
            before = snapshot()
            output = subprocess.run(test, env=env, timeout=300, capture_output=True, text=True)
            if output.returncode or "1 passed" not in output.stdout:
                raise RuntimeError("Signed previews failed")
            assert before == snapshot()
            for key in ids:
                changed = dict(env)
                changed[key] = ids["RLQ_TRIAL_JOB" if key != "RLQ_TRIAL_JOB" else "RLQ_TRIAL_SAVE"]
                rejected = subprocess.run(test, env=changed, timeout=30, capture_output=True, text=True)
                assert rejected.returncode != 0 and "1 failed" in rejected.stdout
                assert before == snapshot()
        print("25 offline inspections completed with signed grants. Swapped handles refused.")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Requires enabled assertions")
    exercise()
