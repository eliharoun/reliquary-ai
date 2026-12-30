"""F18. Export one incomplete offline drill to an isolated vault or folder."""
import json
import os
from pathlib import Path
import pty
import re
import select
import subprocess
import sys
import tempfile
import time
from uuid import UUID

CLI = "target/debug/rlq"
WORKER = "target/debug/examples/gallery"
HASH = re.compile(rb"Report plan hash\s+([a-f0-9]{64})\b")
SAVED = b"Saved both drill reports."


def terminal(command, env, status=6, *, answer=None, before_confirm=None):
    master, slave = pty.openpty()
    try:
        with subprocess.Popen(command, stdin=slave, stdout=slave, stderr=slave, env=env) as proc:
            try:
                deadline = time.monotonic() + 45
                data = b""
                while b"Type the full report plan hash" not in data:
                    assert time.monotonic() < deadline and proc.poll() is None, data
                    if select.select([master], [], [], 1)[0]:
                        data += os.read(master, 4096)
                (digest,) = HASH.findall(data)
                if before_confirm:
                    before_confirm()
                os.write(master, (digest if answer is None else answer) + b"\n")
                assert proc.wait(timeout=30) == status, (status, proc.returncode)
                while select.select([master], [], [], 0)[0]:
                    data += os.read(master, 4096)
                assert (SAVED in data) == (status == 6), data
                return data
            finally:
                if proc.poll() is None:
                    proc.kill()
    finally:
        os.close(master)
        os.close(slave)


def check_name(folder):
    assert folder.startswith("drill-")
    ident = UUID(folder.removeprefix("drill-"))
    assert ident.version == 7 and folder == f"drill-{ident}"


