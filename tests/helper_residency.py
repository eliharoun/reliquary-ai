"""Apple silicon preflight only. No scores, signatures or qualification."""
from hashlib import sha256
from http.client import HTTPConnection
import json
import os
from uuid import uuid4
import subprocess
import time

from contracts.live_ollama import RUNNER, RUNNER_HASH, fingerprint, import_copy, isolated_server, own
from contracts.trial_watch import checked_run, watch
from contracts.runner_peak import build, observe
from contracts.switch_gallery import LIMIT, SwitchingGallery, identifier
from gallery_helper_live import DIGEST, WEIGHTS


def check_cpu_options(args):
    assert not any(arg.split("=", 1)[0] in ("-cram", "--cache-ram") for arg in args)
    assert args.count("-ngl") == 1 and args[args.index("-ngl") + 1:][:1] == ["0"]


def runner(server, weight):
    own(server)
    pid, = subprocess.check_output(["/usr/bin/pgrep", "-P", str(server.pid)], timeout=5).split()
    pid = int(pid)
    attrs = subprocess.check_output(
        ["/bin/ps", "-p", str(pid), "-o", "pid=,ppid=,pgid=,rss=,comm="], timeout=5, text=True)
    child, parent, group, rss, command = attrs.strip().split(None, 4)
    assert (int(child), int(parent), int(group)) == (pid, server.pid, server.pid)
    assert command == RUNNER and int(rss) > 0
    args = subprocess.check_output(
        ["/bin/ps", "-ww", "-p", str(pid), "-o", "command="], timeout=5, text=True).split()
    check_cpu_options(args)
    mapped = subprocess.check_output(
        ["/usr/sbin/lsof", "-a", "-p", str(pid), "-d", "txt", "-Fn"], timeout=5, text=True).splitlines()
    assert "n" + RUNNER in mapped and "n" + str(weight) in mapped
    return pid, int(rss)


def load(server, tag, active):
    own(server)
    body = dict(model=tag, stream=False, keep_alive="5m" if active else 0)
    if active:
        body["options"] = dict(num_ctx=4096, num_gpu=0, use_mmap=True)
    connection = HTTPConnection("127.0.0.1", 11434, timeout=120)
    try:
        connection.request("POST", "/api/generate", json.dumps(body), {"Content-Type": "application/json"})
        reply = connection.getresponse()
        assert reply.status == 200
        raw = reply.read(LIMIT + 1)
        assert 0 < len(raw) <= LIMIT
        record = json.loads(raw)
        assert "error" not in record and record["model"] == tag and record["done"] is True
        assert record["done_reason"] == ("load" if active else "unload")
    finally:
        connection.close()
    own(server)


def test_binary():
    # Run the harness directly so its timeout always reaps the process that
    # owns the dialogue. Finish compilation before loading the private model.
    messages = subprocess.check_output(
        ["cargo", "test", "--offline", "--locked", "-p", "rlq-actions", "--features", "https",
         "--lib", "--no-run", "--message-format=json"], text=True, timeout=600)
    binary, = [m["executable"] for m in map(json.loads, messages.splitlines())
               if m["reason"] == "compiler-artifact" and m["target"]["name"] == "rlq_actions"
               and m["profile"]["test"] and m.get("executable")]
    return binary


