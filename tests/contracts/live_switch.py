"""Opt-in two-client trial using the private Ollama service and pinned weights."""
from contextlib import ExitStack
from hashlib import file_digest
import json
import os
from pathlib import Path
import socket
import subprocess
import time
from uuid import UUID

from contracts.live_ollama import BIN, RUNNER
from contracts.switch_gallery import SwitchingGallery
from contracts import runner_peak, switch_memory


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
        digest = None
        if p.is_file():
            with p.open("rb") as stream:
                digest = file_digest(stream, "sha256").digest()
        return meta.st_ino, meta.st_mode, meta.st_mtime_ns, digest
    return {p: stamp(p) for base in roots for p in base.rglob("*")}


def exercise(root, vault, models, server, own, entries, *, public=False):
    if not __debug__ or os.environ.get("RLQ_LIVE_SWITCH") != "1":
        raise RuntimeError("Requires explicit disposable switching trial")
    (a, first), (b, second) = entries
    assert a != b and first != second
    for model in (a, b):
        assert UUID(model).version == 7 and str(UUID(model)) == model
    roots = (root / "state", vault, models)
    assert all(p.resolve(strict=True).is_relative_to(root.resolve(strict=True)) for p in roots)
    binary = router_binary()
    trial = TRIAL.replace("two_loaded_models", "two_public_models") if public else TRIAL
    own(server)
    assert not children(server)
    before = snapshot(roots)
    observer = runner_peak.build(root)
    plans = [switch_memory.review(root, vault, model) for model in (a, b)]
    first_bytes, second_bytes = (plan[0] for plan in plans)
    budget = max(first_bytes, second_bytes)
    assert budget <= min(plan[1] for plan in plans)
    peaks = []
    identities = set()
    # Private full duplex pipe. The router can select only the exact next
    # operation. It never supplies prompts, addresses, paths or confirmations.
    control, child = socket.socketpair()
    with control, child, ExitStack() as observers, SwitchingGallery(root, vault, models, server, own) as gallery:
        control.settimeout(90)
        with subprocess.Popen(
            [binary, "--exact", trial, "--ignored", "--nocapture"], stdin=child, stdout=subprocess.PIPE,
            env=dict(RLQ_SWITCH_FIRST=a, RLQ_SWITCH_SECOND=b,
                     RLQ_SWITCH_FIRST_BYTES=str(first_bytes),
                     RLQ_SWITCH_SECOND_BYTES=str(second_bytes)), close_fds=True,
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
                        assert position == len(peaks)
                        model, item = entries[position]
                        needed, available, digest = switch_memory.review(root, vault, model)
                        assert budget <= available
                        assert (needed, digest) == (plans[position][0], plans[position][2])
                        own(server)
                        assert not children(server)
                        gallery.load(model, item, context=switch_memory.CONTEXT, expected_inputs=digest)
                        own(server)
                        active = runner(server)
                        initial, finish = observers.enter_context(runner_peak.observe(observer, active))
                        identity = (active, *initial[2:])
                        assert identity not in identities and runner(server) == active
                        identities.add(identity)
                        own(server)
                    elif operation == b"TURN":
                        assert runner(server) == active
                        if public:
                            from contracts.qwen_gallery import ANSWER, streamed_answer
                            text = streamed_answer(gallery)
                            assert text.strip()
                            print("City mentioned by slot", position, bool(ANSWER.search(text)), flush=True)
                            reply = json.dumps([position, text], ensure_ascii=True)
                            assert len(reply) <= 16384
                        else:
                            reply = gallery.turn()
                            assert reply == ("A", "B")[position]
                        assert runner(server) == active
                    elif operation == b"QUEUED":
                        assert runner(server) == active
                        gallery.check()
                    else:
                        assert operation == b"STOP" and runner(server) == active
                        # The held task includes preload in its lifetime high-water mark.
                        # Stop sampling after the last inventory check, before unload.
                        def record_peak():
                            own(server)
                            assert runner(server) == active and position == len(peaks)
                            final = finish()
                            assert runner(server) == active and identity == (active, *final[2:])
                            peaks.append(final[1])

                        gallery.unload(before_unload=record_peak)
                        exited(server, active)
                        observers.close()
                        active = None
                    if public:
                        print("Verified", step.decode("ascii"), flush=True)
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
    assert len(identities) == len(peaks) == 2
    for slot, (peak, plan) in enumerate(zip(peaks, plans, strict=True)):
        print("Slot", slot, "reserved bytes", plan[0], "runner peak RSS bytes", peak, flush=True)
    print("Pool budget bytes", budget, "largest runner RSS bytes", max(peaks), flush=True)
    if any(peak > plan[0] for peak, plan in zip(peaks, plans, strict=True)):
        raise RuntimeError("Runner peak exceeded its model reservation")
    print("Both clients received verified replies, with confirmed runner exits and unchanged files", flush=True)
