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
    master, slave = pty.openpty()
    try:
        with subprocess.Popen([alias,"--plain",clear,"--yes","--permanently"],env=env,
                              stdin=slave,stdout=slave,stderr=slave) as child:
            try:
                data = bytearray()
                until = time.monotonic()+10
                while b"Type the displayed confirmation ID" not in data:
                    assert time.monotonic()<until and child.poll() is None, data
                    if select.select([master],[],[],.2)[0]:
                        data.extend(os.read(master,8192))
                assert b"all vaults" in data and b"private sentinel" not in data
                os.write(master,b"yes\n")
                assert child.wait(timeout=10)==130
            finally:
                if child.poll() is None:
                    child.kill()
    finally:
        os.close(master)
        os.close(slave)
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
