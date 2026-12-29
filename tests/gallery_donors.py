"""A gallery rescue requiring two distinct donors and the original parity."""
import json
from pathlib import Path
import subprocess
import tempfile


def exercise(root):
    a, b, c, spare, source = (root / name for name in ("a", "b", "c", "spare", "sample"))
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root / "home"), RELIQUARY_OFFLINE="1")

    def cli(vault, *args):
        result = subprocess.run(
            ["target/debug/rlq", "--json", "--vault", vault, *args],
            env=env, stdin=subprocess.DEVNULL, capture_output=True, check=True, timeout=60,
        )
        return json.loads(result.stdout)["data"]

    def snapshot(*trees):
        return {p: (p.stat().st_size, p.stat().st_mtime_ns) for v in trees for p in v.rglob("*")}

    aid, bid, cid, target = [cli(v, "vault", "create", "--yes")["vault_id"]
                             for v in (a, b, c, spare)]
    source.mkdir()
    block = 65536
    payload = b"".join(bytes([i + 1]) * block for i in range(32))
    (source / "weights").write_bytes(payload)
    mid = cli(a, "add", source, "--yes")["model_id"]
    for donor in (b, c):
        cli(a, "copy", donor, "--model", mid, "--yes")

    def weights(vault):
        file, = (vault / "models/sample").glob("*/files/weights")
        return file

    def damage(vault, blocks):
        damaged = bytearray(payload)
        for i in blocks:
            damaged[i * block:(i + 1) * block] = bytes(block)
        weights(vault).write_bytes(damaged)

    # Source lacks 0,1,2,3. B supplies only 0, C only 1. Parity recovers 2 and 3.
    damage(a, range(4))
    damage(b, range(1, 5))
    damage(c, (0, 2, 3, 4))
    ids = json.dumps([bid, cid])
    request = dict(model=mid, target=target, donors=ids)
    with subprocess.Popen(
        ["target/debug/examples/gallery"], env=env, text=True,
        stdin=subprocess.PIPE, stdout=subprocess.PIPE,
    ) as worker:
        def send(op="copy", error=None, deficit=None, **fields):
            print(json.dumps(dict(op=op, **fields)), file=worker.stdin, flush=True)
            while True:
                raw = worker.stdout.readline()
                reply = json.loads(raw)
                if "event" in reply:
                    assert str(root) not in raw
                    continue
                assert reply.get("error") == error, (op, reply.get("error"), error)
                if error or op == "approve":
                    assert str(root) not in raw
                if deficit is not None:
                    assert reply == dict(error="DAMAGED", deficit=deficit,
                                         deficit_windows=[dict(window=0, blocks=deficit)])
                return reply.get("result")

        def review():
            plan = send(**request)
            assert plan["caller"] == "desktop" and plan["offline"]
            assert not any(plan[k] for k in ("network", "execution", "disclosure", "permanent", "trust_change"))
            assert plan["backup"]["mode"] == "create" and plan["backup"]["source_vault"] == aid
            assert plan["vault_id"] == target and plan["input"]["model"] == mid
            assert plan["input"]["from"] == [str(b), str(c)] and plan["input"]["to"] == str(spare)
            return plan

        def approve(plan, error=None):
            result = send("approve", hash=plan["plan_hash"], error=error)
            send("approve", hash=plan["plan_hash"], error="PLAN_USED")
            return result

        send("list", drive=aid)
        before = snapshot(root)
        send(model=mid, target=target, error="DAMAGED", deficit=2)
        for donor in (bid, cid):
            send(model=mid, target=target, donor=donor, error="DAMAGED", deficit=1)
            send(model=mid, target=target, donors=json.dumps([donor]), error="DAMAGED", deficit=1)
        unknown = [f"01900000-0000-7000-8000-{i:012x}" for i in range(33)]
        for value in [None, True, [bid], "", "null", "{}", "[]", bid, json.dumps(bid)] + [
            json.dumps(row) for row in ([1], [None], [bid, bid], [aid], [target], [str(b)],
                                        [unknown[10].upper()], [bid.replace("-", "")], unknown)
        ]:
            send(**dict(request, donors=value), error="INVALID_INPUT")
        for extra in [dict(donor=bid), dict(donor=None), dict(model="sample"),
                      dict(target=aid), dict(target=str(spare)), dict(folder=str(b))]:
            send(**{**request, **extra}, error="INVALID_INPUT")
        send(**dict(request, donors=json.dumps(unknown[:32])), error="NOT_FOUND")
        plan = review()
        send("cancel")
        approve(plan, "PLAN_USED")
        plan = review()
        send("list", drive=bid)
        approve(plan, "PLAN_USED")
        send("list", drive=aid)
        plan = review()
        send("approve", hash="wrong", error="PLAN_CHANGED")
        approve(plan, "PLAN_USED")
        plan = review()
        reverse = send(**dict(request, donors=json.dumps([cid, bid])))
        assert reverse["input"]["from"] == [str(c), str(b)]
        send("approve", hash=plan["plan_hash"], error="PLAN_CHANGED")
        approve(reverse, "PLAN_USED")
        assert snapshot(root) == before

        # Both still contribute the same blocks. A change to either invalidates approval.
        for donor, holes in ((b, [1, 2, 3, 4]), (c, [0, 2, 3, 4])):
            plan = review()
            damage(donor, [*holes, 6])
            before = snapshot(root)
            approve(plan, "PLAN_CHANGED")
            assert snapshot(root) == before
            damage(donor, holes)
        originals = snapshot(a, b, c)
        plan = review()
        result = approve(plan)
        assert result["operation_id"] == plan["plan_id"] and result["vault_id"] == target
        assert result["model_id"] == mid and result["reconstructed_blocks"] == 2
        # B's bad block 1 is read before C supplies a verified replacement.
        assert result["donor_bytes"] == 3 * block and result["source_bytes"] == (34 + 8 * 32) * block
        assert snapshot(a, b, c) == originals and weights(spare).read_bytes() == payload
        assert cli(spare, "check", mid, "--no-repair")["intact"]
        before = snapshot(root)
        send(**request, error="PLAN_CHANGED")
        assert snapshot(root) == before
        # A damaged existing destination needs a separate repair workflow.
        damage(spare, [7])
        before = snapshot(root)
        send(**request, error="PLAN_CHANGED")
        assert snapshot(root) == before
        for journal in (spare / ".reliquary/journal").glob("*.jsonl"):
            assert str(root) not in journal.read_text()
        worker.stdin.close()
        assert worker.wait(timeout=10) == 0


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve())
    print("Desktop multi-donor rescue, exact deficit, stale approval and integrity passed")
