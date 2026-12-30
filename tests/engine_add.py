"""Disposable signed runtime installation. Never execute the payload."""
import json
from pathlib import Path
import subprocess
import tempfile
from runtime_inventory import OTHER
from profile_change import change_host
from portable_verify import sample

KEY = "ed25519:rpiELS7o7vDCYbcic0caIWZD51vd/p6rpl64r3lPjjc="
FIX = Path("crates/rlq-engine/src/archive/stored")


def confirm_removal(env, vault, args, response, expected):
    import os
    import pty
    import select
    import time
    master, slave = pty.openpty()
    try:
        with subprocess.Popen(["target/debug/rlq", "--vault", vault, "--plain", *args,
                               "--yes", "--permanently"], env=env, stdin=slave,
                              stdout=slave, stderr=slave) as child:
            try:
                output = bytearray()
                end = time.monotonic()+45
                while b"Type the displayed confirmation ID" not in output:
                    assert child.poll() is None and time.monotonic() < end, output[:500]
                    if select.select([master], [], [], .2)[0]:
                        output.extend(os.read(master, 4096))
                assert b"v1.2.3" in output and b"last offline copy" in output
                os.write(master, response+b"\n")
                assert child.wait(timeout=45) == expected
            finally:
                if child.poll() is None:
                    child.kill()
    finally:
        os.close(master)
        os.close(slave)


def change_during_write(env, vault, command, change, restore, missing=None):
    """Change a disposable approval input after the vault writer takes its lock."""
    import time
    lock=vault/".reliquary/lock"
    original=lock.read_bytes()
    with subprocess.Popen(["target/debug/rlq","--vault",vault,"--json",*command,"--yes"],
                          env=env,stdout=subprocess.PIPE,stderr=subprocess.PIPE) as child:
        try:
            deadline=time.monotonic()+45
            while lock.read_bytes()==original and child.poll() is None and time.monotonic()<deadline:
                time.sleep(.001)
            assert child.poll() is None and lock.read_bytes()!=original
            change()
            output,errors=child.communicate(timeout=45)
            assert child.returncode!=0 and not json.loads(output)["ok"],(output[:300],errors[:160])
            if missing is not None:
                assert not missing.exists()
        finally:
            if child.poll() is None:
                child.kill()
                child.wait()
            restore()


