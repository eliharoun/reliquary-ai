"""Gallery edition comparison against the disposable HTTPS origin in family.py."""
import json
from pathlib import Path
import select
import subprocess


def exercise(root, server, repo, *, native):
    binary = Path("target/fixture-gallery")
    assert b"RLQ_FIXTURE_PORT" in binary.read_bytes()
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root / "profile"), HF_TOKEN="sentinel",
               RLQ_FIXTURE_PORT=str(server.server_port), RLQ_FIXTURE_CA=(root / "ca.pem").read_text())
    pair = [repo, server.original]
    revisions = [server.entries[name][0] for name in pair]
    total = sum(len(server.entries[name][2]) for name in pair)
    with subprocess.Popen([binary], env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          text=True) as worker:
        def send(op, error=None, sealed=None, **fields):
            print(json.dumps(dict(op=op, **fields)), file=worker.stdin, flush=True)
            while True:
                line = worker.stdout.readline()
                assert line and "sentinel" not in line
                reply = json.loads(line)
                if "event" not in reply:
                    assert reply.get("error") == error, (op, reply)
                    assert (reply.get("sealed") or []) == (sealed or [])
                    return reply.get("result")

        def approve(plan, error=None):
            return send("approve", hash=plan["plan_hash"], error=error)

        approve(send("create", folder=str(root), name="Travel"))
        drive = send("list")["collection"]["id"]
        assert not server.calls
        if not native:
            fields = dict(drive=drive, alias="qwen", variant="both")
            for invalid in [dict(variant="images"), dict(variant="archive"),
                            dict(use_hf_token=True), dict(repo=repo), dict(revision="main")]:
                send("reviewfamily", **{**fields, **invalid}, error="INVALID_INPUT")
            send("familyinfo", alias="qwen", repo=repo, error="INVALID_INPUT")
            send("familyinfo", alias="not-a-family", error="INVALID_INPUT")
            assert not server.calls

            info = send("familyinfo", alias="qwen")
            assert info["family"]["alias"] == "qwen" and info["family"]["both_bytes"] == total
            assert [c["repo"] for c in info["choices"]] == pair
            assert [c["revision"] for c in info["choices"]] == revisions
            assert [c["bytes"] for c in info["choices"]] == [len(server.entries[n][2]) for n in pair]

            def review():
                plan = send("reviewfamily", **fields)
                assert plan["input"] == dict(action="family", alias="qwen", variant="both")
                assert plan["caller"] == "desktop" and plan["vault_id"] == drive
                assert plan["network"] and not plan["execution"] and not plan["disclosure"]
                assert [item["revision"] for item in plan["pack_items"]] == revisions
                assert plan["download_bytes"] == total and not server.payloads
                return plan

            cancelled = review()
            send("cancel")
            approve(cancelled, "PLAN_USED")
            stale = review()
            assert cancelled["plan_hash"] != stale["plan_hash"]
            approve(cancelled, "PLAN_CHANGED")
            approve(stale, "PLAN_USED")

            # Same repo, path, commit and size, but a different advertised hash.
            changed = review()
            rev, name, data = server.entries[repo]
            server.entries[repo] = (rev, name, bytes(len(data)))
            try:
                approve(changed, "PLAN_CHANGED")
            finally:
                server.entries[repo] = (rev, name, data)
            approve(changed, "PLAN_USED")
            assert not send("list")["collection"]["models"] and not server.payloads

            images = dict(drive=drive, alias="smolvlm", variant="images")
            vision = send("reviewfamily", **images)
            item, = vision["pack_items"]
            assert {entry["role"] for entry in item["selected"]} == {"weights", "projector"}
            server.swap = True
            try:
                approve(vision, "PLAN_CHANGED")
                send("reviewfamily", **images, error="PLAN_CHANGED")
            finally:
                server.swap = False
            assert not server.payloads
            # A bad original must leave the first seal independently usable.
            first = review()
            server.corrupt = True
            try:
                send("approve", error="DAMAGED", sealed=[first["pack_items"][0]["source_url"]],
                     hash=first["plan_hash"])
            finally:
                server.corrupt = False
            # Only the damaged file may consume its one retry allowance.
            second = first["pack_items"][1]
            assert second["retry_allowance_bytes"] == second["bytes"]
            assert server.payloads == pair + [server.original], server.payloads
            saved, = send("list", drive=drive)["collection"]["models"]
            assert saved["confirmed"]
            plan = send("reviewfamily", **fields)
            kept, remaining = plan["pack_items"]
            assert kept["reuse"]["model_id"] == saved["id"] and "reuse" not in remaining
            assert plan["download_bytes"] == remaining["bytes"] == len(server.entries[pair[1]][2])
            receipt = approve(plan)
            assert receipt["model_ids"][0] == saved["id"]
            approve(plan, "PLAN_USED")
            assert receipt["operation_id"] == plan["plan_id"] and receipt["vault_id"] == drive
            ids = receipt["model_ids"]
            assert len(set(ids)) == len(ids) == 2
            copies = send("list", drive=drive)["collection"]["models"]
            assert {m["id"] for m in copies if m["confirmed"]} == set(ids)
            for mid, name in zip(ids, pair):
                row, = [m for m in copies if m["id"] == mid]
                _, path, data = server.entries[name]
                assert (root / "Travel/models" / row["location"] / "files" / path).read_bytes() == data
            # A new single-edition review reuses only a confirmed, intact copy.
            # Replacing the bytes after review must not cause a fresh download.
            chat = dict(fields, variant="chat")
            repeat = send("reviewfamily", **chat)
            assert repeat["download_bytes"] == repeat["peak_bytes"] == 0
            assert repeat["pack_items"][0]["reuse"]["model_id"] == ids[0]
            single = approve(repeat)
            assert single["model_ids"] == ids[:1]
            stale = send("reviewfamily", **chat)
            source, = (root / "Travel/models").glob("*/*/files/*.gguf")
            data = source.read_bytes()
            source.write_bytes(bytes(len(data)))
            approve(stale, "DAMAGED")
            source.write_bytes(data)
            approve(stale, "PLAN_USED")
        worker.stdin.close()
        assert worker.wait(timeout=10) == 0

    if native:
        from gallery_host import compile_host
        compile_host(root, env)
        subprocess.run([root / "preview", root, "--family-preview"],
                       env=dict(env, RELIQUARY_HOME=str(root / "unused")), check=True,
                       stdin=subprocess.DEVNULL, timeout=90)
        assert not server.payloads and len(server.calls) == 2
        server.calls.clear()
        with subprocess.Popen([root / "preview", root, "--family-receipts", drive, *revisions],
                              env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, bufsize=0) as app:
            try:
                # Stop WebKit before each gate so even a very fast fixture cannot
                # confuse a request made too early with one made after approval.
                for marker in (b"LOCAL", b"REVIEW"):
                    assert select.select([app.stdout], [], [], 60)[0]
                    assert app.stdout.readline() == marker + b"\n"
                    if marker == b"LOCAL":
                        assert not server.calls
                    else:
                        assert set(server.calls) == {
                            f"/api/models/{name}/revision/{rev}?blobs=true"
                            for name, rev in zip(pair, revisions)}
                    assert not server.payloads
                    app.stdin.write(b"continue\n")
                assert app.wait(timeout=90) == 0
            finally:
                if app.poll() is None:
                    app.kill()
                    app.wait()
        for name in pair:
            _, path, data = server.entries[name]
            saved, = (root / "Travel/models").glob("*/*/files/" + path)
            assert saved.read_bytes() == data
    assert server.payloads == (pair if native else pair + [server.original] * 2), server.payloads
    print("Gallery family receipts and separate stored copies passed")
