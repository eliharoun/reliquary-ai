"""Approved desktop source checks against the caller's disposable TLS origin."""

import json
import signal
import subprocess
import threading


def exercise(send, approve, requests, payloads, server, repo, revision):
    root = server.fixture_root
    target = dict(repo=repo, pin=revision)
    metadata = (f"/api/models/{repo}/revision/main?blobs=true", None)
    initial = len(requests)
    original_payloads = list(payloads)
    catalogue = root / "home" / "drives.json"

    def preview():
        count = len(requests)
        plan = send("checksources")
        assert len(requests) == count
        assert plan["input"]["targets"] == [target]
        assert plan["caller"] == "desktop" and plan["network"] and plan["disclosure"]
        assert not plan["offline"] and not plan["execution"] and not plan["trust_change"]
        assert plan["download_bytes"] == plan["copy_bytes"] == 0
        return plan

    def observe():
        plan = preview()
        count = len(requests)
        result = approve(plan)
        approve(plan, error="PLAN_USED")
        assert requests[count:] == [metadata] and payloads == original_payloads
        (row,) = result["observations"]
        assert row["target"] == target and not row["uncertain"]
        return row

    assert send("sourcehistory") == []
    for op in ("checksources", "sourcehistory"):
        for extra in (dict(targets=[target]), dict(repo=repo), dict(use_hf_token=True)):
            send(op, **extra, error="INVALID_INPUT")
    plan = preview()
    drive = plan["vault_id"]
    send("cancel")
    approve(plan, error="PLAN_USED")
    plan = preview()
    send("approve", hash="wrong", error="PLAN_CHANGED")
    approve(plan, error="PLAN_USED")
    assert len(requests) == initial

    def alerts(state):
        assert send("sourcealerts") == dict(vault_id=drive, state=state)
        assert len(requests) == initial and payloads == original_payloads

    def review_alerts(enabled, targets=None):
        plan = send("reviewalerts", enabled="on" if enabled else "off")
        assert plan["vault_id"] == drive and plan["caller"] == "desktop"
        assert plan["offline"] and not plan["network"] and not plan["execution"]
        assert plan["disclosure"] is enabled and plan["input"].get("targets") == targets
        assert plan["destination"] == "RELIQUARY_HOME/drives.json"
        assert str(root) not in json.dumps(plan) and len(requests) == initial
        return plan

    frozen = catalogue.read_bytes()
    alerts("off")
    send("sourcealerts", drive=drive, error="INVALID_INPUT")
    for fields in ({}, {"enabled": True}, {"enabled": "yes"},
                   {"enabled": "on", "targets": [target]}, {"enabled": "off", "drive": drive}):
        send("reviewalerts", error="INVALID_INPUT", **fields)
    daily = review_alerts(True, [target])
    send("cancel")
    approve(daily, error="PLAN_USED")
    daily = review_alerts(True, [target])
    send("approve", hash="0" * 64, error="PLAN_CHANGED")
    approve(daily, error="PLAN_USED")
    alerts("off")
    assert catalogue.read_bytes() == frozen

    # A separate offline window adds a wish after review. A stale approval
    # must disclose neither the old list nor the newly added repository.
    pending = preview()
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root / "home"), RELIQUARY_OFFLINE="1")
    with subprocess.Popen(
        [server.worker.args[0]], env=env, stdin=subprocess.PIPE,
        stdout=subprocess.PIPE, text=True
    ) as second:
        def local(op, **fields):
            print(json.dumps(dict(op=op, **fields)), file=second.stdin, flush=True)
            while True:
                reply = json.loads(second.stdout.readline())
                if "event" not in reply:
                    assert "result" in reply, reply
                    return reply["result"]

        try:
            assert local("list", drive=drive)["offline"]
            wish = "synthetic/added-after-review"
            local("approve", hash=local("wish", repo=wish)["plan_hash"])
            approve(pending, error="PLAN_CHANGED")
            local("approve", hash=local("updatewish", repo=wish)["plan_hash"])

            # A change in another window cannot broaden a daily grant either
            # before approval or after it has been stored.
            daily = review_alerts(True, [target])
            local("approve", hash=local("wish", repo=wish)["plan_hash"])
            approve(daily, error="PLAN_CHANGED")
            approve(daily, error="PLAN_USED")
            alerts("off")
            local("approve", hash=local("updatewish", repo=wish)["plan_hash"])
            daily = review_alerts(True, [target])
            assert approve(daily)["operation_id"] == daily["plan_id"]
            approve(daily, error="PLAN_USED")
            alerts("on")
            local("approve", hash=local("wish", repo=wish)["plan_hash"])
            alerts("changed")
            review_alerts(True, sorted([target, dict(repo=wish, pin=None)], key=lambda t: t["repo"]))
            send("cancel")
            alerts("changed")
            revoke = review_alerts(False)
            send("cancel")
            approve(revoke, error="PLAN_USED")
            alerts("changed")
            revoke = review_alerts(False)
            assert approve(revoke)["operation_id"] == revoke["plan_id"]
            approve(revoke, error="PLAN_USED")
            alerts("off")
            local("approve", hash=local("updatewish", repo=wish)["plan_hash"])
            alerts("off")
        finally:
            second.stdin.close()
            second.wait(timeout=10)
    assert len(requests) == initial and not send("sourcehistory")

    # Interrupt a partial metadata body. No observation or baseline may be
    # committed, and later explicit checks must still be usable.
    frozen = catalogue.read_bytes()
    pending = preview()
    server.source_started.clear()
    server.source_resume.clear()
    server.source_hold.set()

    def interrupt():
        if server.source_started.wait(15):
            server.worker.send_signal(signal.SIGUSR1)

    thread = threading.Thread(target=interrupt)
    thread.start()
    try:
        approve(pending, error="CANCELLED")
    finally:
        server.source_hold.clear()
        server.source_resume.set()
        thread.join()
    assert server.source_started.is_set()
    assert requests[initial:] == [metadata]
    assert catalogue.read_bytes() == frozen and not send("sourcehistory")

    baseline = observe()
    assert baseline["revision"] == revision and baseline["licence"] == "custom"
    assert baseline["pin_available"] is True and not baseline["restricted"]
    assert not baseline["changed"] and send("sourcehistory") == []
    server.source_restricted = True
    try:
        blocked = observe()
        assert blocked["restricted"] and blocked["changed"]
        assert blocked["revision"] is None and blocked["pin_available"] is None
        assert send("sourcehistory") == [blocked]
        assert observe() == dict(blocked, changed=False)
        assert send("sourcehistory") == [blocked]
    finally:
        server.source_restricted = False
    restored = observe()
    assert restored == dict(baseline, changed=True)
    notices = send("sourcehistory")
    assert len(notices) == 2 and blocked in notices and restored in notices

    # History belongs to the profile, including when a different vault is
    # selected. Switching views must not refresh any source automatically.
    rows = send("list", drive=drive)["drives"]
    other = next(row["id"] for row in rows if row["id"] != drive)
    send("list", drive=other)
    assert send("sourcehistory") == notices
    send("list", drive=drive)
    assert requests[initial:] == [metadata] * 5 and payloads == original_payloads
