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
    run(a,"list","--verify-backup",ids[a],code=2)
    run(a,"list","--verify-backup",str(b),code=2)
    run(a,"list","--verify-backup",ids[b],"--yes",code=2)
    weight,=(b/"models/second").glob("*/files/file")
    payload=weight.read_bytes()
    weight.write_bytes(bytes(len(payload)))
    assert rows(check(code=6))[models[1]]==("verified","damaged")
    assert rows(check(models[0]))[models[0]]==("verified","verified")
    weight.write_bytes(payload)
    original=a/weight.relative_to(b)
    original.write_bytes(bytes(len(payload)))
    assert rows(check("second",code=6))[models[1]]==("damaged","verified")
    original.write_bytes(payload)
    b.rename(root/"away")
    assert rows(check("first",code=6))[models[0]]==("verified","offline")
    b.symlink_to(root/"away",target_is_directory=True)
    assert rows(check("first",code=6))[models[0]]==("verified","unavailable")
    b.unlink()
    c.rename(b)
    assert rows(check("first",code=6))[models[0]]==("verified","unconfirmed")
    assert "backup_checks" not in run(a, "list")
    print("Current backup checks, missing, damaged, offline, switched vault and read-only behaviour passed")


with tempfile.TemporaryDirectory() as tmp:
    exercise(Path(tmp).resolve())
