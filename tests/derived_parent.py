"""Two inert models and a throwaway signer. No installed vault or model execution."""
from base64 import b64encode
from contextlib import nullcontext
from hashlib import sha256
import json
import os
from pathlib import Path
import struct
import subprocess
import tempfile
from fit import text
from shrink import calibrated_candidate, gguf


def exercise(root):
    state, drive = root/"state", root/"drive"
    state.mkdir(mode=0o700)
    # Use the gallery test runner's built-in Ed25519 support. Only the
    # disposable fixture key is used, never an installed profile.
    desktop = os.environ.get("RLQ_GALLERY_OUTPUT") == "1"
    if desktop:
        from gallery_output import fixture_key
        seed, sign, _ = fixture_key()
    else:
        from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
        signer = Ed25519PrivateKey.generate()
        seed, sign = signer.private_bytes_raw(), signer.sign
    key = state/"identity.key"
    key.touch(mode=0o600)
    key.write_bytes(seed)

    def call(*args, code=0, plain=False, error=None):
        result = subprocess.run(["target/debug/rlq", "--plain" if plain else "--json", "--vault",drive,*args],
            env=dict(RELIQUARY_HOME=str(state),RELIQUARY_OFFLINE="1"),capture_output=True,timeout=30)
        assert result.returncode == code, (args,result.returncode,result.stdout[:400],result.stderr[:200])
        if plain:
            return result.stdout
        reply = json.loads(result.stdout)
        if error:
            assert reply["error"]["code"] == error and "data" not in reply
        return reply.get("data")

    drive_id = call("vault","create","--yes")["vault_id"]
    shape = (64, 32)
    def archive(name, tag, token="one", card=b"card", *, weights=None):
        source = root/name
        source.mkdir()
        if weights is None:
            weights = gguf("weights",tag,attention=True,shape=shape,token=token)
        (source/"model.gguf").write_bytes(weights)
        (source/"README.md").write_bytes(card)
        (source/"LICENSE").write_bytes(b"licence")
        call("add",source,"--yes")
        folder, = (drive/"models"/name).iterdir()
        return folder,json.loads((folder/"model.json").read_bytes())

    _, parent = archive("parent",1)
    folder, child = archive("child",2)
    args = ("shrink","parent","--on","4GB","--context","512","--check-derived","child")
    def review(code=0,plain=False):
        def snapshot():
            return {p:p.stat().st_mtime_ns for p in root.rglob("*")}
        before = snapshot()
        reply = call(*args,"--dry-run",code=code,plain=plain)
        assert snapshot()==before
        return reply

    call(*args,code=2)
    call(*args,"--check-output",root,"--dry-run",code=2)
    review(2)  # A smaller unrelated local folder cannot stand in for a derived seal.

    def seal(directory, record):
        record["model"]["format"]="gguf"
        record["variant"].update(purpose="ready",entry="files/model.gguf",label="fixture")
        record["source"].update(kind="derived",parent_content_id=parent["content_id"],
            transformation="quantize", tool=dict(name="llama-quantize",version="b1234",sha256="1"*64),
            settings=dict(target_size_bytes=next(f["size"] for f in record["files"] if f["role"]=="weights")))
        raw = json.dumps(record).encode()
        for dest,suffix in [(directory,""),(directory/"repair",".copy")]:
            (dest/("model.json"+suffix)).write_bytes(raw)
            (dest/("model.json.sig"+suffix)).write_bytes(b64encode(sign(raw)))
        pin, = state.glob("*-"+record["id"]+".pin")
        original = json.loads(pin.read_bytes())
        original["record"] = sha256(raw).hexdigest()
        pin.write_text(json.dumps(original))
        # A synthetic replacement seal cannot inherit the previous scan result.
        pin.with_suffix(".pass").unlink(missing_ok=True)

    if desktop:
        from gallery_output import gallery, matches
        request = dict(op="shrinkderived", drive=drive_id, model=parent["id"], child=child["id"],
                       on="4GB", context=512)
        query = dict(op="shrinkchildren", drive=drive_id, model=parent["id"])
        empty = dict(parent_content_id=parent["content_id"], children=[])
        found = dict(empty, children=[dict(id=child["id"], content_id=child["content_id"])])

    with gallery(root, request) if desktop else nullcontext() as bridge:
        if desktop:
            send, worker = bridge
            assert worker(query) == empty
            worker(dict(query, model="parent"), "INVALID_INPUT")
            worker(dict(query, drive=child["id"]), "PLAN_CHANGED")
            worker(dict(query, child=child["id"]), "INVALID_INPUT")
            send("UNSUPPORTED")
            for bad in (dict(child="child"), dict(child=parent["id"]), dict(child=True),
                        dict(folder=str(folder))):
                send("INVALID_INPUT", **bad)
        seal(folder,child)
        result=review()
        candidate=result["candidate"]
        assert candidate["derived_model_id"]==child["id"]
        assert candidate["projected_content_id"]==child["content_id"]
        assert not any([result["execution"],result["quantizer_verified"],candidate["measured"],candidate["estimate"]["qualified"]])
        assert child["id"].encode() in review(plain=True)
        if desktop:
            assert worker(query) == found
            matches(send(), result, request, child)
        pin, = state.glob("*-"+child["id"]+".pin")
        pin.rename(state/"unconfirmed")
        review(4)
        if desktop:
            assert worker(query) == empty
            send("IDENTITY_UNCONFIRMED")
        (state/"unconfirmed").rename(pin)
    evidence = child["files"][0]
    evidence.update(matched_publisher=True,publisher_hash=dict(algorithm="sha256",value=evidence["sha256"]))
    seal(folder,child)
    review(2)
    evidence.update(matched_publisher=False,publisher_hash=None)
    for field,value in (("gated",True),("file",None),("id","different")):
        previous=child["licence"][field]
        assert previous!=value
        child["licence"][field]=value
        seal(folder,child)
        review(2)
        child["licence"][field]=previous
    _, unrelated = archive("unrelated",1,token="two")
    assert unrelated["content_id"] != parent["content_id"]
    original = parent["content_id"]
    parent["content_id"] = unrelated["content_id"]
    seal(folder,child)
    review(2)
    if desktop:
        with gallery(root, request) as (send, worker):
            assert worker(query) == empty
            send("UNSUPPORTED")
    parent["content_id"] = original
    alternatives = {}
    for name, changes in (("wrongtoken",dict(token="two")),("wrongcard",dict(card=b"edit"))):
        other, record = archive(name,2,**changes)
        alternatives[name] = record
        seal(other,record)
        call(*args[:-1],name,"--dry-run",code=2)
    seal(folder,child)
    (folder/"files/model.gguf").write_bytes(b"damage")
    review(6)
    if desktop:
        with gallery(root, request) as (send, worker):
            # A related manifest is only a candidate. Payload damage still
            # prevents a successful comparison.
            related = worker(query)
            assert related["parent_content_id"] == original
            assert {item["id"]: item["content_id"] for item in related["children"]} == {
                item["id"]: item["content_id"] for item in (child, alternatives["wrongtoken"])}
            for record in alternatives.values():
                send("UNSUPPORTED", child=record["id"])
            send("DAMAGED")
        print("Gallery derived candidate selection, parent binding and damage checks passed")

    # A signed relationship permits only the exact writer annotations.
    # Sign otherwise intact children independently so bad metadata cannot be
    # mistaken for a failed digest, stale pin or damaged repair record.
    sample = gguf("weights", 2, attention=True, shape=shape, token="one")
    calibrated = calibrated_candidate(sample, 3, name="weights")
    def changed(key, old, new):
        prefix = text("quantize.imatrix." + key)
        assert calibrated.count(prefix + old) == 1
        return calibrated.replace(prefix + old, prefix + new)
    def count(n, tag=4):
        return struct.pack("<II", tag, n)
    cases = {
        "calibrated": calibrated,
        "zeroentries": changed("entries_count", count(1), count(0)),
        "extraentries": changed("entries_count", count(1), count(2)),
        "zerochunks": changed("chunks_count", count(3), count(0)),
        "hugechunks": changed("chunks_count", count(3), count(1 << 31)),
        "signedchunks": changed("chunks_count", count(3), count(3, 5)),
        "dataset": changed("dataset", struct.pack("<I", 8) + text("x"), struct.pack("<I", 8) + text("y")),
    }
    signed = {}
    for name, data in cases.items():
        directory, record = archive(name, 2, weights=data)
        seal(directory, record)
        signed[name] = record
    valid = signed["calibrated"]
    standalone = root/"standalone"
    standalone.mkdir()
    (standalone/"model.gguf").write_bytes(calibrated)
    before = {p:p.stat().st_mtime_ns for p in root.rglob("*")}
    call(*args[:-2], "--check-output", standalone, "--dry-run", code=2, error="UNSUPPORTED")
    report = call(*args[:-1], valid["id"], "--dry-run")
    candidate = report["candidate"]
    assert report["parent_content_id"] == parent["content_id"]
    assert report["output_bytes"] == len(calibrated)
    assert candidate["sha256"] == sha256(calibrated).hexdigest()
    assert candidate["derived_model_id"] == valid["id"]
    assert candidate["projected_content_id"] == valid["content_id"]
    assert not any([report["execution"], report["quantizer_verified"], report["conversion_kit_verified"],
                    candidate["measured"], candidate["estimate"]["qualified"]])
    for name, record in signed.items():
        if name != "calibrated":
            call(*args[:-1], record["id"], "--dry-run", code=2, error="UNSUPPORTED")
    assert before == {p:p.stat().st_mtime_ns for p in root.rglob("*")}
    if desktop:
        calibrated_request = dict(request, child=valid["id"])
        with gallery(root, calibrated_request) as (send, worker):
            assert dict(id=valid["id"], content_id=valid["content_id"]) in worker(query)["children"]
            matches(send(), report, calibrated_request, valid)
            send("UNSUPPORTED", op="shrinkfolder", omit="child", folder=str(standalone))
            for name, record in signed.items():
                if name != "calibrated":
                    send("UNSUPPORTED", child=record["id"])
    print("Calibrated child comparison, typed counts, dataset and standalone refusals passed")
    print("Derived parent, retained evidence, metadata, damage and read-only checks passed")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve())
