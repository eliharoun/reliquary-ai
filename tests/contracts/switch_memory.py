"""Bind the two-client trial to the vault's current 512-token fit estimates."""
import json
import os
import re
import subprocess


CONTEXT = 512


def _bytes(value, minimum=1):
    if type(value) is not int or not minimum <= value < 1 << 64:
        raise ValueError("Expected a bounded byte count")
    return value


def reservation(fit, run, model):
    """Reject unknown cache geometry or a preview for another selection."""
    try:
        row, = fit["estimates"]
        estimate, inputs = row["estimate"], run["inputs"]
        weights = _bytes(estimate["weights_bytes"])
        aux = _bytes(estimate["auxiliary_bytes"], 0)
        cache = _bytes(estimate["kv_bytes"])
        needed = _bytes(estimate["minimum_bytes"])
        available = _bytes(estimate["usable_system_bytes"])
        digest = inputs["inputs_sha256"]
        if (fit["hypothetical"] is False and row["model_id"] == run["model_id"] == model
                and row["chat_input"] == "declared" and "context_exceeded" not in row
                and run["execution"] is False and run["history"] is False
                and _bytes(row["weight_files"]) == _bytes(inputs["weight_files"]) == 1
                and _bytes(inputs["weight_bytes"]) == weights
                and _bytes(estimate["context"]) == _bytes(inputs["context"]) == CONTEXT
                and estimate["qualified"] is False and _bytes(estimate["shortfall_bytes"], 0) == 0
                and weights + aux + max((weights + 4) // 5, (1 << 30) + cache) <= needed <= available
                and re.fullmatch(r"[0-9a-f]{64}", digest)):
            return needed, available, digest
    except (KeyError, TypeError, ValueError):
        pass
    raise ValueError("Missing or inconsistent model reservation")


def review(root, vault, model):
    def offline(*args):
        result = subprocess.run(
            ["target/debug/rlq", "--offline", "--json", "--vault", vault, *args],
            env=dict(HOME=str(root), RELIQUARY_HOME=str(root / "state")),
            stdin=subprocess.DEVNULL, capture_output=True, timeout=60)
        if result.returncode:
            raise RuntimeError("Offline switch review failed")
        return json.loads(result.stdout)["data"]

    args = [model, "--context", str(CONTEXT)]
    return reservation(offline("fit", *args), offline("run", *args, "--no-history", "--dry-run"), model)
