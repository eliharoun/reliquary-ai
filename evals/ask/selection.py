"""Rank already authenticated CPU qualification histories. No launch authority."""

from hashlib import sha256
from pathlib import Path
import json
from score import load, score


def digest(value):
    return (
        isinstance(value, str) and len(value) == 64 and all(c in "0123456789abcdef" for c in value)
    )


def unsigned(value):
    return type(value) is int and 0 <= value < 1 << 64


def exact(obj, fields):
    if not isinstance(obj, dict) or set(obj) != set(fields.split()):
        raise ValueError("invalid evidence fields")


def qualifies(history, entry, suite):
    if not isinstance(history, list) or len(history) < 3:
        raise ValueError("incomplete history")
    ids = set()
    previous = environment = None
    streak = 0
    quantisation = entry["path"].removesuffix(".gguf").rsplit("-", 1)[1]
    for run in history:
        exact(run, "run_id sequence content_sha256 backend environment latency_ms peak_bytes trace")
        identity = run["run_id"]
        sequence = run["sequence"]
        if (
            not isinstance(identity, str)
            or not identity.strip()
            or identity in ids
            or len(identity.encode("utf-8")) > 128
            or not unsigned(sequence)
            or previous is not None
            and sequence != previous + 1
            or run["content_sha256"] != entry["sha256"]
            or not isinstance(run["backend"], str)
            or not all(unsigned(run[k]) for k in ("latency_ms", "peak_bytes"))
        ):
            raise ValueError("invalid run")
        ids.add(identity)
        previous = sequence
        env = run["environment"]
        exact(env, "suite_digest runtime_digest model_version quantisation hardware_class settings")
        if (
            env["model_version"] != entry["revision"]
            or env["quantisation"] != quantisation
            or not all(
                isinstance(env[k], str)
                for k in ("hardware_class", "runtime_digest", "suite_digest")
            )
        ):
            raise ValueError("invalid environment")

        # Every attempt must be complete even when its score no longer affects the streak.
        passed = score(run["trace"])["passes"]
        settings = env["settings"]
        measured = (
            run["backend"] == "cpu"
            and run["latency_ms"]
            and run["peak_bytes"]
            and env["suite_digest"] == suite
            and digest(env["runtime_digest"])
            and all(
                v.strip() and len(v.encode("utf-8")) <= 256
                for v in (env["model_version"], env["quantisation"], env["hardware_class"])
            )
            and isinstance(settings, dict)
            and type(settings.get("temperature")) in (int, float)
            and settings["temperature"] == 0
        )
        # Python equality alone treats false, 0 and 0.0 as interchangeable.
        encoded = json.dumps(env, sort_keys=True, allow_nan=False)
        if environment != encoded:
            streak = 0
        environment = encoded
        streak = streak + 1 if measured and passed else 0
    return streak >= 3


def select(candidates):
    suite = sha256(Path(__file__).with_name("v1.yaml").read_bytes()).hexdigest()
    catalogue = load(Path(__file__).resolve().parents[2] / "data" / "helpers.json")
    expected = {entry["sha256"]: entry for entry in catalogue["candidates"]}
    if (
        not isinstance(candidates, list)
        or len(candidates) != len(expected)
        or len(expected) != len(catalogue["candidates"])
    ):
        raise ValueError("incomplete inventory")
    eligible = []
    for candidate in candidates:
        exact(candidate, "content_sha256 installed_bytes history")
        size = candidate["installed_bytes"]
        key = candidate["content_sha256"]
        if not digest(key) or key not in expected or not unsigned(size):
            raise ValueError("invalid inventory")
        entry = expected.pop(key)
        if size < entry["weight_bytes"]:
            raise ValueError("installation smaller than pinned weights")
        if qualifies(candidate["history"], entry, suite):
            eligible.append((size, key))
    return min(eligible)[1] if eligible else None
