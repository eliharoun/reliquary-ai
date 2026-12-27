"""Opt-in, read-only comparison against a registered disposable vault."""
import json
from pathlib import Path
import subprocess
import tempfile


def exercise(root):
    a, b, c = (root / n for n in ("a", "b", "c"))
    env = dict(RELIQUARY_HOME=str(root/"home"), RELIQUARY_OFFLINE="1", HOME=str(root))
    def run(vault, *args, code=0, human=False):
        result = subprocess.run(["target/debug/rlq", "--plain" if human else "--json",
                                 "--vault", vault, *args], env=env, capture_output=True, timeout=30)
        assert result.returncode == code, (args, result.returncode, result.stdout[:350])
        if human:
            return result.stdout
        doc = json.loads(result.stdout)
        if not code:
            offered=any("recovery export ID" in w for w in doc["warnings"])
            assert offered == (args[0]=="add" and "--yes" in args)
        return doc.get("data") if not code else doc["error"]
    for v in [a,b,c]:
        run(v, "vault", "create", "--yes")
        run(v, "vault", "register", v, "--yes")
    ids = {Path(info["path"]): key for key,info in run(a,"vault","list")["drives"].items()}
    models = []
    for name in ["first", "second"]:
        src = root/name
        src.mkdir()
        (src/"file").write_bytes(name.encode()*3000)
        run(a,"add",src,"--dry-run")
        models.append(run(a, "add", src, "--yes")["model_id"])
    run(a,"copy",b,"--model",models[0],"--yes")
    def check(*args, code=0, human=False):
        def snapshot():
            return {p:p.lstat().st_mtime_ns for p in root.rglob("*")}
        before=snapshot()
        result=run(a,"list",*args,"--verify-backup",ids[b],code=code,human=human)
        assert before==snapshot()
        if not human and code==6:
            assert result["code"]=="CHECK_INCOMPLETE"
            return result["inspection"]
        return result
    def rows(report):
        return {r["model_id"]:(r["source"],r["backup"]) for r in report["backup_checks"]}
    assert rows(check(code=6))=={models[0]:("verified","verified"),models[1]:("verified","missing")}
    result=check("first")
    assert result["same_volume"] and result["shared_backing_detected"]
    assert not result["independence_confirmed"] and str(root) not in json.dumps(result)
    assert b"same volume" in check("first",human=True)
    run(a,"copy",b,"--model",models[1],"--yes")
    assert len(rows(check()))==2
    run(a,"copy",c,"--model",models[0],"--yes")
    run(a,"settings","set","copies","first","3","--yes")
    both = ("--verify-backup",ids[c])
    mixed = check(*both,code=6)
    assert mixed["backup_vault"]==ids[c]
    peer,=mixed["additional_backups"]
    assert peer["backup_vault"]==ids[b] and peer["same_volume"]
    assert rows(mixed)[models[1]]==("verified","missing")
    assert rows(peer)[models[1]]==("verified","verified")
    counts=mixed["copy_counts"]
    assert sorted(item["verified_vaults"] for item in counts)==[2,3]
    assert all(item["independent_copies"]==1 and item["at_risk"] for item in counts)
    assert str(root) not in json.dumps(mixed)
    count,=check("first",*both)["copy_counts"]
    assert count["model_ids"]==[models[0]]
    assert count["copy_goal"]==3 and count["goal_shortfall"]==2
    assert count["verified_vaults"]==3 and count["independent_copies"]==1
    human=check("first",*both,human=True)
    assert ids[b].encode() in human and ids[c].encode() in human
    assert b"Independent copies" in human and b"Copies still needed" in human
    run(a,"list",*(both*9),code=2)
    run(a,"list","--verify-backup",ids[b],"--verify-backup",ids[b],code=2)
    run(a,"list","--verify-backup",ids[c],"--verify-backup",ids[a],code=2)
    run(a,"list","--verify-backup",ids[a],code=2)
    run(a,"list","--verify-backup",str(b),code=2)
    run(a,"list","--verify-backup",ids[b],"--yes",code=2)
    statement=b/".reliquary/state"/f"{models[0]}.acceptance.json"
    signed=statement.read_bytes()
    statement.unlink()
    assert rows(check("first",code=6))[models[0]]==("verified","unconfirmed")
    statement.write_bytes((statement.parent/f"{models[1]}.acceptance.json").read_bytes())
    assert rows(check("first",code=6))[models[0]]==("verified","unconfirmed")
    proof=root/"proof"
    export=("recovery","export","first","--to",proof,"--with-index")
    assert run(b,*export,"--dry-run",code=6)["code"]=="DAMAGED"
    assert not proof.exists()
    extra=json.loads(signed)
    extra["untrusted"]="never export"
    statement.write_text(json.dumps(extra,separators=(",",":")))
    run(b,*export,"--dry-run",code=6)
    statement.write_bytes(signed)
    assert rows(check("first"))[models[0]]==("verified","verified")
    plan=run(b,*export,"--dry-run")
    assert plan["evidence_storage"]=="same_volume" and not proof.exists()
    assert b"same volume" in run(b,*export,"--dry-run",human=True)
    plan_file=root/"export-plan.json"
    plan_file.write_text(json.dumps(plan))
    statement.unlink()
    run(b,"--apply-plan",plan_file,"--yes",*export,code=4)
    assert not proof.exists()
    statement.write_bytes(signed)
    run(b,*export,"--yes")
    from hashlib import sha256
    actual=[dict(path=p.name,size=p.stat().st_size,sha256=sha256(p.read_bytes()).hexdigest())
            for p in sorted(proof.iterdir())]
    assert plan["copy_bytes"]==sum(f["size"] for f in actual)
    assert plan["files"]==actual
    assert plan["peak_bytes"]>=plan["copy_bytes"]
    assert (proof/"acceptance.json").read_bytes()==signed
    assert b"rlq-recover verify" in (proof/"README.txt").read_bytes()
    run(b,"recovery","verify",proof)
    other=(statement.parent/f"{models[1]}.acceptance.json").read_bytes()
    (proof/"acceptance.json").write_bytes(other)
    identity_file=proof/"identity.json"
    saved_identity=identity_file.read_bytes()
    altered=json.loads(saved_identity)
    from hashlib import sha256
    altered["export_files"]["acceptance_sha256"]=sha256(other).hexdigest()
    identity_file.write_text(json.dumps(altered))
    run(b,"recovery","verify",proof,code=6)
    identity_file.write_bytes(saved_identity)
    (proof/"acceptance.json").write_bytes(signed)
    for leaf in ("acceptance.json","index.bin","README.txt"):
        path=proof/leaf
        saved=path.read_bytes()
        path.unlink()
        run(b,"recovery","verify",proof,code=6)
        path.write_bytes(b"changed")
        run(b,"recovery","verify",proof,code=6)
        path.write_bytes(saved)
    run(b,"recovery","verify",proof)
    original_proof=root/"original-proof"
    run(a,"recovery","export","first","--to",original_proof,"--yes")
    assert not (original_proof/"acceptance.json").exists()
    assert not (original_proof/"index.bin").exists()
    run(a,"recovery","verify",original_proof)
    legacy=original_proof/"identity.json"
    identity=json.loads(legacy.read_bytes())
    del identity["export_files"]
    legacy.write_text(json.dumps(identity))
    (original_proof/"README.txt").write_text("Previous archive guide")
    run(a,"recovery","verify",original_proof)
    weight,=(b/"models/second").glob("*/files/file")
    payload=weight.read_bytes()
    weight.write_bytes(bytes(len(payload)))
    assert rows(check(code=6))[models[1]]==("verified","damaged")
    assert rows(check(models[0]))[models[0]]==("verified","verified")
    damaged=check("second",*both,code=6)
    item,=damaged["copy_counts"]
    assert item["verified_vaults"]==1 and item["at_risk"]
    weight.write_bytes(payload)
    original=a/weight.relative_to(b)
    original.write_bytes(bytes(len(payload)))
    assert rows(check("second",code=6))[models[1]]==("damaged","verified")
    weight.write_bytes(bytes(len(payload)))
    lost,=check("second",*both,code=6)["copy_counts"]
    assert lost["verified_vaults"]==lost["independent_copies"]==0 and lost["at_risk"]
    weight.write_bytes(payload)
    original.write_bytes(payload)
    b.rename(root/"away")
    assert rows(check("first",code=6))[models[0]]==("verified","offline")
    combined=check("first",*both,code=6)
    assert combined["copy_counts"][0]["verified_vaults"]==2
    assert rows(combined["additional_backups"][0])[models[0]]==("verified","offline")
    b.symlink_to(root/"away",target_is_directory=True)
    assert rows(check("first",code=6))[models[0]]==("verified","unavailable")
    b.unlink()
    c.rename(b)
    assert rows(check("first",code=6))[models[0]]==("verified","unconfirmed")
    assert "backup_checks" not in run(a, "list")
    print("Current backup checks, missing, damaged, offline, switched vault and read-only behaviour passed")


with tempfile.TemporaryDirectory() as tmp:
    exercise(Path(tmp).resolve())
