"""Owner-only comparison report commands, using the disposable reports.py fixture."""
import json
import os
import pty
import re
import select
import subprocess
import time


def exercise(home):
    if not __debug__ or not home.is_absolute() or home.is_symlink():
        raise ValueError("Use the disposable absolute report fixture with assertions enabled")
    cli = "target/debug/rlq"
    alias = "target/debug/reliquary"
    env = dict(HOME=str(home.parent), RELIQUARY_HOME=str(home), RELIQUARY_OFFLINE="1", NO_COLOR="1")
    saved, = (p for p in home.glob("comparison-*") if p.is_dir())
    trash = home / (".trash-" + saved.name)

    def contents(folder):
        return {file.name: (file.stat().st_ino, file.read_bytes()) for file in folder.iterdir()}

    original = contents(saved)
    size = sum(len(original[name][1]) for name in ("report.json", "report.html"))

    def private(raw, *, tty=False):
        if not tty:
            assert str(home).encode() not in raw and saved.name.encode() not in raw
        else:
            raw = raw.replace(str(home).encode(), b"")
        assert all(token not in raw.lower() for token in
                   (b"<html", b"<!doctype", b'"tasks"', b'"prompt"', b'"response"', b"sentinel"))

    def invoke(binary, *args, status=0, stdin=b""):
        p = subprocess.run([binary, "reports", *args], env=env, input=stdin,
                           capture_output=True, timeout=15)
        private(p.stdout + p.stderr)
        assert p.returncode == status, (args, p.returncode)
        return p.stdout

    def listing(binary, state):
        answer = json.loads(invoke(binary, "--json"))
        assert answer["ok"] and answer["action"] == "reports"
        page = answer["data"]
        row, = page["reports"]
        ident = row["id"]
        assert re.fullmatch("[0-9a-f]{64}", ident)
        assert page == dict(reports=[dict(id=ident, state=state, bytes=size)],
                            offset=0, next_offset=None, unavailable=0)
        plain = invoke(binary, "--plain")
        assert ident.encode() in plain and str(size).encode() in plain
        return ident

    ticket = listing(cli, "saved")
    assert listing(alias, "saved") == ticket
    assert json.loads(invoke(cli, "--offset", "16", "--json"))["data"] == dict(
        reports=[], offset=16, next_offset=None, unavailable=0)
    for args in (["--offset", "1"], ["--yes"], ["--vault", str(home)],
                 ["--permanently"], ["--dry-run"], ["locate", "A"*64],
                 ["trash", str(saved)], ["--offset", "0", "trash", ticket],
                 ["restore", ticket, "--permanently"], ["trash", ticket, "--yes"],
                 ["purge", ticket], ["purge", ticket, "--permanently", "--confirm-id", ticket]):
        invoke(cli, *args, status=2)

    def terminal(binary, action, folder, *, answer=None, status=0):
        flags = ["--permanently"] if action == "purge" else []
        phrase = f"{action.upper()} {ticket}"
        command = [binary, "reports", action, ticket, *flags]
        master, slave = pty.openpty()
        try:
            with subprocess.Popen(command, env=env, stdin=slave, stdout=slave, stderr=slave) as proc:
                try:
                    deadline = time.monotonic() + 20
                    data = b""
                    prompt = b"Type the full confirmation shown above. Enter cancels."
                    if action != "locate":
                        while prompt not in data:
                            assert time.monotonic() < deadline and proc.poll() is None, action
                            if select.select([master], [], [], 1)[0]:
                                data += os.read(master, 4096)
                        private(data, tty=True)
                        assert ("Required confirmation  " + phrase).encode() in data
                        assert re.search(rb"Report plan hash  [0-9a-f]{64}\b", data)
                        assert str(size).encode() in data
                        assert contents(folder) == original
                        # Only the recoverable transitions may be approved here.
                        if answer is None:
                            assert action in ("trash", "restore")
                            answer = phrase
                        os.write(master, (answer + "\n").encode())
                    assert proc.wait(timeout=15) == status, (action, proc.returncode)
                    while select.select([master], [], [], 0)[0]:
                        data += os.read(master, 4096)
                    private(data, tty=True)
                    expected = json.dumps(str(folder), ensure_ascii=False).encode()
                    assert b"Current location  " + expected in data
                    assert (prompt in data) == (action != "locate")
                finally:
                    if proc.poll() is None:
                        proc.kill()
        finally:
            os.close(master)
            os.close(slave)

    def untrusted(action):
        flags = ["--permanently"] if action == "purge" else []
        reply = json.loads(invoke(alias, action, ticket, *flags, "--json", status=2))
        assert reply["error"]["code"] == "INVALID_INPUT"
        invoke(cli, action, ticket, *flags, status=10, stdin=f"{action.upper()} {ticket}\n".encode())

    untrusted("locate")
    untrusted("trash")
    terminal(alias, "locate", saved)
    terminal(cli, "trash", saved, answer="", status=130)
    terminal(alias, "trash", saved, answer=ticket, status=130)
    assert not trash.exists() and contents(saved) == original
    terminal(cli, "trash", saved)
    assert not saved.exists() and contents(trash) == original
    assert listing(alias, "trashed") == ticket
    terminal(cli, "locate", trash)
    untrusted("purge")
    untrusted("restore")
    for answer in ("", f"TRASH {ticket}", f"PURGE {ticket} "):
        terminal(alias, "purge", trash, answer=answer, status=130)
        assert not saved.exists() and contents(trash) == original
    terminal(cli, "restore", trash, answer="", status=130)
    terminal(alias, "restore", trash)
    assert not trash.exists() and contents(saved) == original
    assert listing(cli, "saved") == ticket
    print("Both report commands passed private listing, location, trash, purge refusal and restoration")

    def finish():
        assert trash.is_dir() and contents(trash) == original
        terminal(cli, "purge", trash, answer=f"PURGE {ticket}")
        assert not trash.exists()
        assert not json.loads(invoke(cli, "--json"))["data"]["reports"]
    return finish