def change_source_during_staging(env, vault, source, args):
    """A byte-identical replacement cannot inherit an in-flight approval."""
    import shutil
    import time
    replacement = source.with_name("replacement")
    held = source.with_name("held")
    shutil.copytree(source, replacement)
    staging = vault/".reliquary/staging"
    with subprocess.Popen(["target/debug/rlq", "--vault", vault, "--json", *args, "--yes"],
                          env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as child:
        try:
            deadline = time.monotonic() + 45
            while not any(staging.glob(".version-*.partial/source.tar.gz")):
                assert time.monotonic() < deadline and child.poll() is None
                time.sleep(.001)
            source.rename(held)
            replacement.rename(source)
            output, errors = child.communicate(timeout=45)
            assert child.returncode != 0 and not json.loads(output)["ok"], (output[:300], errors[:160])
            assert not any(staging.glob("*.ready"))
            assert not (vault/"engines/llama.cpp/v1.2.3").exists()
        finally:
            if child.poll() is None:
                child.kill()
                child.wait()
            if held.exists():
                if source.exists():
                    source.rename(replacement)
                held.rename(source)


def exercise(root):
    vault = root / "vault"
    source = root / "external"
    version = "v1.2.3"
    target = "macos-arm64-metal"
    folder = source / target
    folder.mkdir(parents=True)
    for name in ("source.json", "source.json.sig", "source.tar.gz"):
        (source/name).write_bytes((FIX/"source"/name).read_bytes())
    manifest = (FIX/"stage/tar.json").read_bytes()
    (folder/"engine.json").write_bytes(manifest)
    (folder/"engine.json.sig").write_bytes((FIX/"source/tar.sig").read_bytes())
    archive = folder/json.loads(manifest)["asset"]
    original = (FIX/"stage/tar.bin").read_bytes()
    archive.write_bytes(original)
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root/"state"), RELIQUARY_OFFLINE="1")

    def call(*args, status=0):
        r = subprocess.run(["target/debug/rlq", "--vault", vault, "--json", *args],
                           env=env, capture_output=True, timeout=45)
        assert r.returncode == status, (args[:2], r.returncode, r.stdout[:500], r.stderr[:250])
        assert KEY.encode() not in r.stdout+r.stderr and str(source).encode() not in r.stdout
        return json.loads(r.stdout).get("error" if status else "data")

    def snapshot():
        return {p: p.lstat().st_mtime_ns for p in root.rglob("*")}

    call("vault", "create", "--yes")
    dest=root/"second"
    subprocess.run(["target/debug/reliquary","--vault",dest,"--json","vault","create","--yes"],
                   env=env,capture_output=True,timeout=45,check=True)
    base = ["engines", "add", version, "--from", source, "--verify-key", KEY]
    args = [*base, "--target", target]
    vault_id = json.loads((vault/".reliquary/vault.json").read_bytes())["vault_id"]
    model = root/"sample-model"
    model.mkdir()
    (model/"weights.bin").write_bytes(b"archive only")
    offer = "rlq --offline --vault VAULT_PATH engines add VERSION --from FOLDER --verify-key KEY --dry-run"
    for mode, approval in [("--plain", "--dry-run"), ("--json", "--yes"), ("--plain", "--yes")]:
        result = subprocess.run(["target/debug/rlq", "--vault", vault, mode, "add", model, approval],
                                env=env, capture_output=True, timeout=45, check=True)
        if mode == "--json":
            body = json.loads(result.stdout)
            assert body["data"]["vault_id"] == vault_id
            message = "\n".join(body["warnings"])
        else:
            message = result.stdout.decode()
        assert message.count(offer) == int(approval == "--yes")
        if approval == "--yes":
            assert vault_id in message and "separate approval" in message
            assert str(root) not in message
        assert not (vault/"engines").exists()

    def review_bytes(plan):
        result = subprocess.run(["target/debug/rlq", "--offline", "--vault", vault, "--plain",
                                 *args, "--dry-run"], env=env, capture_output=True,
                                timeout=45, check=True)
        text = result.stdout.decode()
        assert vault_id in text and offer not in text
        assert f"Additional bytes to copy  {plan['copy_bytes']}\n" in text
        assert f"Estimated additional peak bytes  {plan['peak_bytes']}\n" in text
        assert KEY not in text and str(source) not in text

    change_source_during_staging(env, vault, source, args)
    before = snapshot()
    call(*args, status=4)
    call(*base[:-1], OTHER, "--target", target, "--dry-run", status=4)
    call(*base, "--dry-run", status=6)
    plan = call(*args, "--dry-run")
    review_bytes(plan)
    budget=["save","--plan","250GB","--for","coding","--engine-version",version,
            "--engine-target",target,"--verify-key",KEY]
    external=[*budget,"--engine-from",source]
    estimate=call(*external)
    assert estimate["engine_bytes"]==plan["peak_bytes"] and estimate["engine_shortfall_bytes"]==0
    assert not estimate["engine"]["installed"] and estimate["engine"]["targets"]==[target]
    assert estimate["engine"]["missing_digests"]==plan["input"]["missing_digests"]
    other=call(*external,"--to",dest)
    assert other["volume"]["proposed_bytes"]+other["new_peak_bytes"]+other["engine_bytes"]<=other["volume"]["budget_bytes"]
    plain=subprocess.run(["target/debug/reliquary","--vault",vault,"--plain",*external],
                         env=env,capture_output=True,timeout=45,check=True)
    assert b"Additional peak storage" in plain.stdout and target.encode() in plain.stdout
    assert str(source).encode() not in plain.stdout and KEY.encode() not in plain.stdout
    small=call(*external[:2],"1GB",*external[3:])
    assert small["engine_shortfall_bytes"]==plan["peak_bytes"] and small["new_peak_bytes"]==0
    call(*budget[:-1],OTHER,"--engine-from",source,status=4)
    call(*external,"--all-engines",status=2)
    call(*external,"--yes",status=2)
    call("save","sample","--engine-version",version,"--verify-key",KEY,status=2)
    call("save","--later","test/repo","--verify-key",KEY,status=2)
    assert before == snapshot()
    assert not plan["execution"] and not plan["network"] and plan["trust_change"]
    assert plan["peak_bytes"] > plan["copy_bytes"] > 79800
    assert plan["input"]["commit"] == "a"*40
    assert json.loads(manifest)["asset"] in plan["input"]["missing_digests"]
    saved = root/"approval.json"
    saved.write_text(json.dumps(plan))
    replay = ["--apply-plan", saved, "--yes"]
    call(*replay, status=2)
    archive.write_bytes(original[:-1]+bytes([original[-1]^1]))
    call(*replay, *args, status=6)
    call(*external,status=6)
    assert not (vault/"engines").exists()
    archive.write_bytes(original)
    # Restoring bytes cannot restore the reviewed file identity. A fresh
    # approval may still use the same authenticated staging candidate.
    for member in (archive, source/"source.tar.gz", source/"source.json", source/"source.json.sig",
                   folder/"engine.json", folder/"engine.json.sig"):
        if member != archive:
            replacement = member.with_name("replacement")
            replacement.write_bytes(member.read_bytes())
            replacement.replace(member)
        assert call(*replay, *args, status=4)["code"] == "PLAN_CHANGED", member
        assert not (vault/"engines").exists()
        fresh = call(*args, "--dry-run")
        assert fresh["input"]["staging"] == plan["input"]["staging"]
        saved.write_text(json.dumps(fresh))
    call(*replay, *args)
    installed = vault/"engines/llama.cpp"/version
    assert (installed/"source.tar.gz").read_bytes() == (source/"source.tar.gz").read_bytes()
    assert not (installed/target/"payload/bin/llama-server").stat().st_mode & 0o111
    entry, = call("engines", "list", "--verify-key", KEY)["engine_versions"]
    assert not entry["verified"] and entry["source"]["recovery_verified"]
    assert entry["inventories"][0]["recovery_verified"]
    catalogue = json.loads((root/"state/drives.json").read_bytes())
    receipts = catalogue["engine_recovery"][vault_id][version]
    assert set(receipts) == {"source", target}
    assert all(len(value) == 172 for value in receipts.values())
    assert all(value.encode() not in saved.read_bytes() for value in receipts.values())
    before = snapshot()
    present=call(*budget)
    assert present["engine_bytes"]==0 and present["engine"]["installed"]
    assert call(*external,"--to",dest)["engine_bytes"]>0
    call(*budget,"--to",dest,status=6)
    assert present["engine"]["commit"]==plan["input"]["commit"]
    call(*budget[:-1],OTHER,status=4)
    call(*external,status=4)
    call(*replay, *args, status=4)
    call(*args, "--yes", status=4)
    assert before == snapshot()
    # Recreate the state after complete staging and before the final rename.
    assert not plan["input"]["reuse_staged"]
    stage = vault/".reliquary/staging"/plan["input"]["staging"]
    assert stage.parent == vault/".reliquary/staging" and stage.name.endswith(".ready")
    old_inode = installed.stat().st_ino
    installed.rename(stage)
    before = snapshot()
    retry = call(*args, "--dry-run")
    review_bytes(retry)
    staged=call(*external)
    assert staged["engine_bytes"]==retry["peak_bytes"] and staged["engine"]["reuse_staged"]
    assert retry["input"]["reuse_staged"] and retry["copy_bytes"] == 0
    assert retry["peak_bytes"] < plan["peak_bytes"] and retry["files"] == plan["files"]
    assert snapshot() == before
    saved.write_text(json.dumps(retry))
    foreign_entry = stage/"unexpected"
    foreign_entry.write_bytes(b"keep")
    before = snapshot()
    call(*replay, *args, status=6)
    assert before == snapshot()
    foreign_entry.unlink()
    staged_payload = stage/target/"payload/bin/llama-server"
    intact = staged_payload.read_bytes()
    staged_payload.write_bytes(b"changed")
    call(*args,"--dry-run",status=6)
    staged_payload.write_bytes(intact)
    archive.write_bytes(original[:-1]+bytes([original[-1]^1]))
    call(*args,"--dry-run",status=6)
    archive.write_bytes(original)
    assert not installed.exists()
    assert call(*replay, *args, status=4)["code"] == "PLAN_CHANGED"
    assert not installed.exists() and stage.stat().st_ino == old_inode
    saved.write_text(json.dumps(call(*args, "--dry-run")))
    call(*replay,*args)
    assert installed.stat().st_ino == old_inode and not stage.exists()
    before = snapshot()
    repair = ["engines", "repair", version, "--verify-key", KEY]
    clean = call(*repair, "--dry-run")
    assert clean["peak_bytes"] == 0 and all(x["intact"] for x in clean["engine_damage"])
    assert snapshot() == before
    data = installed/target/"payload/bin/llama-server"
    archive = installed/"source.tar.gz"
    raw = data.read_bytes()
    archive.write_bytes(b"short")
    call(*budget,status=6)
    data.unlink()
    notice = installed/target/"payload/LICENSE"
    original = notice.read_bytes()
    notice.write_bytes(bytes(len(original)))
    before = snapshot()
    call(*repair[:-1], OTHER, "--yes", status=4)
    blocked = call(*repair, "--yes", status=6)
    assert sum(i["deficit"] for i in blocked["inspection"]) == 1
    assert any(i["repairable"] for i in blocked["inspection"])
    assert snapshot() == before and archive.read_bytes() == b"short" and not data.exists()
    notice.write_bytes(original)
    (installed/target/"repair/index.bin").unlink()
    before = snapshot()
    preview = call(*repair, "--dry-run")
    assert snapshot() == before and preview["peak_bytes"] > 0
    assert not preview["network"] and not preview["execution"]
    assert sum(x["damaged_blocks"] for x in preview["engine_damage"]) == 3
    saved.write_text(json.dumps(preview))
    archive.write_bytes(b"alter")
    call(*replay, *repair, status=4)
    assert archive.read_bytes() == b"alter" and not data.exists()
    store = root/"state/drives.json"
    backup = store.read_bytes()
    receipts[target] = receipts["source"]
    store.write_text(json.dumps(catalogue))
    before = snapshot()
    call(*repair, "--yes", status=4)
    assert snapshot() == before
    store.write_bytes(backup)
    host=root/"state/host.id"
    host_bytes=host.read_bytes()
    change_during_write(env,vault,repair,
        lambda:host.write_text("018f7c60-2222-7777-9999-111111111111"),
        lambda:host.write_bytes(host_bytes),data)
    assert archive.read_bytes()==b"alter"
    lock=root/"state/lock"
    held=root/"held-lock"
    def replace_lock():
        lock.rename(held)
        lock.write_bytes(held.read_bytes())
        lock.chmod(0o600)
    change_during_write(env,vault,repair,replace_lock,lambda:held.replace(lock),data)
    assert archive.read_bytes()==b"alter"
    saved.write_text(json.dumps(call(*repair, "--dry-run")))
    call(*replay, *repair)
    assert data.read_bytes() == raw and data.stat().st_mode & 0o777 == 0o600
    assert archive.read_bytes() == (source/"source.tar.gz").read_bytes()
    assert all(x["intact"] for x in call(*repair, "--dry-run")["engine_damage"])
    call(*replay, *repair, status=4)
    call("engines", "list", "--verify-key", KEY)
    # Export the authenticated digest receipts, never the identity key.
    import hashlib
    export_dir = root/"independent"
    export_dir.mkdir(mode=0o700)
    evidence = export_dir/"engine.json"
    export = ["engines", "export-recovery", version, "--verify-key", KEY, "--to", evidence]
    # No catalogue entry exists for this independently prepared vault.
    protected = root/"unregistered"
    sample(protected)
    nested = protected/"vault/models/private"
    nested.mkdir(mode=0o700)
    before = snapshot()
    for flag in ("--dry-run", "--yes"):
        blocked = call(*export[:-1], nested/evidence.name, flag, status=2)
        assert blocked["code"] == "INVALID_INPUT" and before == snapshot()
    before = snapshot()
    plan = call(*export, "--dry-run")
    assert snapshot() == before and plan["disclosure"] and not plan["network"]
    fingerprint = plan["files"][0]["sha256"]
    saved.write_text(json.dumps(plan))
    result = call(*replay, *export)
    assert result["operation_id"] == plan["plan_id"] and result["vault_id"] == vault_id
    assert (root/"state"/(plan["plan_id"]+".receipt")).read_text() == plan["plan_hash"]
    raw_evidence = evidence.read_bytes()
    assert fingerprint == hashlib.sha256(raw_evidence).hexdigest()
    assert str(root).encode() not in raw_evidence and KEY.encode() not in raw_evidence
    assert evidence.stat().st_mode & 0o777 == 0o600
    assert set(json.loads(raw_evidence)) == {"version", "vault", "descriptor", "release",
                                             "signer", "public_key", "receipts"}
    assert json.loads(raw_evidence)["receipts"] == json.loads(store.read_bytes())["engine_recovery"][vault_id][version]
    assert call(*replay, *export, status=4)["code"] == "PLAN_USED"
    assert evidence.read_bytes() == raw_evidence
    call(*export, "--yes", status=4)
    data.unlink()
    foreign = root/"new-profile"
    env["RELIQUARY_HOME"] = str(foreign)
    external = [*repair, "--recovery-file", evidence, "--recovery-sha256", fingerprint]
    before = snapshot()
    call(*repair, "--yes", status=4)
    call(*external[:-2], "--yes", status=2)
    call(*external[:-1], "0"*64, "--yes", status=4)
    review = call(*external, "--dry-run")
    assert review["trust_change"] and review["input"]["recovery_sha256"] == fingerprint
    assert snapshot() == before and not foreign.exists()
    saved.write_text(json.dumps(review))
    evidence.write_bytes(raw_evidence+b" ")
    call(*replay, *external, status=4)
    forged = json.loads(raw_evidence)
    forged["receipts"][target] = forged["receipts"]["source"]
    evidence.write_text(json.dumps(forged))
    call(*external[:-1], hashlib.sha256(evidence.read_bytes()).hexdigest(), "--yes", status=4)
    assert not foreign.exists() and not data.exists()
    evidence.write_bytes(raw_evidence)
    alternate=dict(env,RELIQUARY_HOME=str(root/"other-repair-profile"))
    held_evidence=root/"held-evidence"
    def replace_evidence():
        evidence.rename(held_evidence)
        evidence.write_bytes(raw_evidence)
    change_during_write(alternate,vault,external,replace_evidence,
                         lambda:held_evidence.replace(evidence),data)
    # The bytes are authentic again, but approving the prior observation
    # must not silently authorize a different copy.
    replace_evidence()
    assert call(*replay, *external, status=4)["code"] == "PLAN_CHANGED"
    assert not foreign.exists() and not data.exists()
    saved.write_text(json.dumps(call(*external, "--dry-run")))
    call(*replay, *external)
    assert data.read_bytes() == raw
    assert not (foreign/"identity.key").exists()
    assert "engine_recovery" not in json.loads((foreign/"drives.json").read_bytes())
    call(*repair, "--dry-run", status=4)
    env["RELIQUARY_HOME"] = str(root/"state")
    remove = ["engines", "remove", version, "--verify-key", KEY]
    before = snapshot()
    call(*remove, "--yes", status=4)
    call(*remove[:-1], OTHER, "--yes", "--permanently", status=4)
    for response in (b"", b"yes", b"v1.2.4"):
        confirm_removal(env, vault, remove, response, 130)
    removal = call(*remove, "--dry-run")
    assert removal["permanent"] and removal["effect"] == "permanent"
    expected = {str(p.relative_to(installed)): hashlib.sha256(p.read_bytes()).hexdigest()
                for p in installed.rglob("*") if p.is_file()}
    assert expected == {e["path"]: e["sha256"] for e in removal["files"]}
    assert before == snapshot()
    saved.write_text(json.dumps(removal))
    state = vault/".reliquary/state/00000000-0000-4000-8000-000000000001.json"
    state.write_text(json.dumps({"runtime": version, "outcome": "generated text"}))
    before = snapshot()
    call(*replay, "--permanently", *remove, status=4)
    call(*remove, "--yes", "--permanently", status=4)
    assert before == snapshot()
    remove.append("--release-retention")
    saved.write_text(json.dumps(call(*remove, "--dry-run")))
    unrelated = installed/target/"payload/foreign"
    unrelated.write_bytes(b"keep this")
    before = snapshot()
    call(*replay, "--permanently", *remove, status=6)
    assert before == snapshot()
    unrelated.unlink()
    sibling = installed.parent/"v1.2.4"
    sibling.mkdir(mode=0o700)
    (sibling/"marker").write_bytes(b"unrelated")
    recorded = store.read_bytes()
    change_host(env, vault, vault, *remove, "--permanently")
    assert installed.is_dir() and store.read_bytes() == recorded
    previous = store.with_name("drives-original")
    def replace_catalogue():
        store.rename(previous)
        store.write_bytes(recorded)
        store.chmod(0o600)
    change_during_write(env, vault, [*remove, "--permanently"], replace_catalogue,
                         lambda: previous.replace(store))
    assert installed.is_dir() and store.read_bytes() == recorded
    assert {str(p.relative_to(installed)): hashlib.sha256(p.read_bytes()).hexdigest() for p in installed.rglob("*") if p.is_file()} == expected
    saved.write_text(json.dumps(call(*remove, "--dry-run")))
    call(*replay, "--permanently", *remove)
    assert not installed.exists() and state.exists()
    assert (sibling/"marker").read_bytes() == b"unrelated"
    assert evidence.read_bytes() == raw_evidence and (folder/"engine.json").read_bytes() == manifest
    assert "engine_recovery" not in json.loads(store.read_bytes())
    call(*replay, "--permanently", *remove, status=4)
    call("vault", "forget", vault_id, "--yes")
    call(*repair, "--dry-run", status=4)
    assert "engine_recovery" not in json.loads((root/"state/drives.json").read_bytes())


