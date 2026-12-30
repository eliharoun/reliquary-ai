"""Clear only the exact reviewed private history without any connected drive."""
import json
import os
from pathlib import Path
import pty
import select
import subprocess
import tempfile
import time

def exercise(root, alias):
    home = root / "state"
    vault = root / "drive"
    env = dict(RELIQUARY_HOME=str(home), RELIQUARY_OFFLINE="1", HOME=str(root), NO_COLOR="1")
    def run(*args, code=0):
        p = subprocess.run([alias, "--json", *args], env=env, capture_output=True, timeout=20)
        assert p.returncode == code, (args, p.returncode, p.stdout[:300], p.stderr[:140])
        assert b"private sentinel" not in p.stdout + p.stderr
        return json.loads(p.stdout)["error" if code else "data"]
    run("--vault", vault, "vault", "create", "--yes")
    run("--vault", vault, "settings", "set", "history", "on", "--yes")
    vault.rename(root / "unplugged")
    clear = "clear-history"
    history = home / "chat-history"
    dry = [clear, "--dry-run"]
    run(*dry, code=3)
    assert not history.exists()
    history.mkdir(mode=0o700)
    def create(path, data):
        path.write_bytes(data)
        path.chmod(0o600)
    a = history / "chat-019246fc-8dd0-7a40-8c0e-b878580cd080.json"
    b = history / "chat-019246fc-8dd0-7a40-8c0e-b878580cd081.partial"
    raw = b'{"version":1,"turns":[["question","private sentinel"]]}'
    create(a, raw)
    create(b, raw[:32])
    protected = [home / name for name in ("identity.key","drives.json","host.id","config.toml")]
    create(home / "cache-marker", b"private sentinel")
    protected.append(home / "cache-marker")
    baseline = [path.read_bytes() for path in protected]
    def snapshot():
        return {p:p.lstat().st_mtime_ns for p in root.rglob("*")}
    before = snapshot()
    plan = run(*dry)
    assert plan["permanent"] and not plan["execution"] and not plan["network"]
    assert [f["path"] for f in plan["files"]] == [a.name,b.name]
    assert run(clear, "--yes", code=4)["code"] == "NEEDS_APPROVAL"
    assert run(clear, "--permanently", code=4)["code"] == "NEEDS_APPROVAL"
    assert snapshot() == before
    complete, partial = (p.stem.removeprefix("chat-") for p in (a,b))
    def terminal(selection, answer, code):
        master, slave = pty.openpty()
        try:
            with subprocess.Popen([alias,"--plain",clear,*selection,"--yes","--permanently"],env=env,
                                  stdin=slave,stdout=slave,stderr=slave) as child:
                try:
                    data = bytearray()
                    until = time.monotonic()+10
                    while b"Type the displayed confirmation ID" not in data:
                        assert time.monotonic()<until and child.poll() is None, data
                        if select.select([master],[],[],.2)[0]:
                            data.extend(os.read(master,8192))
                    assert b"private sentinel" not in data
                    if selection:
                        assert b"all vaults" not in data and selection[1].encode() in data
                        assert b"Interrupted save ID" in data and complete.encode() not in data
                    else:
                        assert b"all vaults" in data
                    os.write(master,answer.encode()+b"\n")
                    assert child.wait(timeout=10)==code
                finally:
                    if child.poll() is None:
                        child.kill()
        finally:
            os.close(master)
            os.close(slave)
    terminal([], "yes", 130)
    terminal(["--chat",partial], partial+" ", 130)
    assert before == snapshot()
    file = root / "plan"
    file.write_text(json.dumps(plan))
    apply = ["--apply-plan", file,"--yes","--permanently"]
    a.write_bytes(raw.replace(b"question",b"different"))
    run(*apply, code=4)
    a.write_bytes(raw)
    run(*apply, code=4)
    extra = history / "identity.key"
    create(extra, b"placeholder")
    run(*dry, code=6)
    extra.unlink()
    extra.symlink_to(home/"identity.key")
    run(*dry, code=6)
    extra.unlink()
    extra.hardlink_to(a)
    run(*dry, code=6)
    extra.unlink()
    assert a.read_bytes()==raw
    # Show exact selectors and sizes, without displaying a transcript.
    def plain(*args):
        p = subprocess.run([alias, "--plain", *dry, *args], env=env, stdin=subprocess.DEVNULL,
                           capture_output=True, check=True, timeout=20)
        assert b"private sentinel" not in p.stdout+p.stderr and b"question" not in p.stdout+p.stderr
        return p.stdout.decode()
    listing = plain()
    assert f"Completed chat ID  {complete}  {len(raw)} B" in listing
    assert f"Interrupted save ID  {partial}  32 B" in listing
    assert "clear-history --chat ID --dry-run" in listing
    selected = [clear, "--chat", complete]
    interrupted = [clear, "--chat", partial]
    for bad in (complete.upper(), a.name, str(a), "../"+complete):
        assert run(*dry,"--chat",bad,code=2)["code"]=="INVALID_INPUT"
    assert run(*dry,"--chat",complete[:-1]+"2",code=3)["code"]=="NOT_FOUND"
    duplicate = a.with_suffix(".partial")
    create(duplicate, raw[:14])
    assert run(*selected,"--dry-run",code=6)["code"]=="DAMAGED"
    duplicate.unlink()
    before = snapshot()
    for args, chat, path, partial_save in ((selected,complete,a,False),(interrupted,partial,b,True)):
        preview = run(*args,"--dry-run")
        assert preview["input"] == dict(action="remove_chat",chat=chat,partial=partial_save)
        assert preview["permanent"] and not preview["network"] and not preview["execution"]
        entry, = preview["files"]
        assert entry["path"] == path.name and entry["size"] == path.stat().st_size
        for flag in ("--yes","--permanently"):
            blocked = run(*args,flag,code=4)
            assert blocked["code"]=="NEEDS_APPROVAL"
            assert blocked["next"] == [f"rlq clear-history --chat {chat} --dry-run"]
    assert partial not in plain("--chat",complete)
    assert complete not in plain("--chat",partial)
    assert snapshot() == before
    file.write_text(json.dumps(run(*dry)))
    assert run(*apply,*selected,code=4)["code"]=="PLAN_CHANGED"
    file.write_text(json.dumps(run(*selected,"--dry-run")))
    for command in ([clear],interrupted):
        assert run(*apply,*command,code=4)["code"]=="PLAN_CHANGED"
    assert run(*apply,"--confirm-id",partial,code=2)["code"]=="INVALID_INPUT"
    held = root/"held"
    a.rename(held)
    create(a,raw)
    assert run(*apply,code=4)["code"]=="PLAN_CHANGED"
    assert a.read_bytes()==held.read_bytes()==raw and b.read_bytes()==raw[:32]
    file.write_text(json.dumps(run(*selected,"--dry-run")))
    # Without a command, apply only the exact scope of the reviewed operation.
    assert run(*apply)["removed"]==1
    assert not a.exists() and b.read_bytes()==raw[:32]
    assert run(*apply,code=4)["code"]=="PLAN_USED"
    create(a,raw)
    terminal(["--chat",partial], partial, 0)
    assert not b.exists() and a.read_bytes()==raw
    create(b,raw[:32])
    file.write_text(json.dumps(run(*interrupted,"--dry-run")))
    assert run(*apply,*interrupted)["removed"]==1
    assert run(*apply,*interrupted,code=4)["code"]=="PLAN_USED"
    assert not b.exists() and a.read_bytes()==raw
    create(b,raw[:32])
    file.write_text(json.dumps(run(*dry)))
    result=run(*apply)
    assert result["removed"] == 2 and not history.exists()
    run(*apply, code=4)
    assert baseline == [path.read_bytes() for path in protected]
    assert run("settings","get")["history"]

for name in ("rlq","reliquary"):
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve(), Path("target/debug") / name)
print("Offline history clear, exact approval, replay, tamper, links and unrelated state passed")
