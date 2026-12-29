"""Opt-in two-client trial using the private Ollama service and generated weights."""
from hashlib import sha256
import json
import os
from pathlib import Path
import socket
import subprocess
import time
from uuid import UUID

from contracts.live_ollama import BIN, RUNNER
from contracts.switch_gallery import SwitchingGallery


TRIAL = "gateway::http::scheduled::tests::live::two_loaded_models"
STEPS = (b"START 0", b"TURN 0", b"QUEUED 1", b"STOP 0", b"START 1", b"TURN 1", b"STOP 1")


def router_binary():
    build = subprocess.run(
        ["cargo", "test", "--offline", "--locked", "-p", "rlq-engine", "--features",
         "gateway-http", "--lib", "--no-run", "--message-format=json"],
        stdout=subprocess.PIPE, check=True, timeout=300)
    binary, = [row["executable"] for row in map(json.loads, build.stdout.splitlines())
               if row.get("executable") and row["target"]["name"] == "rlq_engine"]
    return binary


def children(server):
    # Only observe this trial's own process family. An empty /api/ps response
    # alone cannot authorize reuse of a slot while the runner is still alive.
    assert server.poll() is None and os.getpgid(server.pid) == server.pid
    result = subprocess.run(["/usr/bin/pgrep", "-P", str(server.pid)], capture_output=True,
                            timeout=5, text=True)
    if result.returncode == 1 and not result.stdout and not result.stderr:
        return []
    result.check_returncode()
    return [int(pid) for pid in result.stdout.splitlines()]


def runner(server):
    pid, = children(server)
    assert os.getpgid(pid) == server.pid
    executable = subprocess.check_output(
        ["/bin/ps", "-p", str(pid), "-o", "comm="], text=True, timeout=5).strip()
    assert executable in (BIN, RUNNER), "Unexpected runner image"
    return pid


def exited(server, pid):
    deadline = time.monotonic() + 12
    while time.monotonic() < deadline:
        if not children(server):
            try:
                os.getpgid(pid)
            except ProcessLookupError:
                return
        time.sleep(.05)
    raise TimeoutError("Unloaded runner did not exit")


def snapshot(roots):
    def stamp(p):
        meta = p.lstat()
        assert not p.is_symlink()
        digest = sha256(p.read_bytes()).digest() if p.is_file() else None
        return meta.st_ino, meta.st_mode, meta.st_mtime_ns, digest
    return {p: stamp(p) for base in roots for p in base.rglob("*")}


def exercise(root, vault, models, server, own, entries):
    if not __debug__ or os.environ.get("RLQ_LIVE_SWITCH") != "1":
        raise RuntimeError("Requires explicit disposable switching trial")
    (a, first), (b, second) = entries
    assert a != b and first != second
    for model in (a, b):
        assert UUID(model).version == 7 and str(UUID(model)) == model
    roots = (root / "state", vault, models)
    assert all(p.resolve(strict=True).is_relative_to(root.resolve(strict=True)) for p in roots)
    binary = router_binary()
    own(server)
    assert not children(server)
    before = snapshot(roots)
    # Private full duplex pipe. The router can select only the exact next
    # operation. It never supplies prompts, addresses, paths or confirmations.
    control, child = socket.socketpair()
    with control, child, SwitchingGallery(root, vault, models, server, own) as gallery:
        control.settimeout(90)
        with subprocess.Popen(
            [binary, "--exact", TRIAL, "--ignored", "--nocapture"], stdin=child, stdout=subprocess.PIPE,
            env=dict(RLQ_SWITCH_FIRST=a, RLQ_SWITCH_SECOND=b), close_fds=True,
        ) as router:
            child.close()
            try:
                active = None
                for step in STEPS:
                    packet = bytearray()
                    while len(packet) <= len(step):
                        part = control.recv(len(step) + 1 - len(packet))
                        assert part, step
                        packet.extend(part)
                    assert packet == step + b"\n", step
                    own(server)
                    operation, index = step.split()
                    position = int(index)
                    reply = "OK"
                    if operation == b"START":
                        assert active is None and not children(server)
                        gallery.load(*entries[position])
                        active = runner(server)
                    elif operation == b"TURN":
                        assert runner(server) == active
                        reply = gallery.turn()
                        assert reply == ("A", "B")[position] and runner(server) == active
                    elif operation == b"QUEUED":
                        assert runner(server) == active
                        gallery.check()
                    else:
                        assert operation == b"STOP" and runner(server) == active
                        gallery.unload()
                        exited(server, active)
                        active = None
                    control.sendall(reply.encode("ascii") + b"\n")
                assert not control.recv(1)
                output, _ = router.communicate(timeout=15)
                assert router.returncode == 0 and b"1 passed" in output
            finally:
                if router.poll() is None:
                    router.kill()
                    router.wait(timeout=5)
    own(server)
    assert not children(server) and snapshot(roots) == before
    print("Two live models returned A then B, with a queued client, confirmed runner exits and unchanged vault", flush=True)
