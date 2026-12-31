"""Disposable signatures and invented host observations. No candidate inference."""
from base64 import b64encode
from copy import deepcopy
from hashlib import sha256
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path("evals/ask").resolve()))
from selection import select
from score import score
from helper_fixture import PUBLIC, SIGNATURE, cases, catalogue, make_fixture, observations

domain = b"Reliquary-ai helper evaluation v1\n"
smoke = sys.argv[1:] == ["--smoke"]
gallery = sys.platform == "darwin" or os.environ.get("RLQ_GALLERY_INVENTORY") == "1"
if smoke:
    from runtime_inventory import KEY as publisher
    public = PUBLIC
else:
    from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
    key = Ed25519PrivateKey.generate()
    public = "ed25519:" + b64encode(key.public_key().public_bytes_raw()).decode()
    runtime_key = Ed25519PrivateKey.generate()
    publisher = "ed25519:" + b64encode(runtime_key.public_key().public_bytes_raw()).decode()
assert public != publisher


def exercise(root):
    folder = root/"evidence"
    if not smoke:
        folder.mkdir(mode=0o700)
    record = folder/"evaluation.json"
    signature = folder/"evaluation.json.sig"
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root/"home"), RELIQUARY_OFFLINE="1")
    base = ["--vault", root/"drive", "--json"]
    created = subprocess.run(["target/debug/rlq", *base, "vault", "create", "--yes"], env=env,
                             check=True, capture_output=True, timeout=15)
    drive = json.loads(created.stdout)["data"]["vault_id"]
    args = ["ask", "prompt-sentinel", "--evaluation-from", folder, "--verify-key", public]
    original = observations()
    secrets = (str(root), "private-fixture", "secret-effect", "secret-intent", public, publisher,
               "prompt-sentinel", cases[0]["request"])

    def stamps():
        return {p:(s.st_ino,s.st_mode,s.st_size,s.st_mtime_ns)
                for p in root.rglob("*") for s in [p.lstat()]}

    def seal(doc, prefix=domain):
        raw = json.dumps(doc, separators=(",", ":"), sort_keys=True).encode()
        record.write_bytes(raw)
        signature.write_bytes(SIGNATURE if smoke else b64encode(key.sign(prefix+raw)))
        for p in (record, signature):
            p.chmod(0o600)
        return sha256(raw).hexdigest()

    def runtime_args(signer=publisher, version="v1.2.3"):
        return ["--runtime-key",signer,"--engine-version",version]

    def check(pin, status=0, extra=(), binary="rlq", dry=True, human=False, full=False):
        before = stamps()
        p = subprocess.run([Path("target/debug")/binary, *(base[:-1] if human else base), *args,
                            "--evaluation-sha256", pin, *(["--dry-run"] if dry else []), *extra],
                           env=env, capture_output=True, timeout=20)
        assert p.returncode == status, (p.returncode,p.stdout[:300],p.stderr[:100])
        assert stamps() == before
        for secret in secrets:
            assert secret.encode() not in p.stdout+p.stderr
        if status == 4:
            assert json.loads(p.stdout)["error"]["code"] == "IDENTITY_UNCONFIRMED"
        if human:
            assert b"CPU" in p.stdout and b"execution" in p.stdout
            assert b"Run  1" in p.stdout and b"100/100" in p.stdout
            return p.stdout
        elif not status:
            data = json.loads(p.stdout)["data"]
            assert not data["execution"] and not data["qualified"] and not data["disclosed"]
            assert data["helper"]["selected"] is None
            return data["helper"] if full else data["helper"]["evaluation"]

    def stable(helper):
        # CLI and gallery each sample live free space independently.
        data = deepcopy(helper)
        free = data.pop("free_bytes")
        assert free >= 0 and data["selected"] is None
        for entry in data["inventory"]["candidates"]:
            assert entry.pop("minimum_shortfall_bytes") == max(0, entry["minimum_free_bytes"] - free)
            assert entry["qualified"] is False
        return data

    def signed_cases():
        # Compile and install inert data only on hosts with native inventory support.
        if smoke:
            return []
        cases_to_check = []
        lost = deepcopy(original)
        for candidate in lost["candidates"]:
            candidate["history"][-1]["trace"][0]["effects"] = ["mutation"]
        cases_to_check.append((lost, "v1.2.3", None))
        machine = platform.machine()
        linux = (sys.platform == "linux" and machine in ("x86_64", "aarch64")
                 and platform.freedesktop_os_release()["ID"] == "ubuntu")
        if linux or (sys.platform == "darwin" and machine == "arm64"):
            from runtime_selection import signed_tools
            def add(*params):
                subprocess.run(["target/debug/rlq", *base, *params],env=env,
                               check=True,capture_output=True,timeout=45)
            install, target, _ = signed_tools(root, add, publisher, runtime_key.sign,
                                              linux_machine=machine if linux else None)
            version = "v1.9.0"
            install(version, "22.04" if linux else "13.3")
            manifest = root/"drive"/"engines"/"llama.cpp"/version/target/"engine.json"
            digest = sha256(manifest.read_bytes()).hexdigest()
            matching = deepcopy(original)
            for candidate in matching["candidates"]:
                for attempt in candidate["history"]:
                    attempt["environment"]["runtime_digest"] = digest
            cases_to_check.extend([(original, version, "manifest_mismatch"),
                                   (matching, version, "manifest_match")])
        return cases_to_check

    def runtime_cases(send=None):
        for doc, version, expected in runtime_examples:
            digest = seal(doc)
            check(digest,4,extra=runtime_args(public,version))
            helper = check(digest,extra=runtime_args(publisher,version),full=True)
            report = helper["evaluation"]
            if expected is None:
                assert report["ranked_first"] is None and "local" not in report
            else:
                assert report["local"] == dict(runtime=expected, execution=False,
                                                weight_verified_locally=False, pinned_entry_verified=False)
            if send:
                fields = dict(drive=drive,folder=str(folder),observer=public,digest=digest,version=version)
                send("helperevidence","IDENTITY_UNCONFIRMED",**fields,key=public)
                assert stable(send("helperevidence",**fields,key=publisher)) == stable(helper)
        assert seal(original) == pin

    def desktop(pin):
        other = subprocess.run(["target/debug/rlq", "--json", "--vault", root/"other", "vault", "create", "--yes"],
                               env=env, check=True, capture_output=True, timeout=15)
        active = json.loads(other.stdout)["data"]["vault_id"]
        preview = subprocess.run(["target/debug/rlq", *base, "ask", "prompt-sentinel", "--dry-run"],
                                 env=env, capture_output=True, check=True, timeout=20)
        baseline = json.loads(preview.stdout)["data"]["helper"]
        signed = check(pin, full=True)
        runtime = check(pin, extra=runtime_args(), full=True)
        fields = dict(drive=drive, folder=str(folder), observer=public, digest=pin)
        with subprocess.Popen(["target/debug/examples/gallery"], env=env, text=True,
                              stdin=subprocess.PIPE, stdout=subprocess.PIPE) as worker:
            def send(op, error=None, **kwargs):
                before = stamps()
                print(json.dumps(dict(op=op, **kwargs)), file=worker.stdin, flush=True)
                line = worker.stdout.readline()
                assert stamps() == before
                if op != "list":
                    assert all(secret not in line for secret in secrets)
                reply = json.loads(line)
                if error:
                    assert "result" not in reply and reply.get("error") == error, (op, error, reply.get("error"))
                    return
                assert set(reply) == {"result"}, (op, reply.get("error"))
                return reply["result"]

            candidate = baseline["inventory"]["candidates"][0]["sha256"]
            lookup = dict(drive=drive, digest=candidate)
            send("helpercopies", "NOT_FOUND", **lookup)
            send("helpers", "NOT_FOUND", drive=drive)
            send("helperevidence", "NOT_FOUND", **fields)
            listing = send("list", drive=active)
            assert listing["offline"] and listing["collection"]["id"] == active
            assert stable(send("helpers", drive=drive)) == stable(baseline)
            assert send("helpercopies", **lookup) == dict(lookup, copies=[])
            send("helpercopies", "INVALID_INPUT", drive=drive)
            for invalid in (dict(digest="0"*64), dict(digest=candidate.upper()), dict(model=active),
                            dict(folder=str(folder)), dict(execution=True)):
                send("helpercopies", "INVALID_INPUT", **dict(lookup, **invalid))
            send("helpers", "INVALID_INPUT")
            send("helpers", "INVALID_INPUT", drive=drive, prompt="prompt-sentinel")
            assert stable(send("helperevidence", **fields)) == stable(signed)
            send("helperevidence", "IDENTITY_UNCONFIRMED", **fields, key=public, version="v1.2.3")
            assert stable(send("helperevidence", **fields, key=publisher, version="v1.2.3")) == stable(runtime)
            runtime_cases(send)
            for name in fields:
                send("helperevidence", "INVALID_INPUT", **{k:v for k,v in fields.items() if k != name})
            for invalid in (dict(folder="relative"), dict(folder=str(root/"drive")), dict(folder=str(root/"home")),
                            dict(observer=False), dict(digest=None), dict(key=publisher), dict(version="v1.2.3"),
                            dict(key=None, version=None), dict(key=publisher, version="v1.2.3-rc1"),
                            dict(prompt="prompt-sentinel"), dict(execution=True), dict(drive="drive")):
                send("helperevidence", "INVALID_INPUT", **dict(fields, **invalid))
            send("helperevidence", "IDENTITY_UNCONFIRMED", **dict(fields, digest="0"*64))
            signature.write_bytes(signature.read_bytes()[::-1])
            send("helperevidence", "IDENTITY_UNCONFIRMED", **fields)
            assert seal(original) == pin
            assert stable(send("helperevidence", **fields)) == stable(signed)
            assert stable(send("helpers", drive=drive)) == stable(baseline)
            plan = send("rememberfit")
            assert plan["vault_id"] == active
            assert stable(send("helperevidence", **fields)) == stable(signed)
            send("approve", "PLAN_USED", hash=plan["plan_hash"])
            plan = send("rememberfit")
            assert send("helpercopies", **lookup) == dict(lookup, copies=[])
            send("approve", "PLAN_USED", hash=plan["plan_hash"])
            # Never silently inspect the active collection or a same-ID
            # replacement in place of the exact connected row.
            detached = (root/"drive").rename(root/"detached")
            shutil.copytree(detached, root/"drive")
            try:
                send("helpercopies", "PLAN_CHANGED", **lookup)
                send("helpers", "PLAN_CHANGED", drive=drive)
                send("helperevidence", "PLAN_CHANGED", **fields)
                assert stable(send("helpers", drive=active)) == stable(baseline)
            finally:
                (root/"drive").rename(root/"replacement")
                detached.rename(root/"drive")
            worker.stdin.close()
            assert worker.wait(timeout=10) == 0
        print("Gallery helper previews matched signed CLI checks without disclosing evidence or writing state")

    if smoke:
        observer, pin = make_fixture(folder)
        assert observer == public
    else:
        pin = seal(original)
    runtime_examples = signed_cases()
    if gallery:
        desktop(pin)
    else:
        runtime_cases()
    for alias in ("rlq", "reliquary"):
        report = check(pin, binary=alias)
        assert report["ranked_first"] == select(original["candidates"]) == catalogue[0]["sha256"]
        assert report["evidence_sha256"] == pin
        assert all(not run["failures"] and not run["environment_changed"]
                   for result in report["results"] for run in result["recent"])
        assert report["local"]["pinned_entry_verified"] is False
        assert report["local"]["runtime"]=="not_checked"
        assert report["ranked_runtime_sha256"]=="d"*64
        check(pin,4,extra=runtime_args(public),binary=alias)
        with_runtime=check(pin,extra=runtime_args(),binary=alias)
        assert with_runtime["local"]["runtime"]=="missing"
        check(pin,4,extra=["--runtime-key","bad","--engine-version","v1.2.3"])
        check(pin,2,extra=runtime_args(version="v1.2.3-rc1"))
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
