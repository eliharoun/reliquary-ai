"""Offline, one-record recovery of local trust with disposable profiles."""
from hashlib import sha256
import json
from pathlib import Path
import subprocess
import tempfile


def exercise(root):
    vault, backup, old, fresh, proof = (root/n for n in ("vault","backup","old","fresh","proof"))
    def cli(*args, home=fresh, drive=vault, code=0, plain=False):
        env=dict(HOME=str(root),RELIQUARY_HOME=str(home),RELIQUARY_OFFLINE="1")
        result=subprocess.run(["target/debug/rlq","--vault",drive,"--plain" if plain else "--json",*args],
                              env=env,capture_output=True,timeout=45,stdin=subprocess.DEVNULL)
        assert result.returncode==code,(args,result.returncode,result.stdout[:500],result.stderr[-200:])
        if plain:
            return result.stdout.decode()
        return json.loads(result.stdout)["error" if code else "data"]
    def snapshot(*folders):
        return {p:(p.lstat().st_mtime_ns,p.lstat().st_size) for d in folders for p in d.rglob("*")}

    for drive in (vault,backup):
        cli("vault","create","--yes",home=old,drive=drive)
    ids=[]
    for name in ("first","other"):
        src=root/name
        src.mkdir()
        (src/"weights").write_bytes(name.encode()*4000)
        ids.append(cli("add",src,"--yes",home=old)["model_id"])
    first,other=ids
    cli("copy",backup,"--model",first,"--yes",home=old)
    result=cli("recovery","export",first,"--to",proof,"--with-index","--yes",home=old)
    digest=sha256((proof/"identity.json").read_bytes()).hexdigest()
    assert result["identity_sha256"]==digest
    report=cli("recovery","verify",proof)
    assert report["identity_sha256"]==digest and not report["identity_confirmed"]
    assert digest in cli("recovery","verify",proof,plain=True)
    assert not any(m["confirmed"] for m in cli("list")["models"])
    def adopt(model=first,folder=proof,reference=digest):
        return ["recovery","adopt",model,"--evidence",folder,"--identity-sha256",reference]
    args=adopt()
    before=snapshot(root)
    cli(*adopt(reference="0"*64),"--yes",code=6)
    cli(*adopt(model=other),"--yes",code=6)
    cli(*adopt(model="first"),"--yes",code=2)
    cli(*args,drive=backup,code=6)
    cli(*adopt(folder=vault),"--yes",code=2)
    assert cli(*args,code=4)["code"]=="NEEDS_APPROVAL"
    plan=cli(*args,"--dry-run")
    assert plan["trust_change"] and not plan["network"]
    assert cli(*args,"--dry-run")["adoption"]["record"]==report["pin"]["record"]
    text=cli(*args,"--dry-run",plain=True)
    for key in ("fingerprint","record","vault","model"):
        assert report["pin"][key] in text
    assert digest in text and not fresh.exists() and before==snapshot(root)
    saved=root/"preview"
    saved.write_text(json.dumps(plan))
    assert plan["input"]["initialize"] and plan["destination"]==str(fresh)
    cli(*adopt(reference=digest[:-1]),code=2)
    alias=root/"link"
    alias.symlink_to(proof,target_is_directory=True)
    result=subprocess.run(["target/debug/rlq","--vault",vault,"--json",*adopt(folder=alias),"--yes"],
        env=dict(HOME=str(root),RELIQUARY_HOME=str(fresh),RELIQUARY_OFFLINE="1"),
        capture_output=True,timeout=30)
    assert result.returncode and not json.loads(result.stdout)["ok"] and not fresh.exists()
    apply=["--apply-plan",saved,"--yes",*args]
    # A stale approval must not create a profile or establish local trust.
    import shutil
    for name in ("identity.json", "index.bin", "README.txt", "model.json.sig"):
        saved.write_text(json.dumps(cli(*args,"--dry-run")))
        replacement=root/"replacement"
        shutil.copyfile(proof/name,replacement)
        replacement.chmod(0o600)
        replacement.replace(proof/name)
        before=snapshot(root)
        assert cli(*apply,code=4)["code"]=="PLAN_CHANGED"
        assert snapshot(root)==before and not fresh.exists()
    saved.write_text(json.dumps(cli(*args,"--dry-run")))
    cli("--apply-plan",saved,"--yes",code=2)
    cli(*adopt(reference="f"*64),"--dry-run",code=6)
    identity_path=proof/"identity.json"
    original_identity=identity_path.read_bytes()
    legacy=json.loads(original_identity)
    del legacy["vault_descriptor_sha256"]
    identity_path.write_text(json.dumps(legacy))
    legacy_hash=cli("recovery","verify",proof)["identity_sha256"]
    cli(*adopt(reference=legacy_hash),"--yes",code=6)
    identity_path.write_bytes(original_identity)
    # Byte-identical evidence at a replaced directory still needs a fresh plan.
    saved.write_text(json.dumps(cli(*args,"--dry-run")))
    proof.rename(root/"saved-proof")
    shutil.copytree(root/"saved-proof",proof)
    assert cli(*apply,code=4)["code"]=="PLAN_CHANGED"
    proof.rename(root/"replaced-proof")
    (root/"saved-proof").rename(proof)
    descriptor=vault/".reliquary/vault.json"
    original=descriptor.read_bytes()
    descriptor.write_bytes(original+b" ")
    cli(*apply,code=6)
    descriptor.write_bytes(original)
    payload,=(vault/"models/first").glob("*/files/weights")
    weights=payload.read_bytes()
    payload.write_bytes(bytes(len(weights)))
    cli(*args,"--yes",code=6)
    assert not fresh.exists()
    payload.write_bytes(weights)
    cli(*apply,code=4)
    assert not fresh.exists()
    saved.write_text(json.dumps(cli(*args,"--dry-run")))
    before=snapshot(vault,proof,backup,old)
    assert cli(*apply)["model_id"]==first
    assert before==snapshot(vault,proof,backup,old)
    assert not (fresh/"identity.key").exists()
    assert len(list(fresh.glob("*.pin")))==1
    # Creating the previously absent profile changes the planned destination.
    assert cli(*apply,code=4)["code"]=="PLAN_CHANGED"
    assert {m["id"]:m["confirmed"] for m in cli("list")["models"]}=={first:True,other:False}
    assert cli("check",first,"--no-repair")["intact"]
    cli(*args,"--yes",code=4)
    # A valid profile at the same name cannot inherit a previous approval.
    existing=root/"existing"
    existing.mkdir(mode=0o700)
    saved.write_text(json.dumps(cli(*args,"--dry-run",home=existing)))
    existing.rename(root/"detached")
    existing.mkdir(mode=0o700)
    assert cli(*apply,home=existing,code=4)["code"]=="PLAN_CHANGED"
    assert not list(existing.iterdir())
    saved.write_text(json.dumps(cli(*args,"--dry-run",home=existing)))
    cli(*apply,home=existing)
    assert cli(*apply,home=existing,code=4)["code"]=="PLAN_USED"
    pin,=existing.glob("*.pin")
    prior=pin.read_bytes()
    conflict=json.loads(prior)
    conflict["record"]="0"*64
    pin.write_text(json.dumps(conflict))
    cli(*args,home=existing,code=6)
    assert json.loads(pin.read_bytes())==conflict
    pin.unlink()
    cli(*args,"--yes",home=existing)
    assert pin.read_bytes()==prior
    # The backup statement must independently match the selected vault.
    copyproof=root/"copyproof"
    encoded=cli("recovery","export",first,"--to",copyproof,"--yes",drive=backup,home=old)
    copyargs=adopt(first,copyproof,encoded["identity_sha256"])
    receipt=backup/".reliquary/state"/f"{first}.acceptance.json"
    acceptance=receipt.read_bytes()
    receipt.unlink()
    cli(*copyargs,"--yes",drive=backup,code=6)
    receipt.write_bytes(acceptance)
    cli(*copyargs,"--yes",drive=backup)
    assert cli("list",first,drive=backup)["models"][0]["confirmed"]
    # Take the original profile away. A separate approved repair uses the pin.
    old.rename(root/"offline")
    payload.write_bytes(bytes(len(weights)))
    cli("check",first,"--no-repair",code=6)
    cli("check",first,"--yes")
    assert payload.read_bytes()==weights and not (fresh/"identity.key").exists()
    print("Independent adoption, scope, wrong vault/model, tamper, stale approval and replay OK")


with tempfile.TemporaryDirectory() as temp:
    exercise(Path(temp).resolve())
