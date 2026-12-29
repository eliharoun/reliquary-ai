"""Standalone offline recovery binds approvals to the original evidence."""
from hashlib import sha256
import fcntl
import os
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import time


def exercise(root):
    vault, src, proof, dest, saved = (root/n for n in ("vault", "source", "proof", "out", "plan"))
    def run(*args, kit=True, code=0, plain=False):
        cmd = ["target/debug/rlq-recover"] if kit else ["target/debug/rlq", "--vault", vault]
        home = root/("unused" if kit else "original")
        result = subprocess.run([*cmd, "--plain" if plain else "--json", *args],
            env=dict(HOME=str(root), RELIQUARY_HOME=str(home), RELIQUARY_OFFLINE="1"),
            stdin=subprocess.DEVNULL, capture_output=True, timeout=45)
        assert result.returncode == code, (args, result.returncode, result.stdout[:500], result.stderr[-200:])
        if plain:
            return (result.stderr if code else result.stdout).decode()
        return json.loads(result.stdout)["error" if code else "data"]

    src.mkdir()
    payload = b"test"*4000
    (src/"weights").write_bytes(payload)
    run("vault", "create", "--yes", kit=False)
    mid = run("add", src, "--yes", kit=False)["model_id"]
    run("recovery", "export", mid, "--to", proof, "--with-index", "--yes", kit=False)
    no_index = root/"minimal"
    run("recovery", "export", mid, "--to", no_index, "--yes", kit=False)
    model, = (vault/"models"/"source").iterdir()
    raw = (proof/"identity.json").read_bytes()
    digest = sha256(raw).hexdigest()
    pin = ["--identity-sha256", digest]
    verify = ["verify", model, "--evidence", proof]
    restore = ["restore", model, "--evidence", proof, "--to", dest]
    snapshot = lambda: {f:f.lstat().st_mtime_ns for f in root.rglob("*")}
    before = snapshot()
    unconfirmed = run("verify",model,code=4)
    assert unconfirmed["code"]=="IDENTITY_UNCONFIRMED"
    report=unconfirmed["inspection"]
    assert report["integrity_matches"] and not report["intact"] and not report["identity_confirmed"]
    assert report["pin"]==json.loads(raw)["pin"] and "identity_sha256" not in report
    plain=run("verify",model,plain=True,code=4)
    assert report["pin"]["fingerprint"] in plain and "signer is unconfirmed" in plain
    run("verify",model,*pin,code=2)
    run("restore",model,"--to",dest,"--yes",code=2)
    assert snapshot()==before
    descriptor = vault/".reliquary/vault.json"
    original = descriptor.read_bytes()
    descriptor.write_bytes(json.dumps(dict(json.loads(original), min_reader=99)).encode())
    assert run("verify", model, code=2)["code"] == "UNSUPPORTED"
    assert "different reader" in run("verify", model, plain=True, code=2)
    descriptor.write_bytes(original)
    moved = root/"moved-descriptor"
    descriptor.rename(moved)
    descriptor.symlink_to(moved)
    run("verify", model, code=6)
    descriptor.unlink()
    moved.rename(descriptor)
    sig=model/"model.json.sig"
    saved_sig=sig.read_bytes()
    sig.write_bytes(b"bad")
    conflict=run("verify",model,code=6)
    assert conflict["code"]=="ALTERED" and conflict["inspection"]["altered"]
    assert run(*verify,code=6)["code"]=="ALTERED"
    assert run(*restore,"--yes",code=6)["code"]=="ALTERED" and not dest.exists()
    sig.write_bytes(saved_sig)
    copies=[model/"model.json",model/"repair/model.json.copy"]
    record=copies[0].read_bytes()
    for path in copies:
        path.unlink()
    assert run(*verify,code=6)["code"]=="DAMAGED"
    missing=root/"missing-records"
    rescue=[*restore[:-1],missing]
    run(*rescue,"--dry-run")
    assert not missing.exists()
    assert run(*rescue,"--yes")["intact"]
    assert all(not path.exists() for path in copies)
    assert (missing/"model.json").read_bytes()==record
    assert (missing/"repair/model.json.sig.copy").read_bytes()==saved_sig
    assert run("verify",missing,"--evidence",proof,*pin)["intact"]
    for path in copies:
        path.write_bytes(record)
    assert run(*verify)["intact"]
    run(*verify, "--identity-sha256", "0"*64, code=6)
    run(*verify, "--identity-sha256", digest[:-1], code=2)
    assert run(*verify, *pin)["identity_sha256"] == digest
    assert digest in run(*verify, *pin, plain=True)
    donor = root/"donor"
    shutil.copytree(model, donor)
    (donor/"repair"/"index.bin").write_bytes(b"broken")
    (model/"files"/"weights").write_bytes(b"X"+payload[1:])
    local = run("verify",model,code=6)["inspection"]
    assert not local["integrity_matches"] and local["damaged_blocks"]==1
    assert not run(*verify, *pin, code=6)["inspection"]["intact"]
    for name in ("index.bin", "index.copy.bin"):
        (model/"repair"/name).write_bytes(b"broken")
    report = run(*verify, *pin, code=6)["inspection"]
    assert report["damaged_blocks"] == 1 and report["deficit"] == 0
    assert report["external_index"] and report["index_valid"] == [False, False]
    unknown = run("verify", model, "--evidence", no_index, code=6)["inspection"]
    assert unknown["damaged_blocks"] is None and unknown["deficit"] is None
    assert unknown["differing_files"] == 1 and not unknown["external_index"]
    assert "verified exported index" in run(*verify, code=6, plain=True)
    assert "Block counts are unknown" in run("verify", model, "--evidence", no_index, code=6, plain=True)
    minimal = ["restore", model, "--evidence", no_index]
    before = set(root.iterdir())
    for flag in ("--dry-run", "--yes"):
        run(*minimal, "--to", dest, flag, code=6)
    assert set(root.iterdir()) == before
    rescued = root/"donor-result"
    with_donor = [*minimal, "--from", donor, "--to", rescued]
    # Evidence must remain separate from every copy supplying bytes.
    for nested, original in [(no_index/"nested", donor), (donor/"nested", no_index)]:
        shutil.copytree(original, nested)
        selected = [nested if arg == original else arg for arg in with_donor]
        before = {p:p.stat().st_mtime_ns for p in root.rglob("*")}
        for flag in ("--dry-run", "--yes"):
            run(*selected, flag, code=6)
            assert before == {p:p.stat().st_mtime_ns for p in root.rglob("*")}
        shutil.rmtree(nested)
    run(*with_donor, "--dry-run")
    assert not rescued.exists()
    assert run(*with_donor, "--yes")["intact"]
    assert (rescued/"files"/"weights").read_bytes() == payload
    saved.write_text(json.dumps(run(*minimal, "--from", donor, "--to", dest, "--dry-run")))
    (donor/"files"/"weights").write_bytes(b"Y"+payload[1:])
    run(*minimal, "--from", donor, "--to", dest, "--yes", "--apply-plan", saved, code=4)
    (donor/"files"/"weights").write_bytes(payload)
    (donor/"repair"/"index.copy.bin").write_bytes(b"broken")
    run(*with_donor, "--dry-run", code=4)
    run(*minimal, "--from", donor, "--to", dest, "--dry-run", code=6)
    intact = root/"intact-result"
    (donor/"repair"/"recovery.bin").write_bytes(b"broken")
    whole = ["restore", donor, "--evidence", no_index, "--to", intact]
    run(*whole, "--dry-run")
    assert not intact.exists()
    assert run(*whole, "--yes")["intact"]
    assert run("verify", intact, "--evidence", no_index)["intact"]
    assert (intact/"files"/"weights").read_bytes() == payload
    assert (donor/"repair"/"recovery.bin").read_bytes() == b"broken"
    assert not dest.exists()
    run(*restore, "--identity-sha256", "0"*64, "--yes", code=6)
    # Replacing even an optional component with identical bytes must
    # invalidate the approval before a staging folder or intent is written.
    for name in ("identity.json","model.json","model.json.sig","index.bin","SHA256SUMS","README.txt"):
        stale = run(*restore, *pin, "--dry-run")
        saved.write_text(json.dumps(stale))
        path = proof/name
        replacement = root/"same-bytes"
        shutil.copyfile(path, replacement)
        replacement.chmod(0o600)
        replacement.replace(path)
        before = snapshot()
        assert run(*restore,*pin,"--apply-plan",saved,"--yes",code=4)["code"]=="PLAN_CHANGED"
        assert before == snapshot() and not dest.exists()
    plan = run(*restore, "--dry-run")
    saved.write_text(json.dumps(plan))
    apply = ["--apply-plan", saved, "--yes"]
    (proof/"identity.json").write_bytes(raw+b"\n")
    assert run(*restore, *apply, code=4)["code"] == "PLAN_CHANGED"
    (proof/"identity.json").write_bytes(raw)
    proof.rename(root/"original-proof")
    shutil.copytree(root/"original-proof", proof)
    assert run(*restore, *apply, code=4)["code"] == "PLAN_CHANGED"
    plan = run(*restore, *pin, "--dry-run")
    assert plan["vault_id"] == json.loads(raw)["pin"]["vault"]
    unit = os.statvfs(root).f_frsize
    def rounded(n):
        return ((n + unit - 1) // unit) * unit
    index_bytes = (proof/"index.bin").stat().st_size
    # One payload, two permanent indexes and scratch, parity, metadata,
    # intent and three directories (stage, files, repair).
    peak = (rounded(len(payload)) + 3*rounded(index_bytes) + rounded(2*65536)
            + rounded(64 << 20) + rounded(64) + 3*unit)
    assert plan["peak_bytes"] == peak, (plan["peak_bytes"], peak)
    assert digest in run(*restore, *pin, "--dry-run", plain=True)
    saved.write_text(json.dumps(plan))
    run(*restore, *apply, code=4)
    assert not dest.exists()
    intent = root/(".rlq-restore-"+plan["plan_id"]+".intent")
    assert not intent.exists()
    for offset in (-3600, 3600):
        shifted = dict(plan, created_at=plan["created_at"]+offset,
                       expires_at=plan["expires_at"]+offset)
        bound = {k:v for k,v in shifted.items() if k not in ("plan_hash","free_bytes")}
        shifted["plan_hash"] = sha256(json.dumps(bound, ensure_ascii=False,
            separators=(",",":"), sort_keys=True).encode()).hexdigest()
        saved.write_text(json.dumps(shifted))
        before = snapshot()
        assert run(*restore,*pin,*apply,code=4)["code"] == "PLAN_EXPIRED"
        assert snapshot() == before
    saved.write_text(json.dumps(plan))
    fd = os.open(root,os.O_RDONLY|os.O_DIRECTORY)
    try:
        fcntl.flock(fd,fcntl.LOCK_EX|fcntl.LOCK_NB)
        assert run(*restore,*pin,*apply,code=9)["code"] == "VAULT_BUSY"
        assert not intent.exists() and not dest.exists()
    finally:
        os.close(fd)
    assert run(*restore, *pin, *apply)["intact"]
    assert intent.read_text()==plan["plan_hash"] and intent.stat().st_mode & 0o777 == 0o600
    dest.rename(root/"completed")
    assert run(*restore,*pin,*apply,code=4)["code"]=="PLAN_USED"
    assert not dest.exists()
    (root/"completed").rename(dest)
    assert (dest/"files"/"weights").read_bytes() == payload
    assert (model/"files"/"weights").read_bytes() == b"X"+payload[1:]
    # Exercise the 16 MiB donor cache boundary through both CLI phases.
    large, evidence, other, result = (root/n for n in ("large", "evidence", "other", "result"))
    large.mkdir()
    block = 65536
    with (large/"weights").open("wb") as out:
        for i in range(288):
            out.write(sha256(str(i).encode()).digest() * (block//32))
    mid = run("add", large, "--yes", kit=False)["model_id"]
    # Wait for actual output so each change follows plan validation.
    for change in ("move-export","expose-guide"):
        folder=root/change
        folder.mkdir(mode=0o700)
        output=folder/"records"
        export=["recovery","export",mid,"--to",output,"--with-index"]
        preview=run(*export,"--dry-run",kit=False)
        assert preview["disclosure"] and not preview["network"]
        saved.write_text(json.dumps(preview))
        staged=folder/preview["plan_id"]
        with subprocess.Popen(["target/debug/rlq","--json","--vault",vault,*apply,*export],
                env=dict(HOME=str(root),RELIQUARY_HOME=str(root/"original"),RELIQUARY_OFFLINE="1"),
                stdin=subprocess.DEVNULL,stdout=subprocess.PIPE,stderr=subprocess.PIPE) as proc:
            try:
                deadline=time.monotonic()+45
                while not (staged/"README.txt").exists() and proc.poll() is None and time.monotonic()<deadline:
                    time.sleep(.005)
                if not (staged/"README.txt").exists():
                    assert proc.poll() is not None, ("stage timeout",change)
                    stdout,stderr=proc.communicate()
                    raise AssertionError((change,proc.returncode,stdout[:350],stderr[-150:]))
                if change=="move-export":
                    folder.rename(root/"moved-export")
                    folder.mkdir(mode=0o700)
                    staged=root/"moved-export"/preview["plan_id"]
                else:
                    (staged/"README.txt").chmod(0o700)
                stdout,_=proc.communicate(timeout=45)
                assert proc.returncode!=0 and not json.loads(stdout)["ok"],change
            finally:
                if proc.poll() is None:
                    proc.kill()
        assert staged.is_dir() and not output.exists() and not (staged.parent/"records").exists()
    run("recovery", "export", mid, "--to", evidence, "--yes", kit=False)
    damaged, = (vault/"models"/"large").iterdir()
    shutil.copytree(damaged, other)
    with (damaged/"files"/"weights").open("r+b") as out:
        out.write(bytes(block * 272))
    args = ["restore", damaged, "--evidence", evidence, "--from", other, "--to", result]
    shortage = run("restore", damaged, "--evidence", evidence, "--to", result, "--dry-run", code=6)
    assert shortage["deficit"] == 257 and not result.exists()
    assert shortage["deficit_windows"] == [{"window": 0, "blocks": 257}]
    # Intervene only after the worker creates its own unpublished stage.
    for change in ("move-parent","new-vault","replace-donor-record","replace-evidence","replace-intent",
                   "expose-recovery","extra-file","empty-folder","executable-payload","change-readme"):
        parent=root/change
        parent.mkdir(mode=0o700)
        alternate=[*args[:-1],parent/"restored"]
        approved=run(*alternate,"--dry-run")
        saved.write_text(json.dumps(approved))
        stage=parent/approved["plan_id"]
        observed=stage if change=="move-parent" else stage/"repair"/"recovery.bin"
        if change=="change-readme":
            observed=stage/"README.txt"
        with subprocess.Popen(["target/debug/rlq-recover","--json",*alternate,*apply],
                env=dict(HOME=str(root),RELIQUARY_HOME=str(root/"unused"),RELIQUARY_OFFLINE="1"),
                stdin=subprocess.DEVNULL,stdout=subprocess.PIPE,stderr=subprocess.PIPE) as proc:
            try:
                deadline=time.monotonic()+45
                while not observed.exists() and proc.poll() is None and time.monotonic()<deadline:
                    time.sleep(.005)
                assert observed.exists(), ("missing stage",change)
                if change=="move-parent":
                    moved=root/"moved"
                    parent.rename(moved)
                    parent.mkdir(mode=0o700)
                    stage=moved/approved["plan_id"]
                elif change=="new-vault":
                    (parent/".reliquary").mkdir(mode=0o700)
                elif change=="extra-file":
                    unexpected=stage/"unexpected.txt"
                    unexpected.write_bytes(b"unreviewed")
                    unexpected.chmod(0o600)
                elif change=="empty-folder":
                    (stage/"files"/"unexpected").mkdir(mode=0o700)
                elif change=="executable-payload":
                    (stage/"files"/"weights").chmod(0o700)
                elif change=="change-readme":
                    observed.write_bytes(b"unreviewed")
                elif change=="expose-recovery":
                    observed.chmod(0o644)
                elif change=="replace-intent":
                    marker=parent/(".rlq-restore-"+approved["plan_id"]+".intent")
                    replacement=root/"new-marker"
                    replacement.write_bytes(marker.read_bytes())
                    replacement.chmod(0o600)
                    replacement.replace(marker)
                elif change=="replace-evidence":
                    replacement=root/"new-evidence"
                    shutil.copyfile(evidence/"README.txt",replacement)
                    replacement.replace(evidence/"README.txt")
                else:
                    # The donor read has finished. Replace its checksum list
                    # with identical bytes while output protection is built.
                    replacement=root/"replacement"
                    shutil.copyfile(other/"SHA256SUMS",replacement)
                    replacement.replace(other/"SHA256SUMS")
                stdout,_=proc.communicate(timeout=45)
                assert proc.returncode!=0 and not json.loads(stdout)["ok"],change
            finally:
                if proc.poll() is None:
                    proc.kill()
        assert stage.is_dir() and not (stage.parent/"restored").exists()
        if change=="move-parent":
            assert not list(parent.iterdir())
    saved.write_text(json.dumps(run(*args, "--dry-run")))
    assert not result.exists()
    started = time.monotonic()
    report = run(*args, *apply)
    elapsed = time.monotonic() - started
    assert report["intact"] and report["reconstructed_blocks"] == 15
    assert report["donor_bytes"] == (257 + 8) * block
    assert report["source_bytes"] == (303 + 8 * 46) * block
    assert (result/"files"/"weights").read_bytes() == (large/"weights").read_bytes()
    assert not (root/"unused").exists()
    print(f"Verified 288-block donor restore in {elapsed:.2f} seconds")


with tempfile.TemporaryDirectory() as tmp:
    exercise(Path(tmp).resolve())
print("Standalone recovery digest, stale evidence and separate restoration OK")
