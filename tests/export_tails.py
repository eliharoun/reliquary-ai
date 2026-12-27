"""Unexpected bytes stay outside the signed payload and remain untrusted."""
from hashlib import sha256
import fcntl
import json
from pathlib import Path
import subprocess
import tempfile
import time


def exercise(root):
    vault, source, dest, saved = (root/n for n in ("vault", "sample", "output", "plan"))
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root/"home"), RELIQUARY_OFFLINE="1")

    def run(*args, code=0, plain=False):
        r = subprocess.run(["target/debug/rlq", "--plain" if plain else "--json", "--vault", vault, *args],
                           env=env, capture_output=True, timeout=45, stdin=subprocess.DEVNULL)
        assert r.returncode == code, (args, r.returncode, r.stdout[:300], r.stderr[:300])
        if plain:
            return (r.stderr if code else r.stdout).decode()
        return json.loads(r.stdout)["error" if code else "data"]

    def snapshot(path):
        return {p: (p.stat().st_size, p.stat().st_mtime_ns) for p in path.rglob("*")}

    source.mkdir()
    (source/"data").write_bytes(b"prefix"*12000)
    (source/"empty").write_bytes(b"")
    run("vault", "create", "--yes")
    mid = run("add", source, "--yes")["model_id"]
    model, = (vault/"models/sample").iterdir()
    args = ["recovery", "export-tails", mid, "--to", dest]
    run(*args, "--dry-run", code=2)
    tails = {"files/data": bytes(range(256))*4100, "files/empty": b"unexpected"}
    tails.update({"repair/recovery.bin":b"recovery tail", "repair/index.bin":b"index tail",
                  "repair/index.copy.bin":b"other index tail", "SHA256SUMS":b"extra sum"})
    offsets = {name: (model/name).stat().st_size for name in tails}
    for name, tail in tails.items():
        with (model/name).open("ab") as f:
            f.write(tail)
    before = snapshot(root)
    report = run("check", mid, "--no-repair", code=6)
    assert report["inspection"]["long_files"] == len(tails)
    assert "export-tails" in report["message"]
    assert "export-tails" in run("check", mid, "--yes", code=6, plain=True)
    preview = run(*args, "--dry-run", plain=True)
    assert "Export extra bytes" in preview and "untrusted" in preview
    plan = run(*args, "--dry-run")
    assert plan["disclosure"] and not plan["execution"] and not plan["network"]
    assert plan["copy_bytes"] > sum(map(len, tails.values()))
    assert {f["path"]: f["sha256"] for f in plan["files"]} == {n: sha256(t).hexdigest() for n,t in tails.items()}
    assert before == snapshot(root)
    saved.write_text(json.dumps(plan))
    with (model/"files/empty").open("wb") as f:
        f.write(b"substitute")
    run("--apply-plan", saved, "--yes", *args, code=4)
    assert not dest.exists()
    (model/"files/empty").write_bytes(tails["files/empty"])
    before = snapshot(vault)
    run(*args[:-1], model/"new", "--yes", code=2)
    for change in ("move-parent","executable"):
        folder=root/change
        folder.mkdir(mode=0o700)
        output=folder/"extra"
        export=[*args[:-1],output]
        approved=run(*export,"--dry-run")
        saved.write_text(json.dumps(approved))
        stage=folder/approved["plan_id"]
        with subprocess.Popen(["target/debug/rlq","--json","--vault",vault,
                "--apply-plan",saved,"--yes",*export],env=env,stdin=subprocess.DEVNULL,
                stdout=subprocess.PIPE,stderr=subprocess.PIPE) as proc:
            try:
                deadline=time.monotonic()+45
                first=stage/"tail-000001.bin"
                while not first.exists() and proc.poll() is None and time.monotonic()<deadline:
                    time.sleep(.001)
                assert first.is_file(),change
                if change=="move-parent":
                    folder.rename(root/"moved")
                    folder.mkdir(mode=0o700)
                    stage=root/"moved"/approved["plan_id"]
                else:
                    first.chmod(0o700)
                stdout,_=proc.communicate(timeout=45)
                assert proc.returncode!=0 and not json.loads(stdout)["ok"],change
            finally:
                if proc.poll() is None:
                    proc.kill()
        assert stage.is_dir() and not (stage.parent/"extra").exists() and not output.exists()
        assert snapshot(vault)==before
    run(*args, "--yes")
    assert snapshot(vault) == before
    manifest = json.loads((dest/"tails.json").read_bytes())
    assert len(manifest) == len(tails) and len(list(dest.iterdir())) == len(tails)+1
    for row in manifest:
        blob = dest/row["file"]
        assert blob.suffix == ".bin" and blob.stat().st_mode & 0o177 == 0
        assert blob.read_bytes() == tails[row["path"]]
        assert row["offset"] == offsets[row["path"]]
        assert row["sha256"] == sha256(blob.read_bytes()).hexdigest()
    snapshot_before = snapshot(dest)
    run(*args, "--yes", code=4)
    assert snapshot_before == snapshot(dest)
    assert not run("check", mid, "--no-repair", code=6)["inspection"]["intact"]
    trim = ["recovery", "discard-tails", mid]
    run("recovery", "discard-tails", "sample", "--yes", "--permanently", code=2)
    preview = run(*trim, "--dry-run")
    assert preview["permanent"] and preview["effect"] == "permanent"
    assert preview["files"] == plan["files"]
    assert "export-tails" in run(*trim, "--dry-run", plain=True)
    run(*trim, "--yes", code=4)
    run(*trim, "--permanently", code=4)
    assert snapshot(vault) == before
    saved.write_text(json.dumps(preview))
    target = model/"files/data"
    data = target.read_bytes()
    target.write_bytes(data[:-1]+b"z")
    run("--apply-plan", saved, "--yes", "--permanently", *trim, code=4)
    assert target.read_bytes() == data[:-1]+b"z"
    target.write_bytes(b"x"+data[1:])
    damaged = snapshot(vault)
    run(*trim, "--yes", "--permanently", code=6)
    assert snapshot(vault) == damaged
    target.write_bytes(data)
    # A lock on the last file must stop the entire action before the first cut.
    intact_tails = snapshot(model)
    with (model/"SHA256SUMS").open("rb") as locked:
        fcntl.flock(locked, fcntl.LOCK_EX | fcntl.LOCK_NB)
        run(*trim, "--yes", "--permanently", code=9)
    assert snapshot(model) == intact_tails
    def change_profile(*command):
        # The vault writer starts only after the approved plan has been
        # consumed. Change the private profile during the locked scan.
        host=root/"home/host.id"
        original=host.read_bytes()
        lock=vault/".reliquary/lock"
        stamp=lock.read_bytes()
        frozen=snapshot(model)
        with subprocess.Popen(["target/debug/rlq","--json","--vault",vault,*command,"--yes"],
                env=env,stdin=subprocess.DEVNULL,stdout=subprocess.PIPE,stderr=subprocess.PIPE) as proc:
            try:
                deadline=time.monotonic()+45
                while lock.read_bytes()==stamp and proc.poll() is None and time.monotonic()<deadline:
                    time.sleep(.001)
                assert proc.poll() is None and lock.read_bytes()!=stamp
                host.write_text("018f7c60-2222-7777-9999-111111111111")
                stdout,_=proc.communicate(timeout=45)
                assert proc.returncode!=0 and not json.loads(stdout)["ok"]
                assert snapshot(model)==frozen,command
            finally:
                if proc.poll() is None:
                    proc.kill()
                    proc.wait()
                host.write_bytes(original)
    change_profile(*trim,"--permanently")
    assert target.read_bytes()==data
    saved.write_text(json.dumps(run(*trim, "--dry-run")))
    run("--apply-plan", saved, "--yes", "--permanently", *trim)
    events = [json.loads(line) for path in (vault/".reliquary/journal").glob("*.jsonl")
              for line in path.read_bytes().splitlines()]
    operation = json.loads(saved.read_bytes())["plan_id"]
    events = [event for event in events if event["operation"] == operation]
    assert [e["phase"] for e in events] == ["intent", "completed"]
    assert all(e["action"] == "discard_tails" and e["inputs"] == [mid] and e["undo"] is None
               for e in events)
    assert [e["result"] for e in events] == ["pending", "discarded"]
    for name, length in offsets.items():
        assert (model/name).stat().st_size == length
    missing=model/"files/data"
    missing.write_bytes(b"X"+missing.read_bytes()[1:])
    change_profile("check",mid)
    assert missing.read_bytes().startswith(b"X")
    repair_plan=run("check",mid,"--dry-run")
    repair_file=root/"repair.json"
    repair_file.write_text(json.dumps(repair_plan))
    run("--apply-plan",repair_file,"--yes","check",mid)
    events=[json.loads(line) for path in (vault/".reliquary/journal").glob("*.jsonl")
            for line in path.read_bytes().splitlines()]
    assert [e["phase"] for e in events if e["operation"]==repair_plan["plan_id"]]==["intent","completed"]
    assert missing.read_bytes()==(source/"data").read_bytes()
    assert run("check", mid, "--no-repair")["intact"]
    assert snapshot_before == snapshot(dest)
    run("--apply-plan", saved, "--yes", "--permanently", *trim, code=4)



with tempfile.TemporaryDirectory() as tmp:
    exercise(Path(tmp).resolve())
print("Tail export, stale approval, lock contention, permanent discard and final verification passed")