def trial(root, native=False):
    home = root / "private"
    vault = root / "vault"
    external = root / "external"
    external.mkdir(mode=0o700)
    source = root / "private-sentinel"
    source.mkdir()
    payload = b"private-model-bytes"
    (source / "sentinel.bin").write_bytes(payload)
    env = dict(HOME=str(root), RELIQUARY_HOME=str(home), RELIQUARY_OFFLINE="1",
               HF_TOKEN="synthetic-secret")
    base = [CLI, "--vault", vault]

    def invoke(*args, status=0):
        result = subprocess.run([*base, *args], env=env, stdin=subprocess.DEVNULL,
                                capture_output=True, timeout=45)
        assert result.returncode == status, (args, result.returncode, result.stderr[:400])
        return result.stderr if status and "--plain" in args else result.stdout

    def private(raw):
        for value in (str(root).encode(), b"synthetic-secret", b"private-sentinel",
                      b"sentinel.bin", payload):
            assert value not in raw

    drive = json.loads(invoke("--json", "vault", "create", "--yes"))["data"]["vault_id"]
    model = json.loads(invoke("--json", "add", source, "--yes"))["data"]["model_id"]
    drill = ["check", "--drill"]
    raw = invoke("--json", *drill, status=6)
    private(raw)
    original = json.loads(raw)["error"]["inspection"]
    row, = original["outcomes"]
    assert row["model_id"] == model and row["status"] == "archive_only"
    assert original["offline"] and not original["isolation_verified"]
    assert not row["execution"] and not row["history"] and not original["capability_passes"]
    plain = invoke("--plain", *drill, status=6)
    guidance = b"Keep this archive. For chat, save a separate GGUF"
    assert plain.count(guidance) == 1 and guidance not in raw

    def reports(parent):
        return set(parent.glob("drill-*"))

    def verify(path, size=None):
        check_name(path.name)
        assert not path.is_symlink() and path.is_dir()
        assert {f.name for f in path.iterdir()} == {"report.txt", "report.json"}
        for file in path.iterdir():
            assert file.is_file() and not file.is_symlink()
            private(file.read_bytes())
        body = (path / "report.json").read_bytes()
        text = (path / "report.txt").read_bytes()
        assert json.loads(body) == dict(vault_id=drive, report=original)
        assert text.decode("utf-8").strip() and model.encode() in text
        assert text.count(guidance) == 1 and guidance not in body
        assert size is None or size == len(body) + len(text)
        return body, text

    if native:
        from gallery_host import compile_host

        output = root / "screens"
        output.mkdir()
        compile_host(root, {})
        process = {**os.environ, **env}
        process.pop("RLQ_FIXTURE_PORT", None)
        subprocess.run([root / "preview", output, "--drill-export", vault, external],
                       env=process, timeout=90, check=True)
        for destination in (vault, external):
            path, = reports(destination)
            verify(path)
        assert not list(root.rglob(".drill-*.partial"))
        assert (source / "sentinel.bin").read_bytes() == payload
        return

    here = [*drill, "--save-report"]
    away = [*drill, "--report-to", external]
    implicit = subprocess.run([CLI, *here], env=env, stdin=subprocess.DEVNULL,
                              capture_output=True, timeout=20)
    assert implicit.returncode == 2
    for args in [here, away]:
        invoke(*args, status=10)
        for flag in ("--json", "--yes", "--permanently", "--dry-run"):
            invoke(*args, flag, status=2)
    invoke(*here, "--report-to", external, status=2)
    invoke("check", "--save-report", status=2)
    terminal([*base, *here], env, 130, answer=b"")
    terminal([*base, *away], env, 130, answer=b"0" * 64)
    assert not reports(vault) and not reports(external)

    def substitute():
        external.rename(root / "old-external")
        external.mkdir(mode=0o700)

    terminal([*base, *away], env, 4, before_confirm=substitute)
    assert not list(external.iterdir()) and not list((root / "old-external").iterdir())
    saved = {}
    for args, parent in [(here, vault), (away, external)]:
        output = terminal([*base, *args], env)
        assert b"Offline drill incomplete" in output
        path, = reports(parent)
        assert str(path).encode() in output
        saved[path] = verify(path)

    # On first encounter the alternate destination must work without
    # registering the vault, touching its writer marker or learning trust.
    def tree():
        return {p: (p.stat().st_ino, p.stat().st_mtime_ns, p.stat().st_size)
                for p in [vault, *vault.rglob("*")]}
    before = tree()
    fresh = root / "fresh-profile"
    alternate = root / "alternate"
    alternate.mkdir(mode=0o700)
    terminal([*base, *drill, "--report-to", alternate],
             dict(env, RELIQUARY_HOME=str(fresh)))
    first, = reports(alternate)
    initial = (first / "report.json").read_bytes()
    private(initial)
    inspected, = json.loads(initial)["report"]["outcomes"]
    assert inspected["model_id"] == model and inspected["status"] == "identity_unconfirmed"
    assert not fresh.exists() and tree() == before

    with subprocess.Popen([WORKER], env=env, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, text=True) as worker:
        def send(op, error=None, **fields):
            print(json.dumps(dict(op=op, **fields)), file=worker.stdin, flush=True)
            assert select.select([worker.stdout], [], [], 45)[0], op
            raw = worker.stdout.readline()
            if op != "list":
                private(raw.encode())
            reply = json.loads(raw)
            assert reply.get("error") == error, (op, error, reply.get("error"))
            if error:
                assert reply.get("result") is None
            return reply.get("result")

        def preview(parent):
            assert send("drill") == original
            fields = {} if parent == vault else dict(folder=str(parent))
            plan = send("drillexport", **fields)
            assert set(plan) == {"id", "vault_id", "bytes", "hash", "folder", "external", "report"}
            assert plan["report"] == original and plan["vault_id"] == drive
            assert plan["external"] is (parent != vault)
            assert plan["folder"] == f'drill-{plan["id"]}'
            check_name(plan["folder"])
            assert re.fullmatch("[0-9a-f]{64}", plan["hash"])
            assert plan["bytes"] > 0 and not (parent / plan["folder"]).exists()
            return plan

        def refused(plan):
            send("drillsave", "PLAN_CHANGED", hash=plan["hash"])

        try:
            assert send("list", drive=drive)["collection"]["id"] == drive
            send("drillexport", "PLAN_CHANGED")
            send("drillsave", "PLAN_CHANGED", hash="0" * 64)
            for fields in (dict(folder=str(home)), dict(folder=str(vault / "models")),
                           dict(report=original), dict(drive=drive)):
                assert send("drill") == original
                send("drillexport", "INVALID_INPUT", **fields)
            plan = preview(vault)
            send("cancel")
            refused(plan)
            plan = preview(external)
            send("drillsave", "PLAN_CHANGED", hash="0" * 64)
            refused(plan)
            plan = preview(vault)
            send("drillsave", "INVALID_INPUT", hash=plan["hash"], folder=str(external))
            refused(plan)
            assert reports(vault) | reports(external) == set(saved)

            plan = preview(external)
            moved = root / "moved"
            external.rename(moved)
            external.mkdir(mode=0o700)
            refused(plan)
            refused(plan)
            assert not list(external.iterdir()) and not (moved / plan["folder"]).exists()
            external.rmdir()
            moved.rename(external)

            plan = preview(vault)
            occupied = vault / plan["folder"]
            occupied.mkdir(mode=0o700)
            marker = occupied / "report.json"
            marker.write_bytes(b"pre-existing")
            refused(plan)
            refused(plan)
            assert list(occupied.iterdir()) == [marker] and marker.read_bytes() == b"pre-existing"

            for parent in (vault, external):
                plan = preview(parent)
                assert send("drillsave", hash=plan["hash"]) == dict(saved=True, folder=plan["folder"])
                refused(plan)
                path = parent / plan["folder"]
                saved[path] = verify(path, plan["bytes"])
            assert reports(vault) | reports(external) == set(saved) | {occupied}
            assert all(verify(path) == pair for path, pair in saved.items())
            assert not list(root.rglob(".drill-*.partial"))
        finally:
            worker.stdin.close()
            try:
                worker.wait(timeout=10)
            except subprocess.TimeoutExpired:
                worker.kill()
                raise
        assert worker.returncode == 0


if __name__ == "__main__":
    if sys.argv[1:] not in ([], ["--native"]):
        raise SystemExit("Usage: python3 -B tests/drill_export.py [--native]")
    native = "--native" in sys.argv
    with tempfile.TemporaryDirectory() as tmp:
        trial(Path(tmp).resolve(), native)
    if not native:
        print("Offline incomplete drill exports, exact consent, stale targets and replay checks passed")
