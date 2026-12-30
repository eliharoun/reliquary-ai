"""Drive private browser chat over a disposable controlling terminal."""
import json
import os
import pty
import re
import select
import subprocess
import time


def read_until(master, child, pattern):
    # This buffer contains the one-time link. Never include it in diagnostics.
    buf = bytearray()
    deadline = time.monotonic() + 45
    while len(buf) < 65536 and time.monotonic() < deadline and child.poll() is None:
        if select.select([master], [], [], .1)[0]:
            buf.extend(os.read(master, 4096))
            match = re.search(pattern, buf)
            if match:
                return match.group()
    raise RuntimeError("Private terminal did not reach the expected review")


def session(root, cmd, server, history, *, qwen=False):
    master, slave = pty.openpty()
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root / "state"), TERM="dumb")
    web = {k: os.environ[k] for k in ("PATH", "NODE_PATH", "RLQ_TEST_CHROME") if k in os.environ}
    web.update(HOME=str(root), TMPDIR=str(root), RLQ_TEST_LIVE="1", RLQ_TEST_HISTORY=str(int(history)))
    if qwen:
        assert not history and "--no-history" in cmd
        web["RLQ_TEST_QWEN"] = "1"
    try:
        with subprocess.Popen(cmd, env=env, stdin=slave, stdout=slave, stderr=slave) as host:
            try:
                read_until(master, host, rb"127[.]0[.]0[.]1:11434")
                assert server.poll() is None
                os.write(master, b"127.0.0.1:11434\n")
                link = read_until(master, host, rb"http://127[.]0[.]0[.]1:[0-9]+/#[a-f0-9]{64}")
                with subprocess.Popen(["node", "tests/browser.cjs"], env=web,
                                      stdin=subprocess.PIPE) as browser:
                    try:
                        browser.stdin.write(link)
                        browser.stdin.close()
                        if history:
                            read_until(master, host, rb"Save the completed conversation in private local history")
                            assert not (root / "state/chat-history").exists()
                            os.write(master, b"y\n")
                        assert browser.wait(timeout=90) == 0
                    finally:
                        if browser.poll() is None:
                            browser.kill()
                assert host.wait(timeout=10) == 0 and server.poll() is None
                return host.pid
            finally:
                if host.poll() is None:
                    host.kill()
    finally:
        os.close(master)
        os.close(slave)


def exercise(root, vault, models, item, server, own, snapshot, model):
    state = root / "state"
    history = state / "chat-history"
    cmd = ["target/debug/rlq", "--vault", vault, "run", "sample", "--engine", "ollama",
           "--provider-folder", models, "--provider-item", item, "--context", "512", "--browser"]
    before = snapshot()
    own(server)
    quick = ["target/debug/rlq", "--vault", vault, "run", model, "--engine", "ollama",
             "--provider-folder", models, "--find-copy", "--context", "512", "--browser", "--no-history"]
    session(root, quick, server, False)
    assert snapshot() == before and not history.exists()
    own(server)
    writer = session(root, cmd, server, True)
    saved, = history.glob("*.json")
    assert json.loads(saved.read_bytes()) == dict(version=1, turns=[["sample", "A"], ["second", "A"]])
    assert not (saved.stat().st_mode & 0o077)
    after = snapshot()
    # Publishing history refreshes only the existing profile writer record.
    lock = state / "lock"
    assert before[lock][::2] == after[lock][::2]
    record = json.loads(lock.read_bytes())
    assert set(record) == {"pid", "host", "instance", "started_at"} and record["pid"] == writer
    assert all(after.get(p) == stamp for p, stamp in before.items() if p != lock)
    assert after.keys() - before.keys() == {history, saved, state / (saved.stem.removeprefix("chat-") + ".receipt")}
    print("Live Chrome chat, history override, approved transcript, reset and closure passed", flush=True)
