"""Mac CLI residency contract with a synthetic listener and inert GGUF. No inference."""
import json
import os
from pathlib import Path
import pty
import select
import signal
import subprocess
import tempfile
import termios
import time

from gallery_memory import ADDRESS, memory_server
from gallery_loaded import write_loaded_ollama
from local_chat import weights


def terminal(root, vault, store, model, item, row, action, before_approval, *,
             answer=None, status=0, changed=True, timeout=45, interrupt=None, find_copy=False):
    """Approve a single reviewed terminal request. Never log or return the transcript."""
    if not __debug__ or action not in ("load", "unload"):
        raise RuntimeError("Expected an explicit memory action and enabled assertions")
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root / "state"), TERM="dumb", NO_COLOR="1")
    cli = ["target/debug/rlq", "--vault", vault]
    context = str(row["context_length"])
    selection = ["--find-copy"] if find_copy else ["--provider-item", item]
    args = [model, "--provider-folder", store, *selection, "--context", context]
    expected = f"{action.upper()} {ADDRESS}"
    master, slave = pty.openpty()
    try:
        mode = termios.tcgetattr(slave)
        mode[3] &= ~(termios.ECHO | termios.ECHONL)
        termios.tcsetattr(slave, termios.TCSANOW, mode)
        with subprocess.Popen([*cli, "ollama-memory", action, *args], env=env,
                              stdin=slave, stdout=slave, stderr=slave) as child:
            try:
                deadline = time.monotonic() + timeout
                output = bytearray()
                approved = False
                while time.monotonic() < deadline:
                    if not select.select([master], [], [], .1)[0]:
                        if child.poll() is not None:
                            break
                        continue
                    chunk = os.read(master, 4096)
                    assert chunk and len(output) + len(chunk) <= 65536
                    output.extend(chunk)
                    if not approved and b"Type the exact line above or press Enter to cancel." in output:
                        for value in (expected, model, row["name"], row["digest"], context):
                            assert value.encode() in output
                        before_approval()
                        line = ((expected if answer is None else answer) + "\n").encode()
                        assert os.write(master, line) == len(line)
                        approved = True
                        if interrupt is not None:
                            assert interrupt.wait(timeout=12)
                            child.send_signal(signal.SIGINT)
                assert approved and child.poll() is not None
                assert child.returncode != 0 if status is None else child.returncode == status, (
                    action, child.returncode)
            finally:
                if child.poll() is None:
                    child.kill()
                    child.wait(timeout=5)
    finally:
        os.close(master)
        os.close(slave)
    assert b"hidden-sentinel" not in output and str(root).encode() not in output
    if status == 0:
        message = f"Ollama {action}ed the model." if changed else f"The model was already {action}ed."
        assert message.encode() in output


def exercise(root):
    vault, state, store = root / "vault", root / "state", root / "private-store"
    env = dict(HOME=str(root), RELIQUARY_HOME=str(state), TERM="dumb", NO_COLOR="1")
    cli = ["target/debug/rlq", "--vault", vault]

    def offline(*args):
        result = subprocess.run([*cli, "--offline", "--json", *args], env=env,
                                stdin=subprocess.DEVNULL, check=True, capture_output=True, timeout=45)
        return json.loads(result.stdout)["data"]

    offline("vault", "create", "--yes")
    source = root / "sample"
    source.mkdir()
    data = weights()
    (source / "model.gguf").write_bytes(data)
    model = offline("add", source, "--source", "folder-chat", "--yes")["model_id"]
    store.mkdir(mode=0o700)
    # The tag names the import operation, never the vault model.
    operation = "0193a000-1111-7000-8000-1111ccdd1234"
    row = write_loaded_ollama(store, operation, data, 512)
    item = f"manifests/registry.ollama.ai/reliquary/{operation}/latest"
    args = [model, "--provider-folder", store, "--provider-item", item, "--context", "512"]

    def snapshot():
        return {p: (s.st_ino, s.st_size, s.st_mode, s.st_mtime_ns)
                for p in root.rglob("*") for s in [p.lstat()]}

    # If the production port is occupied, abort before any online command.
    with memory_server(row) as server:
        before = snapshot()
        for action in ("load", "unload"):
            preview = offline("ollama-memory", action, *args, "--dry-run")
            assert preview["model_id"] == model and preview["inputs"]["context"] == 512
            assert preview["provider"]["weight_match"] and not preview["execution"] and not preview["history"]
            assert str(root) not in json.dumps(preview)
            for flags, selector, status in [([], model, 10), (["--json"], model, 10),
                                            (["--offline"], model, 5), (["--yes"], model, 2),
                                            (["--permanently"], model, 2), ([], "sample", 2),
                                            (["--apply-plan", root / "absent"], model, 2)]:
                result = subprocess.run([*cli, *flags, "ollama-memory", action, selector, *args[1:]], env=env,
                                        input=f"{action.upper()} {ADDRESS}\n".encode(),
                                        capture_output=True, timeout=30)
                assert result.returncode == status, (flags, result.returncode)
        assert not server.calls and snapshot() == before

        def session(action, *, answer=None, status=0, change=None, posts=0, find_copy=False):
            count, sent = len(server.calls), len(server.posts)

            def before_approval():
                assert len(server.calls) == count
                if change:
                    change()

            terminal(root, vault, store, model, item, row, action, before_approval,
                     answer=answer, status=status, changed=bool(posts), find_copy=find_copy)
            assert len(server.posts) == sent + posts
            if status == 0:
                assert server.loaded == (action == "load")

        for wrong in ("", ADDRESS, "UNLOAD " + ADDRESS, "LOAD " + ADDRESS + " "):
            session("load", answer=wrong, status=130)
        session("load", answer=ADDRESS, status=130, find_copy=True)
        assert not server.calls
        session("load", posts=1, find_copy=True)
        session("load")
        session("unload", answer="LOAD " + ADDRESS, status=130)
        for server.mode in ("context", "changed-tag", "remote"):
            session("unload", status=None)
            assert server.loaded
        server.mode = "delayed-unload"
        session("unload", posts=1, find_copy=True)
        assert server.lingering == 0
        server.mode = "valid"
        session("unload")
        server.mode = "wrong-model"
        session("load", status=None, posts=1)
        assert server.loaded  # An uncertain acknowledgement must never trigger a replay.
        server.mode = "valid"
        session("unload", posts=1)
        server.mode = "stalled"
        sent = len(server.posts)
        try:
            terminal(root, vault, store, model, item, row, "load", lambda: None,
                     status=130, interrupt=server.received)
        finally:
            server.resume.set()
        assert server.loaded and len(server.posts) == sent + 1
        server.mode = "valid"
        session("unload", posts=1)
        assert snapshot() == before and not (state / "chat-history").exists()

        # Replacing reviewed evidence with identical bytes still invalidates consent.
        manifest = store / item
        replacement = root / "replacement"
        replacement.write_bytes(manifest.read_bytes())
        count = len(server.calls)
        session("load", change=lambda: replacement.replace(manifest), status=None)
        assert len(server.calls) == count and not server.loaded


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Assertions are required")
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve())
    print("CLI Ollama memory review, cancellation, load, unload and stale evidence passed")
