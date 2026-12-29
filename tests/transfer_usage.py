"""Read-only delegated transfer allowance in disposable offline profiles."""
import argparse
import datetime
import json
import os
from pathlib import Path
import subprocess
import tempfile

LIMIT = 50_000_000_000
FIRST = "019246fc-8dd0-7a40-8c0e-b878580cd080"
SECOND = "019246fc-8dd0-7a40-8c0e-b878580cd081"


def exercise(root, native):
    profile = root / "private-sentinel"
    ledger = profile / "usage.json"
    drive = root / "travel"
    env = dict(HOME=str(root), RELIQUARY_HOME=str(profile), RELIQUARY_OFFLINE="1", NO_COLOR="1")
    cli = "target/debug/rlq"
    alias = "target/debug/reliquary"
    worker = "target/debug/examples/gallery"

    def invoke(*args, packet=None, code=0):
        result = subprocess.run(
            args, input=json.dumps(packet) + "\n" if packet else None,
            text=True, capture_output=True, env=env, timeout=15,
        )
        assert not any(secret in result.stdout + result.stderr
                       for secret in (FIRST, SECOND, "private-sentinel", str(root)))
        assert result.returncode == code, (args, result.returncode, result.stdout, result.stderr)
        return result.stdout

    def snapshot():
        if not profile.exists():
            return None
        files = {}
        for p in profile.rglob("*"):
            # Acquiring the private accounting lock refreshes its owner record.
            if p == profile / "lock":
                continue
            s = p.stat()
            files[p] = (s.st_ino, s.st_ctime_ns, s.st_mtime_ns, s.st_mode,
                        p.read_bytes() if p.is_file() else None)
        return files

    def check(expected=None, error=None):
        before = snapshot()
        reply = json.loads(invoke(worker, packet=dict(op="transferusage")))
        if error:
            assert reply.get("error") == error and "result" not in reply, reply
        else:
            assert reply["result"] == expected, reply
        for binary in (cli, alias):
            status = {None: 0, "PLAN_CHANGED": 4, "DAMAGED": 6}[error]
            report = json.loads(invoke(binary, "usage", "--offline", "--json", code=status))
            assert report["action"] == "usage", report
            if error:
                assert not report["ok"] and report["error"]["code"] == error, report
            else:
                assert report["ok"] and report["data"] == expected, report
        assert snapshot() == before

    def write(value):
        ledger.write_text(json.dumps(value) if isinstance(value, dict) else value)
        ledger.chmod(0o600)

    def window(expected):
        before = ledger.stat(), ledger.read_bytes()
        subprocess.run(
            [root / "preview", root, "--transfer-usage", json.dumps(expected)],
            env={**os.environ, **env}, check=True, timeout=60,
        )
        old, data = before
        new = ledger.stat()
        assert (old.st_ino, old.st_ctime_ns, old.st_mtime_ns) == (
            new.st_ino, new.st_ctime_ns, new.st_mtime_ns)
        assert ledger.read_bytes() == data

    if native:
        from gallery_host import compile_host
        compile_host(root, env)
    today = datetime.datetime.now(datetime.timezone.utc).date()
    day = (today - datetime.date(1970, 1, 1)).days

    def summary(charged=0, reserved=0):
        return dict(utc_day=today.isoformat(), limit_bytes=LIMIT, charged_bytes=charged,
                    reserved_bytes=reserved, remaining_bytes=max(0, LIMIT - charged - reserved))

    check(summary())
    for arg in ({"drive": FIRST}, {"path": str(ledger)}, {"reset": True}, {"offset": "0"}):
        assert json.loads(invoke(worker, packet=dict(op="transferusage", **arg)))["error"] == "INVALID_INPUT"
    for flag in (["--yes"], ["--vault", drive], ["--dry-run"]):
        result = json.loads(invoke(cli, "usage", "--json", *flag, code=2))
        assert result["error"]["code"] == "INVALID_INPUT"
    assert not profile.exists()
    subprocess.run([cli, "--vault", drive, "vault", "create", "--yes"],
                   capture_output=True, env=env, check=True, timeout=20)
    check(summary())
    assert not ledger.exists()
    outstanding = {FIRST: 7_000_000_001, SECOND: 213}
    reserved = sum(outstanding.values())
    current = dict(day=day, spent=12_345_678_901, outstanding=outstanding)
    write(current)
    expected = summary(current["spent"], reserved)
    check(expected)
    before = snapshot()
    text = invoke(cli, "usage")
    for label in ("Daily allowance", "Charged today", "Reserved", "Remaining before approval", "UTC"):
        assert label in text, text
    assert all(str(value) in text for value in expected.values()), text
    assert snapshot() == before
    if native:
        window(expected)
    write(dict(current, day=day - 1))
    check(summary(reserved=reserved))
    write(dict(current, spent=LIMIT + 1))
    check(summary(LIMIT + 1, reserved))
    write(dict(current, day=day + 2))
    check(error="PLAN_CHANGED")
    for broken in (
        dict(current, spent=-1), dict(current, outstanding={"private-sentinel": 5}),
        dict(current, outstanding={FIRST: 0}), dict(current, spent=2**64 - 1),
        dict(current, outstanding={FIRST: 2**64 - 1, SECOND: 1}),
        dict(current, extra="private-sentinel"), '{"spent":',
    ):
        write(broken)
        check(error="DAMAGED")
    if native:
        window(None)
    write(current)
    (profile / "host.id").rename(root / "detached-host")
    check(error="DAMAGED")
    print("Transfer allowance, UTC rollover, reserved bytes, privacy and malformed ledger checks passed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--native", action="store_true", help="Also drive the native Mac window")
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve(), parser.parse_args().native)
