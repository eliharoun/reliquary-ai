"""A disconnected vault exposes only its private catalogue and pinned history."""
import json
from pathlib import Path
import subprocess
import tempfile


def exercise(root):
    home, drive, desk = root / "home", root / "Travel", root / "Desk"
    env = dict(HOME=str(root), RELIQUARY_HOME=str(home), RELIQUARY_OFFLINE="1")

    def cli(*args, vault=drive, error=None):
        result = subprocess.run(
            ["target/debug/rlq", "--json", "--vault", vault, *args],
            env=env, stdin=subprocess.DEVNULL, capture_output=True, timeout=30,
        )
        if error:
            assert result.returncode == 6 and json.loads(result.stdout)["error"]["code"] == error
            return
        result.check_returncode()
        return json.loads(result.stdout)["data"]

    def snapshot():
        return {p: p.lstat().st_mtime_ns for p in root.rglob("*")}

    with subprocess.Popen(
        ["target/debug/examples/gallery"], env=env, text=True,
        stdin=subprocess.PIPE, stdout=subprocess.PIPE,
    ) as worker:
        def send(op="drivehistory", error=None, **fields):
            print(json.dumps(dict(op=op, **fields)), file=worker.stdin, flush=True)
            line = worker.stdout.readline()
            if op == "drivehistory":
                assert all(s not in line for s in (str(root), "private-sentinel", "ed25519:"))
            reply = json.loads(line)
            assert reply.get("error") == error, (op, reply.get("error"), error)
            return reply.get("result")

        unknown = "01900000-0000-7000-8000-000000000001"
        query = dict(drive=unknown, section="models", offset="0")
        send(**query, error="NOT_FOUND")
        assert not home.exists()
        created = cli("vault", "create", "--yes")
        active = created["vault_id"]
        query["drive"] = active
        assert send(**query)["rows"] == []
        src = root / "sample"
        src.mkdir()
        payload = b"private-sentinel"
        (src / "file").write_bytes(payload)
        added = cli("add", src, "--yes")
        model = added["model_id"]
        passed, = home.glob("*.pass")
        other = cli("vault", "create", "--yes", vault=desk)["vault_id"]
        hidden = root / "private-sentinel"
        hidden.mkdir()
        (hidden / "file").write_bytes(b"other")
        cli("add", hidden, "--yes", vault=desk)
        drive.rename(root / "away")
        checked, = cli("list", model)["checks"]
        assert checked["status"] == "recent"
        catalogue = home / "drives.json"
        original = catalogue.read_bytes()
        data = json.loads(original)
        seen = data["drives"][active]["seen"]
        first = dict(id=model, name="sample", total_bytes=len(payload), check=checked)
        activity = [dict(id=added["operation_id"], action="add"),
                    dict(id=created["operation_id"], action="vault.create")]
        before = snapshot()
        assert send(**query) == dict(seen=seen, total=1, rows=[first])
        assert send(**dict(query, section="activity")) == dict(seen=seen, total=2, rows=activity)
        assert send(**dict(query, offset="1"))["rows"] == []
        for key in query:
            send(**{k: v for k, v in query.items() if k != key}, error="INVALID_INPUT")
        for key, values in [
            ("offset", [None, True, 0, "", "00", "+0", "-1", " 0", "2", "9" * 40]),
            ("drive", [None, "", str(drive), "bogus"]),
            ("section", [None, "Models", "checks", ""]),
            ("folder", [str(desk)]),
        ]:
            for value in values:
                send(**{**query, key: value}, error="INVALID_INPUT")
        assert before == snapshot()

        # An unrelated mounted vault stays selected. A history read retires the
        # active review and must not authorize any action on the detached vault.
        current = send("list", drive=other)
        assert current["collection"]["id"] == other
        plan = send("rememberfit")
        assert send(**query)["rows"] == [first]
        send("approve", hash=plan["plan_hash"], error="PLAN_USED")
        assert send("rememberfit")["vault_id"] == other
        send("cancel")

        # Expand only the private fixture with unconfirmed models, never pins.
        models = data["drives"][active]["models"]
        rows = [first]
        for i in range(32):
            uid = f"01900000-0000-7000-8000-{i:012x}"
            name = f"sample-{i}"
            models.append(dict(models[0], id=uid, name=name, confirmed=False,
                               location=f"{name}/{i:012x}-original", content_id=f"{i:064x}"))
            rows.append(dict(id=uid, name=name, total_bytes=len(payload), check=None))
            data["history"].append([uid, "add", active])
            activity.insert(0, dict(id=uid, action="add"))
        catalogue.write_text(json.dumps(data))
        before = snapshot()
        for section, expected in (("models", rows), ("activity", activity)):
            for start in (0, 1, 32, len(expected)):
                page = send(drive=active, section=section, offset=str(start))
                assert page == dict(seen=seen, total=len(expected), rows=expected[start:start + 32])
        assert before == snapshot()
        data["history"][-1][1] = "delete.staged." + model
        catalogue.write_text(json.dumps(data))
        assert send(**dict(query, section="activity"))["rows"][0] == dict(
            id=activity[0]["id"], action="delete.staged")
        data["history"][-1][1] = "private-sentinel"
        catalogue.write_text(json.dumps(data))
        send(**dict(query, section="activity"), error="DAMAGED")
        models[-1]["name"] = "../private-sentinel"
        catalogue.write_text(json.dumps(data))
        send(**query, error="DAMAGED")
        catalogue.write_bytes(original)

        # Malformed private check evidence fails closed. Activity needs no pins.
        record = passed.read_bytes()
        passed.write_bytes(b"private-sentinel")
        cli("list", model, error="CHECK_INCOMPLETE")
        send(**query, error="CHECK_INCOMPLETE")
        assert send(**dict(query, section="activity"))["rows"] == activity[-2:]
        passed.write_bytes(record)
        cli("vault", "forget", active, "--yes")
        for section in ("activity", "models"):
            send(**dict(query, section=section), error="NOT_FOUND")
        worker.stdin.close()
        assert worker.wait(timeout=10) == 0


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve())
    print("Offline gallery drive history, paging, privacy and isolation passed")
