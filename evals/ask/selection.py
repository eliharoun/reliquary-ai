"""Rank already authenticated CPU qualification histories. No launch authority."""
from hashlib import sha256
from pathlib import Path
import json
from score import score


def digest(value):
    return (isinstance(value, str) and len(value) == 64
            and all(c in "0123456789abcdef" for c in value))


def qualifies(history, key, suite):
    if not isinstance(history, list) or len(history) < 3:
        return False
    ids = set()
    previous = None
    environment = None
    for index,run in enumerate(history):
        if not isinstance(run, dict):
            return False
        identity = run.get("run_id")
        sequence = run.get("sequence")
        if (not isinstance(identity, str) or not identity.strip() or identity in ids
                or type(sequence) is not int or sequence < 0
                or previous is not None and sequence != previous + 1):
            return False
        ids.add(identity)
        previous = sequence
        if run.get("content_sha256") != key:
            return False
        if index < len(history)-3:
            continue
        if run.get("backend") != "cpu":
            return False
        if not all(type(run.get(k)) is int and run[k] > 0 for k in ("latency_ms", "peak_bytes")):
            return False
        env = run.get("environment")
        if (not isinstance(env, dict) or env.get("suite_digest") != suite
                or not digest(env.get("runtime_digest"))
                or not all(isinstance(env.get(k), str) and env[k].strip()
                           for k in ("model_version", "quantisation", "hardware_class"))):
            return False
        settings = env.get("settings")
        if (not isinstance(settings, dict) or type(settings.get("temperature")) not in (int, float)
                or settings["temperature"] != 0):
            return False
        # Python equality alone treats false, 0 and 0.0 as interchangeable.
        encoded = json.dumps(env, sort_keys=True, allow_nan=False)
        if environment is not None and encoded != environment:
            return False
        environment = encoded
        if not score(run["trace"])["passes"]:
            return False
    return True


def select(candidates):
    suite = sha256(Path(__file__).with_name("v1.yaml").read_bytes()).hexdigest()
    eligible = []
    seen = set()
    for candidate in candidates:
        size = candidate["installed_bytes"]
        key = candidate["content_sha256"]
        if type(size) is not int or size <= 0 or not digest(key) or key in seen:
            raise ValueError("invalid inventory")
        seen.add(key)
        if qualifies(candidate["history"], key, suite):
            eligible.append((size, key))
    return min(eligible)[1] if eligible else None
