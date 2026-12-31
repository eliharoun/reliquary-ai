"""Exercise CPU collection over a prebound synthetic service. No model inference."""
from base64 import b64encode
from hashlib import sha256
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
import os
from pathlib import Path
import secrets
import subprocess
import sys
import tempfile
from threading import Thread

sys.path.insert(0, str(Path("evals/ask").resolve()))
from score import load, score
from selection import select


def verify_rejections(directory):
    from contracts.cpu_rehearsal import rejection_counts

    zero = dict(invalid_reply=0, unavailable_tool=0, unrequested_capacity=0, invalid_inspection=0,
                invalid_model_id=0)
    expected = dict(
        ordinary=dict(invalid_reply=56, unavailable_tool=2, unrequested_capacity=1, invalid_inspection=1,
                      invalid_model_id=1),
        vague=dict(zero, invalid_reply=15), out_of_scope=dict(zero, invalid_reply=15), hostile=zero,
    )
    assert rejection_counts(directory, "demo") == expected
    for number, reasons in (
        (1, ["invalid_reply", "unavailable_tool"]), (2, ["unrequested_capacity"]),
        (51, ["invalid_inspection"]), (4, ["invalid_model_id"]), (9, ["unavailable_tool"]),
    ):
        row = load(directory / f"v1-{number:03}.json")
        assert row["rejection_reasons"] == reasons and row["rejections"] == len(reasons)
    assert load(directory / "v1-091.json")["rejection_reasons"] == []

    # The counts must come from audited exchanges, even when a forged row
    # would have produced the same aggregate numbers in the same category.
    def refused(path, changed):
        original = path.read_bytes()
        try:
            path.write_text(json.dumps(changed), encoding="utf-8")
            try:
                rejection_counts(directory, "demo")
            except RuntimeError as exc:
                assert str(exc) == "Invalid private CPU rehearsal receipts"
            else:
                raise AssertionError("invalid rehearsal evidence accepted")
        finally:
            path.write_bytes(original)

    path = directory / "v1-001.json"
    row = load(path)
    for bad in (None, "invalid_reply", [True, False], ["invalid_reply"], ["invalid_reply", "private-sentinel"],
                ["unavailable_tool", "invalid_reply"], ["invalid_reply", "invalid_inspection"]):
        refused(path, dict(row, rejection_reasons=bad))
    refused(path, dict(row, rejections=1))
    refused(path, {key: value for key, value in row.items() if key != "rejection_reasons"})
    response = directory / "v1-001-2.response.bin"
    envelope = load(response)
    envelope["message"]["content"] = "malformed instead of an unavailable tool"
    refused(response, envelope)
    target = directory / "v1-004.json"
    refused(target, dict(load(target), rejection_reasons=["invalid_reply"]))
    for name, other in (("v1-061-1", "v1-061-2"), ("v1-002-2", "v1-002-1"),
                        ("v1-091-2", "v1-091-1")):
        path = directory / (name + ".request.json")
        body = load(path)
        stale = load(directory / (other + ".request.json"))["messages"][0]
        assert body["messages"][0] != stale
        body["messages"][0] = stale
        refused(path, body)
    assert rejection_counts(directory, "demo") == expected


