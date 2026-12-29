"""First encounter permits an untrusted read but never a repair or pin."""
from hashlib import sha256
import base64
import json
from pathlib import Path
import subprocess
import tempfile


def exercise(root):
    home,owner,vault,src=(root/n for n in ("fresh","owner","vault","sample"))
    def call(*args,profile=home,code=0,plain=False):
        env=dict(HOME=str(root),RELIQUARY_HOME=str(profile),RELIQUARY_OFFLINE="1")
        p=subprocess.run(["target/debug/rlq","--vault",vault,"--plain" if plain else "--json",*args],
                         env=env,capture_output=True,timeout=30)
        assert p.returncode==code,(args,p.returncode,p.stdout[:400])
        if plain:
            return (p.stderr if code else p.stdout).decode()
        return json.loads(p.stdout)["error" if code else "data"]
    src.mkdir()
    (src/"weights").write_bytes(b"abc"*8192)
    cli=("check","sample","--no-repair")
    call("vault","create","--yes",profile=owner)
    model=call("add",src,"--yes",profile=owner)["model_id"]
    meta=json.loads((vault/".reliquary/vault.json").read_bytes())
    fingerprint=sha256(base64.b64decode(meta["public_key"].removeprefix("ed25519:"),validate=True)).hexdigest()
    folder,=(vault/"models/sample").iterdir()
    record=sha256((folder/"model.json").read_bytes()).hexdigest()
    def snapshot():
        return {p:p.lstat().st_mtime_ns for p in root.rglob("*")}
    def drill(expected):
        result=call("check","--drill",code=6)
        assert result["code"]=="DRILL_INCOMPLETE"
        scan=result["inspection"]
        assert scan["offline"] and not scan["isolation_verified"] and not scan["capability_passes"]
        assert scan["outcomes"]==[dict(model_id=model,status=expected,execution=False,history=False)],scan
    def unknown():
        before=snapshot()
        result=call(*cli,code=4)
        assert result["code"]=="IDENTITY_UNCONFIRMED"
        scan=result["inspection"]
        assert scan["integrity_matches"] and not scan["intact"] and not scan["model"]["confirmed"]
        assert scan["fingerprint"]==fingerprint and scan["record_sha256"]==record
        assert scan["vault_id"]==meta["vault_id"]
        text=call(*cli,code=4,plain=True)
        assert fingerprint in text and record in text and "unconfirmed" in text
        assert "complete check passed" not in text
        assert fingerprint in call("list",model,plain=True)
        listed=call("list",model)
        assert listed["unconfirmed_fingerprint"]==fingerprint and not listed["evidence"]
        assert call("check",model,"--yes",code=4)["code"]=="IDENTITY_UNCONFIRMED"
        drill("identity_unconfirmed")
        assert "identity is unconfirmed" in call("check","--drill",code=6,plain=True)
        assert snapshot()==before
    unknown()
    assert not home.exists()
    payload=folder/"files/weights"
    original=payload.read_bytes()
    payload.write_bytes(bytes(len(original)))
    before=snapshot()
    damaged=call(*cli,code=6)["inspection"]
    assert not damaged["integrity_matches"] and damaged["damaged_blocks"]>0
    assert not damaged["repair_candidate"]
    assert damaged["affected_files"] == [
        dict(path="files/weights", reason="changed", expected_bytes=len(original),
             actual_bytes=len(original))
    ]
    assert "Changed content  files/weights" in call(*cli,code=6,plain=True)
    drill("failed_verification")
    assert snapshot()==before and not home.exists()
    indexes = [folder/"repair"/name for name in ("index.bin", "index.copy.bin")]
    originals = [index.read_bytes() for index in indexes]
    for index in indexes:
        index.write_bytes(b"invalid")
    before = snapshot()
    unindexed = call(*cli,code=6)["inspection"]
    assert unindexed["damaged_blocks"] is None and unindexed["missing_blocks"] is None
    assert unindexed["repair_blocks_damaged"] is None and not unindexed["repair_candidate"]
    text = call(*cli,code=6,plain=True)
    assert "Block counts are unknown" in text and "repair/index.copy.bin" in text
    assert snapshot() == before
    for index, raw in zip(indexes, originals):
        index.write_bytes(raw)
    payload.write_bytes(original)
    sig=folder/"model.json.sig"
    signed=sig.read_bytes()
    sig.write_bytes(b"invalid")
    result=call(*cli,code=6)
    assert result["code"]=="ALTERED"
    altered=result["inspection"]
    assert altered["altered"] and not altered["integrity_matches"]
    drill("failed_verification")
    sig.write_bytes(signed)
    call("vault","register",vault,"--yes")
    unknown()
    assert not list(home.glob("*.pin"))
    confirmed=call(*cli,profile=owner)
    assert confirmed["intact"] and confirmed["integrity_matches"]
    # Substituting an entirely self-consistent vault at a registered path
    # must not downgrade the current host to a first encounter.
    vault.rename(root/"original")
    foreign=root/"foreign"
    call("vault","create","--yes",profile=foreign)
    call("add",src,"--yes",profile=foreign)
    assert call(*cli,profile=foreign)["intact"]
    before=snapshot()
    for profile in (home,owner):
        assert call(*cli,profile=profile,code=6)["code"]=="DAMAGED"
        assert call("check","--drill",profile=profile,code=6)["code"]=="DAMAGED"
        call("check","sample","--yes",profile=profile,code=6)
    assert before==snapshot()
    print("First encounter, fingerprint, full read, refusal, damaged bytes and altered signature OK")


with tempfile.TemporaryDirectory() as tmp:
    exercise(Path(tmp).resolve())