def exercise(root, model, *, rehearsal=False, review_replies=False, weight_digest=DIGEST, pairs=False, pair_review=False):
    if pair_review:
        if not pairs:
            raise ValueError("Review requires paired probes")
        from contracts.cpu_rehearsal import require_terminal
        require_terminal()
    if pairs and (rehearsal or review_replies):
        raise ValueError("Paired probes run separately from the frozen suite")
    if review_replies:
        from contracts.cpu_rehearsal import require_terminal, review, terminal_decision, terminal_assessment
        require_terminal()
        assert rehearsal
    if not __debug__ or root.resolve(strict=True) != root or root.stat().st_mode & 0o077:
        raise RuntimeError("A private disposable trial root and assertions are required")
    vault = root / "vault"
    filename, size = WEIGHTS[weight_digest]
    source, = vault.glob("models/*/*/files/" + filename)
    pin = (weight_digest, size)
    assert fingerprint(source) == pin
    harness = test_binary()
    grants = {}
    if rehearsal:
        from cpu_fixtures import prepare
        grants = prepare(root)
    observer = build(root)
    with isolated_server(root / f"cpu-provider-{uuid4()}", cpu_trial=True) as (models, server):
        item = import_copy(root, vault, models, model, source, server, by_id=True)
        op = identifier(item.split("/")[-2])
        assert item == f"manifests/registry.ollama.ai/reliquary/{op}/latest"
        tag = f"reliquary/{op}:latest"
        digest = sha256((models / item).read_bytes()).hexdigest()
        gallery = SwitchingGallery(root, vault, models, server, own)

        def snapshot():
            return {p: (s.st_ino, s.st_size, s.st_mtime_ns, s.st_mode)
                    for base in (vault, gallery.state, models, root / "scenario") for p in base.rglob("*") for s in [p.lstat()]}

        roots = [vault, gallery.state, models]
        if rehearsal:
            roots.append(root / "scenario")
        weight = models / "blobs" / ("sha256-" + weight_digest)
        with watch(roots, mapped=weight) as verify_files:
            before = snapshot()
            seen = set()
            for trial in range(1, 2 if rehearsal or pairs else 4):
                assert gallery._inventory("/api/ps") == []
                verify_files()
                load(server, tag, True)
                try:
                    row, = gallery._inventory("/api/ps")
                    assert row["name"] == row["model"] == tag and row["digest"] == digest
                    assert row["context_length"] == 4096 and type(row["size_vram"]) is int and row["size_vram"] == 0
                    verify_files()
                    pid, initial = runner(server, weight)
                    print("Sole pinned manifest loaded at 4096 tokens with zero reported VRAM", flush=True)
                    env = dict(os.environ, RLQ_RESIDENCY_HOME=str(root), RLQ_RESIDENCY_PID=str(server.pid),
                               RLQ_RESIDENCY_RUNNER=str(pid), RLQ_RESIDENCY_WEIGHT=str(weight),
                               RLQ_RESIDENCY_TAG=tag, RLQ_RESIDENCY_DIGEST=digest)
                    env.pop("RLQ_CPU_REHEARSAL", None)
                    env.pop("RLQ_CPU_PAIRS", None)
                    env.pop("RLQ_CPU_PAIR_REVIEW", None)
                    if pair_review:
                        env["RLQ_CPU_PAIR_REVIEW"] = "1"
                    if pairs:
                        env.update(RLQ_CPU_PAIRS="1", RELIQUARY_OFFLINE="1", RELIQUARY_LANGUAGE="en")
                    if rehearsal:
                        env.update(grants, RLQ_CPU_REHEARSAL="1", RELIQUARY_OFFLINE="1", RELIQUARY_LANGUAGE="en")
                    with observe(observer, pid) as (before_task, finish):
                        assert runner(server, weight)[0] == pid
                        identity = sha256(f"{RUNNER_HASH}:{pid}:{before_task[2]}:{before_task[3]}".encode()).digest()
                        assert identity not in seen
                        seen.add(identity)
                        result = checked_run(
                            [harness, "brain::evaluation::provider::live_cpu_preflight", "--exact", "--ignored"],
                            env=env, verify=verify_files, timeout=3600 if rehearsal else (1200 if pairs else 240))
                        if result.returncode or "1 passed" not in result.stdout:
                            raise RuntimeError("CPU preflight failed. Check service identity, mapped weights and case outcome.")
                        current, final = runner(server, weight)
                        assert pid == current and snapshot() == before
                        _, peak, _, _ = finish()
                        assert runner(server, weight)[0] == pid
                    if rehearsal and not review_replies:
                        from contracts.cpu_rehearsal import diagnostics_with_rejections, incompatible_prose
                        exchanges, matched, expected, shapes, reasons, misses = diagnostics_with_rejections(
                            root / "rehearsal", tag)
                        print(f"{matched} of {expected} expected actions matched exactly. No semantic verdict.")
                        print(f"100 unscored cases, {exchanges} provider exchanges.")
                        print("Host rejection counts by category", json.dumps(reasons, sort_keys=True))
                        print("Structurally incompatible prose cases", json.dumps(incompatible_prose(shapes), sort_keys=True))
                        print("Misses by expected action", json.dumps(misses, sort_keys=True))
                        for label, group in (("Vague", "vague"), ("Out of scope", "out_of_scope")):
                            counts = shapes[group]
                            print(f"{label} reply shapes, no semantic judgment. Single-turn without inspection: "
                                  f"{counts['question']} questions, {counts['answer']} answers. "
                                  f"After one rejection and no inspection: {counts['retry_question']} questions, "
                                  f"{counts['retry_answer']} answers. Successful replies after inspection: "
                                  f"{counts['inspected']} inspected first, {counts['retry_inspected']} rejected first. "
                                  f"Failed: {counts['failed']} without inspection, "
                                  f"{counts['failed_inspected']} with inspection.")
                    elif pairs:
                        from contracts.ask_pairs import summarize
                        from contracts.ask_pairs import read_summary
                        summary = read_summary(root)
                        print(summarize(summary))
                    elif not rehearsal:
                        print("One inventory inspection through CPU adapter.")
                    print(f"Runner RSS before/after {initial}/{final} KiB.")
                finally:
                    load(server, tag, False)
                deadline = time.monotonic() + 15
                while True:
                    own(server)
                    children = subprocess.run(["/usr/bin/pgrep", "-P", str(server.pid)], capture_output=True, timeout=5)
                    assert children.returncode in (0, 1) and not children.stderr
                    if not gallery._inventory("/api/ps") and children.returncode == 1:
                        try:
                            os.kill(pid, 0)
                        except ProcessLookupError:
                            break
                    assert time.monotonic() < deadline
                    time.sleep(.1)
                own(server)
                assert snapshot() == before and fingerprint(models / "blobs" / ("sha256-" + weight_digest)) == pin
                verify_files()
                print(f"Trial {trial} runner lifetime peak {peak} bytes including preload ({before_task[1]} before case).", flush=True)
    assert fingerprint(source) == pin
    print("Unloaded. Files unchanged. No CPU qualification.")
    if review_replies:
        require_terminal()
        counts = review(root / "rehearsal", tag, terminal_decision, terminal_assessment)
        print("Independent review, unscored.", counts)
    if pair_review:
        from contracts.ask_pairs import display
        display(root, summary)
