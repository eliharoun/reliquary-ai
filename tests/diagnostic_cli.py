"""Disposable offline CLI trials. The application has no qualified runtime."""
import json
import os
from pathlib import Path
import pty
import shutil
import subprocess
import tempfile

from drill_export import terminal
from provider_review import gguf
from runtime_inventory import KEY


def exercise(root, binary):
    vault = root / "vault"
    profile = root / "profile"
    env = dict(HOME=str(root), RELIQUARY_HOME=str(profile), NO_COLOR="1")

    def snapshot():
        return {p: (p.lstat().st_ino, p.lstat().st_mtime_ns) for p in root.rglob("*")}

    def call(*args, status=0, offline=True, path=vault, setup=False):
        command = [binary, "--json"]
        if offline:
            command.append("--offline")
        if path is not None:
            command.extend(["--vault", path])
        before = snapshot()
        result = subprocess.run([*command, *args], env=env, input=b"", capture_output=True, timeout=30)
        assert result.returncode == status, (args[:3], result.returncode, result.stdout[:200])
        reply = json.loads(result.stdout)
        assert reply["ok"] == (status == 0) and reply["schema"] == 1
        if not setup:
            assert KEY.encode() not in result.stdout + result.stderr
            assert not result.stderr and snapshot() == before
        return reply

    source = root / "fixture"
    source.mkdir()
    (source / "model.gguf").write_bytes(gguf())
    call("vault", "create", "--yes", setup=True)
    model = call("add", source, "--source", "folder-chat", "--yes", setup=True)["data"]["model_id"]
    ordinary = call("run", model, "--dry-run")
    assert ordinary["action"] == "run" and not ordinary["data"]["execution"]
    fields = ["--diagnostic", "--engine-version", "v1.10.0", "--verify-key", KEY, "--context", "512"]
    run = ["run", model, *fields]
    for flags in (["--yes"], ["--permanently"], ["--browser"], ["--engine", "ollama"],
                  ["--provider-folder", source], ["--connected-drive"], ["--check-loaded"]):
        call(*run, *flags, status=2)
    call("--apply-plan", "-", "--yes", *run, status=2)
    call(*run, "--dry-run", offline=False, status=2)
    call(*run, "--dry-run", path=None, status=2)
    clone = root / "clone"
    shutil.copytree(vault, clone)
    call(*run, "--dry-run", path=clone, status=3)
    call("run", "fixture", *fields, "--dry-run", status=2)
    for tokens in ["0", "4294967296"]:
        call(*run[:-1], tokens, "--dry-run", status=2)
    for index in (1, 3, 5):
        call("run", model, *fields[:index], *fields[index + 2:], "--dry-run", status=2)
    call(*run, status=10)
    blocked = call(*run, "--dry-run", status=10)
    assert blocked["action"] == "diagnostic.chat-v1"
    assert "plan" not in blocked["error"]
    chat = ["run", model, "--chat", *fields[1:]]
    browser = [*chat, "--browser", "--no-history"]
    for request in [chat, browser]:
        refused = call(*request, status=10)
        assert refused["action"] == "run.chat" and "plan" not in refused["error"]
        piped = subprocess.run(
            [binary, "--plain", "--offline", "--vault", vault, *request], env=env,
            input=b"yes\nprivate-prompt\n", capture_output=True, timeout=10,
        )
        assert piped.returncode == 10
        assert all(token not in piped.stdout + piped.stderr for token in [KEY.encode(), b"private-prompt"])
        call(*request, offline=False, status=2)
        call(*request, path=None, status=2)
        call("--apply-plan", "-", "--yes", *request, status=2)
        for flags in [["--yes"], ["--dry-run"], ["--permanently"], ["--engine", "ollama"],
                      ["--diagnostic"], ["--provider-folder", source], ["--connected-drive"]]:
            call(*request, *flags, status=2)
    turns = []
    for client in ("codex", "claude-code"):
        preview = ["serve", model, "--for", client]
        assert call(*preview, "--dry-run")["data"]["routing"]["execution"] is False
        turn = [*preview, *fields[1:]]
        pair = [*turn, "--compare", "01940000-0000-7000-8000-000000000001"]
        turns.extend([turn, pair])
        call(*turn, "--compare", model, "--dry-run", status=2)
        call(*pair, "--yes", status=2)
        comparison = call(*pair, "--dry-run", status=10)
        assert comparison["action"] == "serve.pair-v1" and "plan" not in comparison["error"]
        for extra in (["--yes"], ["--permanently"], ["--port", "0"], ["--apply-plan", "-"]):
            call(*turn, *extra, status=2)
        call(*turn, "--dry-run", offline=False, status=2)
        call(*turn, "--dry-run", path=clone, status=3)
        call(*turn, status=10)
        unavailable = call(*turn, "--dry-run", status=10)
        assert unavailable["action"] == "serve.text-v1"
        assert "plan" not in unavailable["error"]
    before = snapshot()
    # Terminal presence cannot turn an ineligible selection into a review.
    # Each invocation gets a fresh terminal. Accumulated error text on an
    # unread pseudo-terminal can otherwise block later writers on macOS.
    drill = ["check", "--drill", "--test-chat", "--verify-key", KEY]
    call(*drill, status=2)
    for destination in (["--save-report"], ["--report-to", root]):
        call(*drill, *destination, status=2)
        piped = subprocess.run(
            [binary, "--plain", "--vault", vault, *drill, *destination], env=env,
            input=b"yes\n", capture_output=True, timeout=10,
        )
        assert piped.returncode == 10 and snapshot() == before
    for request in [drill, run, chat, browser, *turns]:
        master, slave = pty.openpty()
        try:
            result = subprocess.run(
                [binary, "--plain", "--offline", "--vault", vault, *request],
                env=env, stdin=slave, stdout=slave, stderr=slave, timeout=30,
            )
            assert result.returncode == (6 if request == drill else 10), (request[0], result.returncode)
        finally:
            os.close(master)
            os.close(slave)
    for switch in ["--runtime-diagnostic-worker", "--runtime-chat-worker"]:
        worker = subprocess.run([binary, switch], env=env,
                                stdin=subprocess.DEVNULL, capture_output=True, timeout=10)
        assert worker.returncode > 0 and not worker.stdout
    assert snapshot() == before

    # No approved runtime. The incomplete result still needs a fresh export decision.
    reports = root / "reports"
    reports.mkdir(mode=0o700)
    command = [binary, "--plain", "--vault", vault, *drill]
    before = snapshot()
    cancelled = terminal([*command, "--save-report"], env, 130, answer=b"")
    assert model.encode() in cancelled.split(b"Report plan hash")[0] and snapshot() == before
    output = terminal([*command, "--report-to", reports], env)
    assert model.encode() in output.split(b"Report plan hash")[0]
    assert KEY.encode() not in output and b"Type the full plan hash" not in output
    (folder,) = reports.glob("drill-*")
    report = json.loads((folder / "report.json").read_bytes())["report"]
    (row,) = report["outcomes"]
    assert row["model_id"] == model and not row["execution"] and not row.get("measurement")
    assert model in (folder / "report.txt").read_text()
    assert not list(vault.glob("drill-*"))


if __name__ == "__main__":
    for alias in ("rlq", "reliquary"):
        with tempfile.TemporaryDirectory() as tmp:
            exercise(Path(tmp).resolve(), Path("target/debug", alias).resolve())
    print("Both aliases refused unauthorised diagnostic and client execution and preserved offline previews")
