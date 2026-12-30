"""Undo reviews use only the active disposable vault and the held worker plan."""
import json
from pathlib import Path
import subprocess
import tempfile


def exercise(root):
    home, drive, other = root / "home", root / "Travel", root / "Desk"
    env = dict(HOME=str(root), RELIQUARY_HOME=str(home), RELIQUARY_OFFLINE="1")

    def cli(*args, vault=drive):
        result = subprocess.run(
            ["target/debug/rlq", "--json", "--vault", vault, *args],
            stdin=subprocess.DEVNULL, env=env, capture_output=True, check=True, timeout=30,
        )
        return json.loads(result.stdout)["data"]

    with subprocess.Popen(
        ["target/debug/examples/gallery"], env=env, text=True,
        stdin=subprocess.PIPE, stdout=subprocess.PIPE,
    ) as worker:
        def send(op, error=None, **fields):
            print(json.dumps(dict(op=op, **fields)), file=worker.stdin, flush=True)
            while True:
                line = worker.stdout.readline()
                if op in ("undo", "approve"):
                    assert str(root) not in line and "private-sentinel" not in line
                reply = json.loads(line)
                if "event" not in reply:
                    assert reply.get("error") == error, (op, reply.get("error"), error)
                    return reply.get("result")

        def approve(plan, **fields):
            result = send("approve", hash=plan["plan_hash"], **fields)
            send("approve", hash=plan["plan_hash"], error="PLAN_USED")
            return result

        def undo(kind, *, model=None, trust=False, **expected):
            before = {p: p.stat().st_mtime_ns for p in root.rglob("*")}
            view = send("undo")
            if kind == "gateway_port":
                assert view.pop("default_port") == 8642
            if kind == "gateway_idle":
                assert view.pop("default_idle_minutes") == 10
            assert before == {p: p.stat().st_mtime_ns for p in root.rglob("*")}
            assert set(view) == {"plan_id", "plan_hash", "vault_id", "expires_at",
                                 "trust_change", "inverse", "model"}
            assert view["vault_id"] == active and view["trust_change"] is trust
            assert view["model"] == model
            assert view["inverse"]["kind"] == kind
            for key, value in expected.items():
                assert view["inverse"][key] == value
            return view

        send("undo", error="NOT_FOUND")
        assert not home.exists()
        active = cli("vault", "create", "--yes")["vault_id"]
        desk = cli("vault", "create", "--yes", vault=other)["vault_id"]
        send("list", drive=active)
        send("undo", error="NOT_FOUND")
        source = root / "sample"
        source.mkdir()
        payload = b"private-sentinel"
        (source / "weights.bin").write_bytes(payload)
        model = cli("add", source, "--yes")["model_id"]
        summary = dict(id=model, name="sample", total_bytes=len(payload))
        content = send("list", drive=active)["collection"]["models"][0]["content_id"]
        for extra in (dict(model=model), dict(drive=desk), dict(permanent=True),
                      dict(inverse={"kind": "restore"}), dict(confirmation=model)):
            send("undo", **extra, error="INVALID_INPUT")
        p = undo("added", model=summary)
        send("undo", model=model, error="INVALID_INPUT")
        send("approve", hash=p["plan_hash"], error="PLAN_USED")
        p = undo("added", model=summary)
        assert p["inverse"]["model"] == model
        send("cancel")
        approve(p, error="PLAN_USED")
        p = undo("added", model=summary)
        send("list", drive=desk)
        approve(p, error="PLAN_USED")
        send("undo", error="NOT_FOUND")
        send("list", drive=active)
        p = undo("added", model=summary)
        send("approve", hash="wrong", error="PLAN_CHANGED")
        send("approve", hash=p["plan_hash"], error="PLAN_USED")
        approve(undo("added", model=summary), confirmation=model, error="INVALID_INPUT")

        # Recoverable removal only. An undone addition needs an explicit restore.
        approve(undo("added", model=summary))
        removed = send("list", drive=active)["collection"]
        assert not removed["models"] and removed["trash"][0]["id"] == model
        send("undo", error="NOT_FOUND")
        registry = home / "drives.json"
        prior = json.loads(registry.read_bytes())
        receipt = approve(send("restore", model=model))
        # Simulate interruption after the restore but before registry commit.
        item, = prior["trash"]
        stamp = (drive / "models" / item["original"]["location"]).stat()
        prior["pending"][active] = dict(operation=receipt["operation_id"], undo=True,
                                        item=item, device=stamp.st_dev, inode=stamp.st_ino)
        registry.write_text(json.dumps(prior))
        before = registry.read_bytes()
        projected = send("list", drive=active)["collection"]
        assert not projected["trash"] and projected["models"][0]["id"] == model
        assert registry.read_bytes() == before
        approve(send("remove", model=model))
        approve(undo("restore", model=summary))
        original, = (drive / "models").rglob("weights.bin")
        assert original.read_bytes() == payload

        cli("settings", "set", "priority", model, "high", "--yes")
        p = undo("priority", model=summary, content=content, previous=None, current=True)
        cli("settings", "set", "copies", model, "3", "--yes")
        approve(p, error="PLAN_CHANGED")
        assert cli("settings", "get")["goals"][content] == 3
        approve(undo("copy_goal", model=summary, content=content, previous=None, current=3))
        assert content not in cli("settings", "get")["goals"]
        approve(send("priority", model=model, level="normal"))
        approve(undo("priority", model=summary, previous=True, current=False))
        assert cli("settings", "get")["high"][content]
        approve(send("copies", model=model, count="2"))
        cli("undo", "--yes")
        assert content not in cli("settings", "get")["goals"]

        approve(send("defaultvault", choice="current"))
        approve(undo("default_vault", previous=None, current=active))
        assert cli("settings", "get")["default_vault"] is None
        cli("settings", "set", "port", "9101", "--yes")
        config = home / "config.toml"
        p = undo("gateway_port", previous=None, current=9101)
        config.write_text(config.read_text() + "# private-sentinel\n")
        approve(p, error="PLAN_CHANGED")
        assert cli("settings", "get")["port"] == 9101
        approve(undo("gateway_port", previous=None, current=9101))
        assert send("preferences")["port_custom"] is False

        approve(send("gatewayidle", choice="30"))
        assert send("preferences")["idle_minutes"] == 30
        p = undo("gateway_idle", previous=None, current=30)
        config.write_text(config.read_text() + "# private-sentinel\n")
        approve(p, error="PLAN_CHANGED")
        assert send("preferences")["idle_minutes"] == 30
        approve(send("gatewayidle", choice="default"))
        assert send("preferences")["idle_custom"] is False
        approve(undo("gateway_idle", previous=30, current=None))
        assert send("preferences")["idle_minutes"] == 30
        p = send("gatewayidle", choice="1")
        config.write_text(config.read_text() + "# changed after preview\n")
        approve(p, error="PLAN_CHANGED")
        assert send("preferences")["idle_minutes"] == 30
        approve(send("gatewayidle", choice="default"))
        assert send("preferences")["idle_custom"] is False

        cli("settings", "set", "history", "on", "--yes")
        approve(undo("chat_history", previous=None, current=True))
        assert send("preferences")["history_custom"] is False
        cli("settings", "set", "history", "on", "--yes")
        send("preferences")
        approve(send("chathistory", choice="off"))
        for fields in ({}, dict(confirmation=active)):
            p = undo("chat_history", trust=True, previous=True, current=False)
            approve(p, **fields, error="SOURCE_RESTRICTED")
            assert cli("settings", "get")["history"] is False
        p = undo("chat_history", trust=True, previous=True, current=False)
        approve(p, confirmation=p["plan_id"])
        assert send("preferences")["history"]
        cli("settings", "set", "history", "off", "--yes")

        # A file changed after review must not lose its copy or change priority.
        approve(send("priority", model=model, level="normal"))
        p = undo("priority", model=summary, previous=True, current=False)
        original.write_bytes(b"changed-sentinel")
        approve(p, error="DAMAGED")
        assert original.read_bytes() == b"changed-sentinel"
        assert cli("settings", "get")["high"][content] is False
        worker.stdin.close()
        assert worker.wait(timeout=10) == 0


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve())
    print("Gallery undo scope, reversible changes, consent and stale reviews passed")
