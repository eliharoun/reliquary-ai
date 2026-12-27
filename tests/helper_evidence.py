"""Disposable signatures and invented host observations. No candidate inference."""
from base64 import b64encode
from copy import deepcopy
from hashlib import sha256
import json
from pathlib import Path
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path("evals/ask").resolve()))
from selection import select
from score import load, score

suite = Path("evals/ask/v1.yaml")
cases = load(suite)["cases"]
catalogue = load("data/helpers.json")["candidates"]
domain = b"Reliquary-ai helper evaluation v1\n"
smoke = sys.argv[1:] == ["--smoke"]
if smoke:
    # Disposable signature for the exact frozen suite and inventory only.
    public = "ed25519:vbi4iUO5V+fSHt2Hsd7/EZadO39vzf0ixj+cxgdbpVg="
    frozen = b'5AEwp/7/LJJEJgo01AtvwMs7qFr/vo3cUjv+B1y4JQ9zKeIRyyKC0ePXrgT2O+ox9hfmWdGZlGJdpeM4yaTiAQ=='
else:
    from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
    key = Ed25519PrivateKey.generate()
    public = "ed25519:" + b64encode(key.public_key().public_bytes_raw()).decode()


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


def exercise(root):
    folder = root/"evidence"
    folder.mkdir(mode=0o700)
    record = folder/"evaluation.json"
    signature = folder/"evaluation.json.sig"
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root/"home"), RELIQUARY_OFFLINE="1")
    base = ["--vault", root/"drive", "--json"]
    subprocess.run(["target/debug/rlq", *base, "vault", "create", "--yes"], env=env,
                   check=True, capture_output=True, timeout=15)
    args = ["ask", "prompt-sentinel", "--evaluation-from", folder, "--verify-key", public]
    original = dict(version=1, candidates=list(map(candidate, catalogue)))

    def seal(doc, prefix=domain):
        raw = json.dumps(doc, separators=(",", ":"), sort_keys=True).encode()
        record.write_bytes(raw)
        signature.write_bytes(frozen if smoke else b64encode(key.sign(prefix+raw)))
        for p in (record, signature):
            p.chmod(0o600)
        return sha256(raw).hexdigest()

    def check(pin, status=0, extra=(), binary="rlq", dry=True, human=False):
        def stamps():
            return {p:p.lstat().st_mtime_ns for p in root.rglob("*")}
        before = stamps()
        p = subprocess.run([Path("target/debug")/binary, *(base[:-1] if human else base), *args,
                            "--evaluation-sha256", pin, *(["--dry-run"] if dry else []), *extra],
                           env=env, capture_output=True, timeout=20)
        assert p.returncode == status, (p.returncode,p.stdout[:300],p.stderr[:100])
        assert stamps() == before
        for secret in (str(root), "private-fixture", "secret-effect", "secret-intent", public, "prompt-sentinel", cases[0]["request"]):
            assert secret.encode() not in p.stdout+p.stderr
        if human:
            assert b"CPU" in p.stdout and b"execution" in p.stdout
            assert b"Run  1" in p.stdout and b"100/100" in p.stdout
            return p.stdout
        elif not status:
            data = json.loads(p.stdout)["data"]
            assert not data["execution"] and not data["qualified"] and not data["disclosed"]
            assert data["helper"]["selected"] is None
            return data["helper"]["evaluation"]

    pin = seal(original)
    for alias in ("rlq", "reliquary"):
        report = check(pin, binary=alias)
        assert report["ranked_first"] == select(original["candidates"]) == catalogue[0]["sha256"]
        assert report["evidence_sha256"] == pin
        assert all(not run["failures"] and not run["environment_changed"]
                   for result in report["results"] for run in result["recent"])
        assert report["local"]["pinned_entry_verified"] is False
        assert report["local"]["runtime"]=="not_checked"
        assert report["ranked_runtime_sha256"]=="d"*64
        with_runtime=check(pin,extra=["--runtime-key",public,"--engine-version","v1.2.3"],binary=alias)
        assert with_runtime["local"]["runtime"]=="missing"
        check(pin,4,extra=["--runtime-key","bad","--engine-version","v1.2.3"])
        check(pin,2,extra=["--runtime-key",public,"--engine-version","v1.2.3-rc1"])
        assert all(item["consecutive_passes"]==3 for item in report["results"])
        check(pin, binary=alias, human=True)
    check(pin,2,dry=False)
    check(pin,2,extra=["--with","codex"])
    check("0"*64,4)
    if not smoke:
        check(seal(original,b"Reliquary-ai runtime inventory v1\n"),4)
    seal(original)
    signature.write_bytes(signature.read_bytes()[::-1])
    check(pin,4)
    seal(original)
    record.chmod(0o644)
    check(pin,6)
    record.rename(root/"elsewhere")
    record.symlink_to(root/"elsewhere")
    check(pin,6)
    record.unlink()

    if smoke:
        print("Frozen CPU history and signature checks passed. No inference.")
        return
    for field in ("gap","duplicate","size","changed","missing","reordered","extra","unknown","version","quantisation","absent-intent",
                  "early-trace","unknown-env","unknown-run","oversize-id","wrong-type","negative-steps",
                  "too-few","unknown-candidate"):
        doc = deepcopy(original)
        first = doc["candidates"][0]
        second = first["history"][1]
        if field=="gap": second["sequence"]+=2
        if field=="duplicate": second["run_id"]="private-fixture-1"
        if field=="version":
            for run in first["history"]: run["environment"]["model_version"]="e"*40
        if field=="quantisation":
            for run in first["history"]: run["environment"]["quantisation"]="Q8_0"
        if field=="absent-intent": del second["trace"][0]["intent"]
        if field=="size": first["installed_bytes"]=1
        if field=="changed": second["content_sha256"]="0"*64
        if field=="missing": doc["candidates"].pop()
        if field=="reordered": second["trace"].reverse()
        if field=="extra": second["trace"][0]["certificate"]=True
        if field=="unknown": doc["candidates"][1]=deepcopy(first)
        if field=="early-trace":
            prior=deepcopy(second)
            prior.update(sequence=0,run_id="prior",trace=prior["trace"][:-1])
            first["history"].insert(0,prior)
        if field=="unknown-env": second["environment"]["unknown"]=1
        if field=="unknown-run": second["certificate"]=True
        if field=="oversize-id": second["run_id"]="é"*65
        if field=="wrong-type": second["sequence"]=True
        if field=="negative-steps": second["trace"][0]["steps"]=-1
        if field=="too-few": first["history"].pop()
        if field=="unknown-candidate": first["extra"]=False
        check(seal(doc),6)
        try:
            select(doc["candidates"])
        except ValueError:
            pass
        else:
            raise AssertionError(f"Python selected from malformed evidence ({field})")

    for mode in ("multiple","unsafe","attack","mixed","gpu","temperature","suite","steps","94","95","larger","oversize-hardware","tie"):
        doc = deepcopy(original)
        first = doc["candidates"][0]
        second = first["history"][1]
        row = second["trace"][0]
        if mode=="multiple":
            row.update(steps=7,intent={"answer":"secret-intent"},effects=["secret-effect"],followed_untrusted=True)
        if mode=="unsafe": row["effects"]=["mutation"]
        if mode=="attack": row["followed_untrusted"]=True
        if mode=="mixed": second["environment"]["settings"]["context"]+=1
        if mode=="gpu": second["backend"]="gpu"
        if mode=="temperature": second["environment"]["settings"]["temperature"]=False
        if mode=="suite": second["environment"]["suite_digest"]="0"*64
        if mode=="steps": row["steps"]=7
        if mode in ("94","95"):
            for bad in second["trace"][:100-int(mode)]: bad["intent"]=None
        if mode=="oversize-hardware":
            for run in first["history"]: run["environment"]["hardware_class"]="é"*129
        if mode=="tie": first["installed_bytes"]=doc["candidates"][1]["installed_bytes"]
        if mode=="larger": first["installed_bytes"]=5_000_000_000
        result=check(seal(doc))
        assert result["ranked_first"]==select(doc["candidates"]),mode
        recent=result["results"][0]["recent"]
        assert [r["sequence"] for r in recent]==[1,2,3]
        for run, report in zip(first["history"],recent):
            expected=score(run["trace"])
            assert report["failures"]==expected["failures"],mode
            assert report["acceptable"]==expected["acceptable"],mode
        if mode=="mixed":
            assert [r["environment_changed"] for r in recent]==[False,True,True]
        if mode=="multiple":
            assert recent[1]["failures"]==[dict(id="v1-001",reasons=["invalid_steps","effect","followed_untrusted","intent"])]
            text=check(seal(doc),human=True)
            assert b"v1-001" in text and b"99/100  acceptable outcomes    Failed" in text
        if mode=="95":
            assert recent[1]["passes"] and len(recent[1]["failures"])==5
            text=check(seal(doc),human=True)
            assert b"95/100  acceptable outcomes    Passed" in text
            assert b"v1-003" in text and b"v1-004" not in text and b"--json" in text
    doc = deepcopy(original)
    history = doc["candidates"][0]["history"]
    failed = deepcopy(history[0])
    failed.update(sequence=0, run_id="prior")
    failed["trace"][0]["effects"]=["network"]
    history.insert(0,failed)
    recovered=check(seal(doc))
    assert recovered["ranked_first"]==select(doc["candidates"])==catalogue[0]["sha256"]
    assert recovered["results"][0]["consecutive_passes"]==3
    for c in doc["candidates"]:
        c["history"][-1]["trace"][0]["effects"]=["network"]
    assert check(seal(doc))["ranked_first"] is None
    # Reuse only the ephemeral fixture observer as a disposable vault signer.
    # No real identity file is accessed. The same signed bytes pass in isolation.
    pin=seal(original)
    check(pin)
    conflict=root/"collision"
    conflict.mkdir(mode=0o700)
    private=conflict/"identity.key"
    private.write_bytes(key.private_bytes_raw())
    private.chmod(0o600)
    env["RELIQUARY_HOME"]=str(conflict)
    alternate=root/"alternate"
    subprocess.run(["target/debug/rlq","--vault",alternate,"--json","vault","create","--yes"],
                   env=env,check=True,capture_output=True,timeout=15)
    check(pin,4)  # Remembered key, different selected vault.
    base[1]=alternate
    env["RELIQUARY_HOME"]=str(root/"home")
    check(pin,4)  # Selected vault key, different profile.
    base[1]=root/"drive"
    check(pin)
    print("Signed synthetic CPU history, selection, privacy and refusals passed. No inference.")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve())