def interrupt_installation(cli, env, vault, args):
    import time
    command = ["target/debug/reliquary", "--vault", vault, "--json", "--yes", *args]
    version = vault/"engines/llama.cpp/v1.2.3"
    initial = cli(*args, "--dry-run")
    stage = vault/".reliquary/staging"/initial["input"]["staging"]
    assert stage.parent == vault/".reliquary/staging" and not initial["input"]["reuse_staged"]

    def stop_on(path):
        with subprocess.Popen(command, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as child:
            try:
                deadline = time.monotonic() + 120
                while not path.exists() and child.poll() is None and time.monotonic() < deadline:
                    time.sleep(0.001)
                if child.poll() is not None:
                    stdout, stderr = child.communicate()
                    raise AssertionError((child.returncode, stdout[:500], stderr[:250]))
                assert path.is_dir()
            finally:
                if child.poll() is None:
                    child.kill()
                child.communicate(timeout=10)
            assert child.returncode < 0

    stop_on(stage)
    assert not version.exists() and stage.is_dir()
    original = stage.stat().st_ino
    retry = cli(*args, "--dry-run")
    assert retry["input"]["reuse_staged"] and retry["copy_bytes"] == 0
    assert retry["peak_bytes"] < initial["peak_bytes"]
    stop_on(version)
    assert version.stat().st_ino == original and not stage.exists()
    private = Path(env["RELIQUARY_HOME"])/"drives.json"
    descriptor = json.loads((vault/".reliquary/vault.json").read_bytes())
    records = json.loads(private.read_bytes()).get("engine_recovery", {})
    assert len(records.get(descriptor["vault_id"], {}).get("v1.2.3", {})) == 18, "visible version lacks repair receipts"


def interrupt_removal(cli, env, vault, version, remove, vault_id, verifier):
    from base64 import b64decode
    import time

    planned = cli(*remove, "--dry-run")
    original = {entry["path"]: entry for entry in planned["files"]}
    plan = vault.parent/"before-removal.json"
    plan.write_text(json.dumps(planned))
    command = ["target/debug/reliquary", "--vault", vault, "--json", "--apply-plan", plan,
               "--yes", "--permanently", *remove]
    with subprocess.Popen(command, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as child:
        try:
            deadline = time.monotonic() + 120
            while version.exists() and child.poll() is None and time.monotonic() < deadline:
                time.sleep(0.001)
            if child.poll() is not None:
                stdout, stderr = child.communicate()
                raise AssertionError((child.returncode, stdout[:500], stderr[:250]))
            assert not version.exists()
        finally:
            if child.poll() is None:
                child.kill()
            child.communicate(timeout=10)
        assert child.returncode < 0

    store = Path(env["RELIQUARY_HOME"])/"drives.json"
    snapshot = store.read_bytes()
    record = json.loads(snapshot)["engine_removals"][vault_id]["v1.2.3"]
    signature, body = record.split(".", 1)
    verifier.verify(b64decode(signature, validate=True), b"Reliquary-ai runtime removal v1\n"+body.encode())
    assert json.loads(body)["operation"] == planned["plan_id"]
    staged = vault/".reliquary/staging"/("remove-engine-"+planned["plan_id"])
    assert staged.is_dir()
    assert cli("engines","list")["pending_removals"] == ["v1.2.3"]
    cli("--apply-plan", plan, "--yes", "--permanently", *remove, status=4)
    cli("vault", "forget", vault_id, "--yes", status=4)
    cli(*remove[:-1], OTHER, "--dry-run", status=6)
    cli(*remove, "--yes", status=4)
    assert store.read_bytes() == snapshot
    # Simulate loss of a subset, leaving one reviewed directory empty.
    empty = staged/"windows-arm64-cudart/repair"
    for entry in empty.iterdir():
        entry.unlink()
    remaining = {str(p.relative_to(staged)) for p in staged.rglob("*") if p.is_file()}
    assert remaining and remaining < original.keys()
    change_host(env, vault, vault, *remove, "--permanently")
    assert store.read_bytes() == snapshot
    assert remaining == {str(p.relative_to(staged)) for p in staged.rglob("*") if p.is_file()}
    review = cli(*remove, "--dry-run")
    assert review["destination"] == "VAULT/.reliquary/staging/"+staged.name
    assert review["permanent"] and review["files"] == [original[p] for p in sorted(remaining)]
    assert store.read_bytes() == snapshot
    plan.write_text(json.dumps(review))
    foreign = staged/"unknown"
    foreign.mkdir(mode=0o700)
    cli("--apply-plan", plan, "--yes", "--permanently", *remove, status=6)
    assert foreign.is_dir() and store.read_bytes() == snapshot
    foreign.rmdir()
    cli("--apply-plan", plan, "--yes", "--permanently", *remove)
    assert not staged.exists()
    assert cli("engines","list")["pending_removals"] == []
    saved = json.loads(store.read_bytes())
    assert "engine_removals" not in saved and "engine_recovery" not in saved
    cli("--apply-plan", plan, "--yes", "--permanently", *remove, status=4)


def signed_matrix(root):
    from base64 import b64encode
    from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
    from runtime_inventory import sha
    import tarfile
    import zipfile
    import io

    key = Ed25519PrivateKey.generate()
    public = "ed25519:" + b64encode(key.public_key().public_bytes_raw()).decode()
    source = root/"source"
    source.mkdir()

    def sign(path, record):
        raw = json.dumps(record, sort_keys=True).encode()
        path.write_bytes(raw)
        path.with_suffix(".json.sig").write_bytes(b64encode(key.sign(b"Reliquary-ai runtime inventory v1\n"+raw)))

    sign(source/"source.json", json.loads((FIX/"source/source.json").read_bytes()))
    (source/"source.tar.gz").write_bytes((FIX/"source/source.tar.gz").read_bytes())
    targets = {"macos-arm64-metal": "macos-arm64.tar.gz"}
    for platform, prefix, suffix in [("linux", "ubuntu", "tar.gz"), ("windows", "win", "zip")]:
        for arch in ["x64", "arm64"]:
            for backend in ["cpu", "vulkan", "cuda", "cudart"]:
                variant = {"cpu": "cpu-" if platform == "windows" else "",
                           "vulkan": "vulkan-"}.get(backend, "cuda-13.5-")
                targets[f"{platform}-{arch}-{backend}"] = f"{prefix}-{variant}{arch}.{suffix}"

    for target, suffix in targets.items():
        windows = target.startswith("windows-")
        stem = "zip" if windows else "tar"
        folder = source/target
        folder.mkdir()
        record = json.loads((FIX/f"stage/{stem}.json").read_bytes())
        prefix = "llama-v1.2.3-bin-"
        if target.endswith("-cudart"):
            prefix = "cudart-llama-bin-" if windows else "cudart-"+prefix
            lib = "cudart64_13.dll" if windows else "libcudart.so.13"
            data = {lib: b"inert", "LICENSE": b"fixture notice"}
            record["files"] = [dict(path=k, role="library" if k == lib else "notice",
                                    size=len(v), sha256=sha(v)) for k, v in data.items()]
            buffer = io.BytesIO()
            if windows:
                with zipfile.ZipFile(buffer, "w") as archive:
                    for name, value in data.items():
                        item = zipfile.ZipInfo(name)
                        item.external_attr = 0o100600 << 16
                        archive.writestr(item, value)
            else:
                with tarfile.open(fileobj=buffer, mode="w:gz", format=tarfile.USTAR_FORMAT) as archive:
                    for name, value in data.items():
                        item = tarfile.TarInfo(name)
                        item.size = len(value)
                        archive.addfile(item, io.BytesIO(value))
            raw = buffer.getvalue()
        else:
            raw = (FIX/f"stage/{stem}.bin").read_bytes()
        record.update(target=target, asset=prefix+suffix, asset_bytes=len(raw),
                      asset_sha256=sha(raw), publisher_sha256=sha(raw))
        (folder/record["asset"]).write_bytes(raw)
        sign(folder/"engine.json", record)

    return source, public, key, sign


def matrix(root, interrupt=False):
    from base64 import b64decode
    from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
    from runtime_inventory import sha

    source, public, key, sign = signed_matrix(root)
    for mode, expected in [([], 5), (["--all"], 17)]:
        vault = root/f"vault-{expected}"
        env = dict(HOME=str(root), RELIQUARY_HOME=str(root/f"home-{expected}"), RELIQUARY_OFFLINE="1")

        def cli(*args, status=0):
            r = subprocess.run(["target/debug/reliquary", "--vault", vault, "--json", *args],
                               capture_output=True, env=env, timeout=120)
            assert r.returncode == status, (r.returncode, r.stdout[:500], r.stderr[:250])
            return json.loads(r.stdout).get("error" if status else "data")

        cli("vault", "create", "--yes")
        args = ["engines", "add", "v1.2.3", "--from", source, "--verify-key", public, *mode]
        options=["save","--plan","250GB","--for","vision","--engine-version","v1.2.3","--verify-key",public]
        if mode:
            options.append("--all-engines")
        forecast=cli(*options,"--engine-from",source)
        assert len(forecast["engine"]["targets"])==expected and forecast["engine_bytes"]>0
        path = source/("linux-arm64-cudart" if mode else "linux-x64-vulkan")/"engine.json"
        signed = json.loads(path.read_bytes())
        sign(path, dict(signed, commit="b"*40))
        cli(*args, "--yes", status=6)
        assert not (vault/"engines").exists()
        sign(path, signed)
        if mode and interrupt:
            interrupt_installation(cli, env, vault, args)
            cli(*args, "--yes", status=4)
        else:
            cli(*args, "--yes")
        item, = cli("engines", "list", "--verify-key", public)["engine_versions"]
        present=cli(*options)
        assert present["engine"]["installed"] and present["engine_bytes"]==0
        assert present["engine"]["targets"]==forecast["engine"]["targets"]
        assert len(item["inventories"]) == expected and not item["verified"]
        assert all(i["recovery_verified"] and not i["execution"] for i in item["inventories"])
        descriptor = (vault/".reliquary/vault.json").read_bytes()
        vault_id = json.loads(descriptor)["vault_id"]
        home = Path(env["RELIQUARY_HOME"])
        catalogue = json.loads((home/"drives.json").read_bytes())
        receipts = catalogue["engine_recovery"][vault_id]["v1.2.3"]
        verifier = Ed25519PrivateKey.from_private_bytes((home/"identity.key").read_bytes()).public_key()
        assert len(receipts) == expected + 1
        for name, value in receipts.items():
            path = vault/"engines/llama.cpp/v1.2.3"
            if name != "source":
                path = path/name
            manifest = path/("source.json" if name == "source" else "engine.json")
            scope = [vault_id, sha(descriptor), "v1.2.3", sha(key.public_key().public_bytes_raw()),
                     name, sha(manifest.read_bytes())]
            binding = sha(json.dumps(scope, separators=(",", ":")).encode()).encode()
            checksums = bytes.fromhex(sha((path/"SHA256SUMS").read_bytes()))
            hashes = b"".join(bytes.fromhex(sha((path/"repair"/f).read_bytes()))
                              for f in ["index.bin", "recovery.bin"])
            raw = b64decode(value, validate=True)
            assert raw[:64] == hashes
            verifier.verify(raw[64:], b"Reliquary-ai local runtime recovery v1\n"+binding+checksums+hashes)
        version = vault/"engines/llama.cpp/v1.2.3"
        library = (version/"windows-arm64-cudart/payload/cudart64_13.dll" if mode
                   else version/"windows-x64-cpu/payload/bin/llama-server.exe")
        reference = library.read_bytes()
        library.unlink()
        broken = version/"linux-x64-cpu/repair/index.bin"
        broken.write_bytes(b"broken")
        repair = ["engines", "repair", "v1.2.3", "--verify-key", public]
        preview = cli(*repair, "--dry-run")
        assert len(preview["engine_damage"]) == expected+1
        assert sum(not item["intact"] for item in preview["engine_damage"]) == 2
        cli(*repair, "--yes")
        assert library.read_bytes() == reference
        assert broken.read_bytes() == broken.with_name("index.copy.bin").read_bytes()
        remove = ["engines", "remove", "v1.2.3", "--verify-key", public]
        if mode and interrupt:
            interrupt_removal(cli, env, vault, version, remove, vault_id, verifier)
        elif mode:
            cli(*remove, "--yes", "--permanently")
        else:
            confirm_removal(env, vault, remove, b"v1.2.3", 0)
        assert not version.exists()
        logs = list((vault/".reliquary/journal").glob("*.jsonl"))
        events = [json.loads(line) for log in sorted(logs) for line in log.read_text().splitlines()]
        phases = [e["phase"] for e in events if e["action"] == "engines_remove"]
        if mode and interrupt:
            assert phases in (["intent"], ["intent", "promoted"])
            assert [e["phase"] for e in events if e["action"] == "engines_cleanup"] == ["intent", "completed"]
        else:
            assert phases == ["intent", "promoted", "completed"]
        assert [e["phase"] for e in events if e["action"] == "engines_repair"] == ["intent", "completed"]
        adds = [e["phase"] for e in events if e["action"] == "engines_add"]
        if mode and interrupt:
            assert adds.count("intent") == 2
            split = adds.index("intent", 1)
            assert adds[:split] in (["intent"], ["intent", "prepared"])
            assert adds[split:] in (["intent", "prepared"], ["intent", "prepared", "promoted"])
        else:
            assert adds == ["intent", "prepared", "promoted", "completed"]


if __name__ == "__main__":
    import argparse
    parser = argparse.ArgumentParser()
    parser.add_argument("--matrix", action="store_true", help="Sign disposable full sets using Python cryptography")
    parser.add_argument("--interrupt", action="store_true", help="Stop disposable CLI children after installation and removal renames")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve())
    if args.matrix or args.interrupt:
        with tempfile.TemporaryDirectory() as tmp:
            matrix(Path(tmp).resolve(), args.interrupt)
