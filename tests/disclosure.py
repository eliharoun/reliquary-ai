"""Prompt-free external helper disclosure previews in an isolated offline profile."""

import argparse
import json
import os
from pathlib import Path
import select
import subprocess
import tempfile


CLIENTS = {"codex": "0.138.0", "claude": "2.1.153"}
TOOLS = ["list_models", "list_drives", "check_fit", "plan_check", "plan_remove", "plan_set", "plan_shrink"]


def exercise(root, native):
    home = root / "profile"
    vault = root / "travel"
    other = root / "archive"
    sample = root / "private-sentinel"
    sample.mkdir()
    (sample / "weights.bin").write_bytes(b"model-sentinel")
    # Only inert markers can be found through PATH, even on a machine with
    # both clients installed. A version probe would also leave a marker.
    programs = root / "programs"
    programs.mkdir()
    marker = root / "attempt"
    for name in CLIENTS:
        command = programs / name
        command.write_text('#!/bin/sh\n: > "$HOME/attempt"\nexit 1\n')
        command.chmod(0o700)
    env = dict(HOME=str(root), PATH=str(programs), RELIQUARY_HOME=str(home), RELIQUARY_OFFLINE="1")

    def cli(path, *args):
        result = subprocess.run(
            ["target/debug/rlq", "--json", "--vault", path, *args], capture_output=True,
            env=env, check=True, timeout=20, text=True, stdin=subprocess.DEVNULL,
        )
        if args[0] == "ask":
            private(result.stdout + result.stderr)
        return json.loads(result.stdout)["data"]

    drive = cli(vault, "vault", "create", "--yes")["vault_id"]
    model = cli(vault, "add", sample, "--yes")["model_id"]

    def private(text):
        assert not any(token in text for token in (
            str(root), "private-sentinel", "model-sentinel", "prompt-sentinel", model,
        ))

    def snapshot():
        assert not marker.exists()
        return {p: (s.st_ino, s.st_size, s.st_mtime_ns, s.st_ctime_ns)
                for base in (home, vault, other) if base.exists()
                for p in [base, *base.rglob("*")] for s in [p.stat()]}

    before = snapshot()
    cases = []
    for provider, version in CLIENTS.items():
        for inventory in (False, True):
            flags = ["--allow-inventory"] if inventory else []
            view = cli(vault, "ask", "prompt-sentinel", "--with", provider, "--dry-run", *flags)
            assert view["provider"] == provider and view["client_version"] == version
            assert view["offline"] and view["external"] and view["inventory"] is inventory
            assert not view["disclosed"] and not view["execution"] and not view["qualified"]
            assert view["recipient"] is None and view["review_each_turn"] and view["max_turns"] == 6
            assert view["permitted"] == (TOOLS if inventory else [])
            cases.append(view)
    assert before == snapshot()
    if native:
        from gallery_host import compile_host
        compile_host(root, env)
        host_env = {key: os.environ[key] for key in ("TMPDIR", "LANG") if key in os.environ}
        subprocess.run([root / "preview", root, "--disclosure", json.dumps(cases)],
                       env={**host_env, **env}, check=True, timeout=60)
        assert before == snapshot()

    second = cli(other, "vault", "create", "--yes")["vault_id"]
    before = snapshot()
    with subprocess.Popen(["target/debug/examples/gallery"], env=env, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, text=True) as worker:
        def send(op, error=None, **fields):
            print(json.dumps(dict(op=op, **fields)), file=worker.stdin, flush=True)
            assert select.select([worker.stdout], [], [], 15)[0], op
            line = worker.stdout.readline()
            if op == "disclosure":
                private(line)
            reply = json.loads(line)
            assert "event" not in reply and reply.get("error") == error, (op, reply.get("error"))
            if error:
                assert reply.get("result") is None
            return reply.get("result")

        fields = dict(drive=drive, provider="codex", inventory="false")
        assert send("list", drive=drive)["collection"]["id"] == drive
        for missing in fields:
            send("disclosure", "INVALID_INPUT", **{k: v for k, v in fields.items() if k != missing})
        for change in (dict(drive=str(vault)), dict(provider="claude-code"), dict(provider="ollama"),
                       dict(inventory=True), dict(inventory="1"), dict(inventory="TRUE"),
                       dict(prompt="prompt-sentinel"), dict(recipient="example.invalid"),
                       dict(allow_log=True), dict(execution=True), dict(confirmation="yes")):
            send("disclosure", "INVALID_INPUT", **dict(fields, **change))
        for case in cases:
            args = dict(drive=drive, provider=case["provider"], inventory=str(case["inventory"]).lower())
            assert send("disclosure", **args) == dict(case, vault_id=drive)
        # A preview consumes any held review and issues no new authority.
        send("drill")
        plan = send("drillexport")
        assert send("disclosure", **fields) == dict(cases[0], vault_id=drive)
        send("drillsave", "PLAN_CHANGED", hash=plan["hash"])
        send("approve", "PLAN_USED", hash=plan["hash"])
        assert send("list", drive=second)["collection"]["id"] == second
        assert send("disclosure", **fields) == dict(cases[0], vault_id=drive)
        fields["drive"] = second
        assert send("disclosure", **fields) == dict(cases[0], vault_id=second)
        assert before == snapshot()
        other.rename(root / "disconnected")
        send("disclosure", "NOT_FOUND", **fields)
        assert not other.exists() and not marker.exists()
        worker.stdin.close()
        assert worker.wait(timeout=10) == 0
    print("Offline client disclosure previews match both CLI versions and grant no access")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--native", action="store_true", help="Drive the native Mac gallery too")
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve(), parser.parse_args().native)
