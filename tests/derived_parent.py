"""Two inert models and a throwaway signer. No installed vault or model execution."""
from base64 import b64encode
from hashlib import sha256
import json
from pathlib import Path
import subprocess
import tempfile
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
from shrink import gguf


def exercise(root):
    state, drive = root/"state", root/"drive"
    state.mkdir(mode=0o700)
    signer = Ed25519PrivateKey.generate()
    key = state/"identity.key"
    key.touch(mode=0o600)
    key.write_bytes(signer.private_bytes_raw())

    def call(*args, code=0, plain=False):
        result = subprocess.run(["target/debug/rlq", "--plain" if plain else "--json", "--vault",drive,*args],
            env=dict(RELIQUARY_HOME=str(state),RELIQUARY_OFFLINE="1"),capture_output=True,timeout=30)
        assert result.returncode == code, (args,result.returncode,result.stdout[:400],result.stderr[:200])
        if plain:
            return result.stdout
        return json.loads(result.stdout).get("data")

    call("vault","create","--yes")
    def archive(name, tag, token="one", card=b"card"):
        source = root/name
        source.mkdir()
        (source/"model.gguf").write_bytes(gguf("weights",tag,attention=True,shape=(64,1),token=token))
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
            (dest/("model.json.sig"+suffix)).write_bytes(b64encode(signer.sign(raw)))
        pin, = state.glob("*-"+record["id"]+".pin")
        original = json.loads(pin.read_bytes())
        original["record"] = sha256(raw).hexdigest()
        pin.write_text(json.dumps(original))

    seal(folder,child)
    result=review()
    candidate=result["candidate"]
    assert candidate["derived_model_id"]==child["id"]
    assert candidate["projected_content_id"]==child["content_id"]
    assert not any([result["execution"],result["quantizer_verified"],candidate["measured"],candidate["estimate"]["qualified"]])
    assert child["id"].encode() in review(plain=True)
    pin, = state.glob("*-"+child["id"]+".pin")
    pin.rename(state/"unconfirmed")
    review(4)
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
    parent["content_id"] = original
    for name, changes in (("wrongtoken",dict(token="two")),("wrongcard",dict(card=b"edit"))):
        other, record = archive(name,2,**changes)
        seal(other,record)
        call(*args[:-1],name,"--dry-run",code=2)
    seal(folder,child)
    (folder/"files/model.gguf").write_bytes(b"damage")
    review(6)
    print("Derived parent, retained evidence, metadata, damage and read-only checks passed")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve())