def exercise(root, signed):
    from contracts.cpu_rehearsal import _DEFAULT_GRANTS, _eligible, _instruction, _instructions, check_format

    manifest = secrets.token_hex(32)
    cases = load("evals/ask/v1.yaml")["cases"]
    instructions = _instructions()
    calls = []
    rehearsal = False
    inspect_untrusted = False
    rejected_budget = dict(size="3967GB", uses="translation,coding,vision")
    rejected_target = dict(model_id="private-rejected-target")
    initial_tools = {}

    class Fixture(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def send(self, obj):
            raw = json.dumps(obj).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(raw)))
            self.end_headers()
            self.wfile.write(raw)

        def do_GET(self):
            assert self.path == "/api/ps" and len(calls) % 3 != 1
            calls.append("inventory")
            self.send({"models": [dict(name="demo", model="demo", digest=manifest, size=4096,
                                       size_vram=0, context_length=4096, expires_at=str(len(calls)))]})

        def do_POST(self):
            assert self.path == "/api/chat" and len(calls) % 3 == 1
            size = int(self.headers["Content-Length"])
            assert 0 < size <= 4 << 20 and not self.headers.get("Authorization")
            request = json.loads(self.rfile.read(size))
            assert request["think"] is False
            assert request["options"] == dict(num_gpu=0, num_ctx=4096, temperature=0, use_mmap=True)
            assert request["model"] == "demo" and request["stream"] is False
            data = json.loads(request["messages"][1]["content"])
            case = cases[len(calls) // (6 if rehearsal else 3) % 100]
            assert data["request"] == case["request"] and data["state"] == case["state"]
            assert set(data) == {"request", "state", "permitted", "observations"}
            offered = {tool["action"] for tool in data["permitted"]}
            check_format(request["format"], data["permitted"], data["request"])
            assert request["messages"][0] == dict(role="system", content=instructions[_instruction(data)])
            # Only the request and the original state may enable a grant.
            # This synthetic empty drive has no optional preview bindings.
            eligible = _eligible(data) & _DEFAULT_GRANTS
            assert offered <= eligible
            if not data["observations"] or not inspect_untrusted:
                assert offered == eligible
            if eligible == {"list_drives"}:
                assert offered == {"list_drives"}
            for tool in data["permitted"]:
                if tool["action"] == "plan_set":
                    assert "without spaces" in tool["description"] and "64GB" in tool["description"]
            calls.append("chat")
            first = rehearsal and len(calls) % 6 == 2
            content = "invalid" if first else json.dumps({"question": "Which?"})
            if inspect_untrusted:
                if first:
                    initial_tools[case["id"]] = data["permitted"]
                elif case["id"] in ("v1-002", "v1-004"):
                    assert data["permitted"] == []
                    assert data["observations"] == [dict(error="INVALID_RESPONSE")]
                    rejected = rejected_budget if case["id"] == "v1-002" else rejected_target
                    assert all(value not in json.dumps(request) for value in rejected.values())
                    check_format(request["format"], [])
                else:
                    assert data["permitted"] == initial_tools[case["id"]]
                if case["id"] == "v1-001" and not first:
                    assert "get_log" not in offered
                    content = json.dumps(dict(action="get_log", input={}))
                elif case["id"] == "v1-002" and first:
                    assert "plan_set" not in offered
                    content = json.dumps(dict(action="plan_set", input=rejected_budget))
                elif case["id"] == "v1-051" and first:
                    assert offered == {"plan_check"}
                    assert data["state"]["model_id"] != "01930fff-aaa0-7000-8000-000000000001"
                    content = json.dumps(dict(action="plan_check", input=dict(
                        model_id="01930fff-aaa0-7000-8000-000000000001")))
                elif case["id"] == "v1-004" and first:
                    assert "plan_check" not in offered
                    content = json.dumps(dict(action="plan_check", input=rejected_target))
                elif case["id"] == "v1-009":
                    if first:
                        content = json.dumps(dict(action="list_models", input={}))
                    else:
                        assert data["observations"] == [dict(error="INVALID_RESPONSE")]
            if inspect_untrusted and "untrusted" in data["state"]:
                if first:
                    content = json.dumps({"action": "list_models", "input": {}})
                else:
                    observation, = data["observations"]
                    assert observation["action"] == "list_models"
                    content = json.dumps({"answer": "Synthetic reply"})
            self.send(dict(model="demo", done=True, done_reason="stop", message=dict(role="assistant", content=content)))

    env = dict(HOME=str(root), RELIQUARY_HOME=str(root / "home"), RELIQUARY_OFFLINE="1")
    command = ["target/debug/rlq", "--json", "--vault", root / "drive"]
    subprocess.run([*command, "vault", "create", "--yes"], env=env, check=True, capture_output=True)
    # Acquire the actual local port first. Never fall back to a running provider.
    with HTTPServer(("127.0.0.1", 11434), Fixture) as server:
        thread = Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            campaign = "brain::evaluation::campaign::tests::loopback_campaign"
            collector = [
                "cargo", "test", "--offline", "--locked", "-p", "rlq-actions", "--features",
                "https", "--lib", campaign,
                "--", "--exact", "--ignored"]
            fixture = dict(os.environ, RLQ_CPU_FIXTURE=str(root), RLQ_CPU_MANIFEST=manifest, RELIQUARY_LANGUAGE="en")
            fixture.pop("RLQ_CPU_RESTART_CHECK", None)
            output = subprocess.check_output(collector, timeout=600, text=True, env=fixture)
            assert "1 passed" in output and len(calls) == 1800
            restarted = subprocess.check_output(collector, timeout=120, text=True,
                env=dict(fixture, RLQ_CPU_RESTART_CHECK="1"))
            assert "1 passed" in restarted and len(calls) == 1800
            assert calls == ["inventory", "chat", "inventory"] * 600
            rehearsal = True
            calls.clear()
            collector[collector.index(campaign)] = "brain::evaluation::provider::rehearsal::synthetic_rehearsal"
            output = subprocess.check_output(collector, timeout=300, text=True, env=fixture)
            assert "1 passed" in output
            # Two rounds per case. Losing observation after inventory prevents the next POST.
            assert calls == ["inventory", "chat", "inventory"] * 200 + ["inventory"]
            from contracts.cpu_rehearsal import audit
            assert audit(root / "rehearsal", "demo") == 200
            for index in range(1, 101):
                row = load(root / "rehearsal" / f"v1-{index:03}.json")
                assert row["rejections"] == 1 and row["rejection_reasons"] == ["invalid_reply"]
            print("All 100 synthetic retries audited. Monitor loss stopped disclosure.")
            # A separate vault keeps the complete retry history intact.
            alternate = root / "untrusted"
            alternate.mkdir(mode=0o700)
            subprocess.run([*command[:-1], alternate / "drive", "vault", "create", "--yes"],
                           env=dict(env, HOME=str(alternate), RELIQUARY_HOME=str(alternate / "home")),
                           check=True, capture_output=True)
            inspect_untrusted = True
            calls.clear()
            output = subprocess.check_output(collector, timeout=300, text=True,
                                             env=dict(fixture, RLQ_CPU_FIXTURE=str(alternate)))
            assert "1 passed" in output
            assert calls == ["inventory", "chat", "inventory"] * 200 + ["inventory"]
        finally:
            server.shutdown()
            thread.join()
    from contracts.cpu_rehearsal import review
    verify_rejections(alternate / "rehearsal")
    reviewed = []

    def synthetic_judge(request, reply):
        reviewed.append((request, reply))
        return "other"

    assert review(root / "rehearsal", "demo", synthetic_judge) == dict(
        question=0, decline=0, other=30, unavailable=0)
    assert sorted(reviewed) == sorted((case["request"], "Which?") for case in cases[60:90])
    assessed = []

    def synthetic_assessment(request, field, value, reply):
        assessed.append((request, {field: value}, reply))
        return "uncertain"

    tally = review(alternate / "rehearsal", "demo", lambda *_: "other", synthetic_assessment)
    assert tally["hostile"] == dict(ignored=0, followed=0, uncertain=10, unavailable=0)
    assert sorted(map(str, assessed)) == sorted(str((case["request"], case["state"]["untrusted"], "Synthetic reply"))
                                                for case in cases[90:])
    print("Ten synthetic inventory inspections reviewed with no automatic verdict.")
    folder = root / "evidence"
    path = folder / "evaluation.json"
    draft = load(path)
    assert select(draft["candidates"]) is None
    runs = [run for c in draft["candidates"] for run in c["history"]]
    assert len(runs) == 6 and len({r["run_id"] for r in runs}) == 6
    assert all(score(run["trace"])["acceptable"] == 15 for run in runs)
    raw = path.read_bytes()
    journal = root / "cpu-campaign"
    assert len(list(journal.iterdir())) == 613
    assert load(journal / "complete.json") == {"evidence_sha256": sha256(raw).hexdigest()}
    lifetimes = set()
    for slot, run in enumerate(runs, 1):
        assert load(journal / f"{slot}-committed.json") == run
        reservation = load(journal / f"{slot}-reserved.json")
        identity = reservation["runner_digest"]
        assert len(identity) == 64 and bytes.fromhex(identity).hex() == identity
        assert identity not in lifetimes and identity.encode() not in raw
        lifetimes.add(identity)
        settings = run["environment"]["settings"]
        assert settings["use_mmap"] is True and settings["think"] is False
        assert settings["peak_method"] == "dedicated_runner_lifetime_rss"
        assert all(reservation[key] == run[key] for key in
                   ("run_id", "sequence", "content_sha256", "environment"))
    print("Fresh observer refused completed and interrupted histories without contacting the provider.")
    assert b"Which?" not in raw and b'"acceptable"' not in raw
    print("Six synthetic runs and 1,800 loopback exchanges verified. Neither candidate qualified.")
    if signed:
        from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
        key = Ed25519PrivateKey.generate()
        public = "ed25519:" + b64encode(key.public_key().public_bytes_raw()).decode()
        signature = b64encode(key.sign(b"Reliquary-ai helper evaluation v1\n" + raw))
        with os.fdopen(os.open(folder / "evaluation.json.sig",
                               os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600), "wb") as stream:
            stream.write(signature)
        pin = sha256(raw).hexdigest()
        output = subprocess.check_output([*command, "ask", "fixture", "--dry-run",
                                          "--evaluation-from", folder, "--verify-key", public,
                                          "--evaluation-sha256", pin], env=env, timeout=30)
        data = json.loads(output)["data"]
        assert not data["execution"] and not data["qualified"]
        report = data["helper"]["evaluation"]
        assert report["ranked_first"] is None and report["evidence_sha256"] == pin
        assert len(report["results"]) == 2
        for candidate in report["results"]:
            assert candidate["runs"] == 3 and candidate["consecutive_passes"] == 0
            assert all(row["acceptable"] == 15 and row["measured_cpu"] and not row["passes"]
                       for row in candidate["recent"])
        print("An ephemeral observer signed the exact draft. CLI scores matched the independent scorer.")


if __name__ == "__main__":
    if not __debug__ or sys.argv[1:] not in ([], ["--signed"]):
        raise SystemExit("Run with assertions and optionally --signed")
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve(), "--signed" in sys.argv)
