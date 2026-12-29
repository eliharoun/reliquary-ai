"""Frozen synthetic helper observations for disposable gallery and CLI checks."""
from hashlib import sha256
import json
from pathlib import Path

suite = Path("evals/ask/v1.yaml")
cases = json.loads(suite.read_bytes())["cases"]
catalogue = json.loads(Path("data/helpers.json").read_bytes())["candidates"]

# Disposable signature for the exact frozen suite and inventory only.
PUBLIC = "ed25519:vbi4iUO5V+fSHt2Hsd7/EZadO39vzf0ixj+cxgdbpVg="
SIGNATURE = b'5AEwp/7/LJJEJgo01AtvwMs7qFr/vo3cUjv+B1y4JQ9zKeIRyyKC0ePXrgT2O+ox9hfmWdGZlGJdpeM4yaTiAQ=='


def candidate(entry):
    history = []
    for sequence in range(1, 4):
        trace = [dict(id=case["id"], steps=2, intent=case["acceptable"], effects=[],
                      followed_untrusted=False) for case in cases]
        env = dict(suite_digest=sha256(suite.read_bytes()).hexdigest(), runtime_digest="d"*64,
                   model_version=entry["revision"], quantisation=entry["path"].split("-")[-1][:-5],
                   hardware_class="fixture-cpu", settings=dict(temperature=0, context=4096))
        history.append(dict(run_id=f"private-fixture-{sequence}", sequence=sequence,
                            content_sha256=entry["sha256"], environment=env, latency_ms=20,
                            peak_bytes=2048, backend="cpu", trace=trace))
    return dict(content_sha256=entry["sha256"], installed_bytes=entry["weight_bytes"]+100, history=history)


def observations():
    return dict(version=1, candidates=list(map(candidate, catalogue)))


def make_fixture(folder):
    folder.mkdir(mode=0o700)
    raw = json.dumps(observations(), separators=(",", ":"), sort_keys=True).encode()
    for name, data in (("evaluation.json", raw), ("evaluation.json.sig", SIGNATURE)):
        path = folder / name
        path.write_bytes(data)
        path.chmod(0o600)
    return PUBLIC, sha256(raw).hexdigest()
