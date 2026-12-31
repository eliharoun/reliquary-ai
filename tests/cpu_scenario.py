"""Exercise the signed rehearsal grants without an inference service."""
from contextlib import nullcontext
import json
import os
import sys
from pathlib import Path
import subprocess
import tempfile

from cpu_fixtures import prepare
import gallery_helper_live as trial
import helper_residency
from unittest.mock import patch

from contracts.live_ollama import server_environment
from contracts.cpu_rehearsal import _cases, _DESCRIPTIONS, _eligible, _grant, _instructions
from contracts.trial_watch import watch
from helper_residency import check_cpu_options, test_binary


def check_pins():
    entries = json.loads(Path("data/helpers.json").read_bytes())["candidates"]
    assert len(entries) == len(trial.WEIGHTS) == 2
    assert {row["sha256"]: (row["path"], row["weight_bytes"]) for row in entries} == trial.WEIGHTS
    for digest in trial.WEIGHTS:
        for flag in ("--download", "--cpu-preflight", "--cpu-pairs", "--cpu-pairs-review", "--cpu-rehearsal", "--cpu-review"):
            assert trial.selection([flag, digest]) == digest
    assert trial.selection(["--catalog-chat", trial.DIGEST]) == trial.DIGEST
    assert trial.selection(["--receipt-chat", trial.DIGEST]) == trial.DIGEST
    assert trial.selection(["--save-and-chat", trial.DIGEST]) == trial.DIGEST
    for args in ([], ["--download"], ["--download", trial.GEMMA, trial.DIGEST],
                 ["--cpu-review", "0" * 64], ["--save-and-chat", trial.GEMMA], ["--receipt-chat", trial.GEMMA],
                 ["--catalog-chat", trial.GEMMA], ["--unknown", trial.GEMMA]):
        try:
            trial.selection(args)
        except SystemExit:
            continue
        raise AssertionError("Accepted an unpinned helper trial")
    with tempfile.TemporaryDirectory() as tmp, patch.object(helper_residency, "test_binary") as build:
        root = Path(tmp).resolve()
        if os.name == "posix":
            shared = root / "shared"
            shared.mkdir()
            worker = shared / "gallery"
            worker.touch(mode=0o700)
            shared.chmod(0o770)
            try:
                trial.check_import_worker(worker)
            except SystemExit:
                pass
            else:
                raise AssertionError("Accepted a worker under a group-writable directory")
        files = root / "vault/models/group/leaf/files"
        files.mkdir(parents=True)
        for digest, (filename, _) in trial.WEIGHTS.items():
            (files / filename).write_bytes(b"wrong weight")
            try:
                helper_residency.exercise(root, "demo", weight_digest=digest)
            except AssertionError:
                pass
            else:
                raise AssertionError("Accepted mismatched weight")
            build.assert_not_called()
    print("Both helper pins checked. Unsupported modes and incorrect weights refused before launch.")


def exercise():
    check_pins()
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
        # The synthetic suite binds a single cached repository and job alias.
        # Pass the independent expectation only to this offline test harness.
        messages = _instructions()
        grants = {}
        for case in _cases():
            for action in _eligible(case):
                expected = _grant(action, case["state"], messages)
                assert grants.setdefault(action, expected) == expected
        assert grants.keys() == _DESCRIPTIONS.keys()
        env["RLQ_TEST_GRANTS"] = json.dumps(grants)
        env["RELIQUARY_LANGUAGE"] = "en"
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
            grants["list_models"]["description"] = "wrong description"
            rejected = subprocess.run(test, env=dict(env, RLQ_TEST_GRANTS=json.dumps(grants)),
                                      timeout=30, capture_output=True, text=True)
            assert rejected.returncode != 0 and "1 failed" in rejected.stdout
            assert before == snapshot()
            for key in ids:
                changed = dict(env)
                changed[key] = ids["RLQ_TRIAL_JOB" if key != "RLQ_TRIAL_JOB" else "RLQ_TRIAL_SAVE"]
                rejected = subprocess.run(test, env=changed, timeout=30, capture_output=True, text=True)
                assert rejected.returncode != 0 and "1 failed" in rejected.stdout
                assert before == snapshot()
        print("25 offline inspections completed with signed grants. All 12 tool definitions checked. Changed description and swapped handles refused.")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Requires enabled assertions")
    exercise()
