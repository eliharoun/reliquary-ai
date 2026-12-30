"""Optional desktop checks inside the isolated, signed Ollama import trial."""
from hashlib import sha256
import json
import shutil
import subprocess
from uuid import UUID


def gallery_import(root, vault, models, port, model, data, server, *, apply):
    if not 49152 <= port <= 65535 or server.poll() is not None:
        raise RuntimeError("Expected a running isolated Ollama fixture")
    state = root / "state"
    pin, = state.glob(f"*-{model}.pin")
    drive = pin.name.removesuffix(f"-{model}.pin")
    address = f"127.0.0.1:{port}"
    request = dict(drive=drive, model=model, folder=str(models), context=512)
    manifests = models / "manifests/registry.ollama.ai/reliquary"
    digest = sha256(data).hexdigest()
    blob = models / "blobs" / ("sha256-" + digest)

    def snapshot():
        return {p: (p.lstat().st_ino, p.lstat().st_mtime_ns)
                for base in (state, vault, models) for p in base.rglob("*")}

    for offline in ([False] if apply else [True, False]):
        env = dict(HOME=str(root), RELIQUARY_HOME=str(state), RLQ_FIXTURE_OLLAMA=str(port))
        if offline:
            env["RELIQUARY_OFFLINE"] = "1"
        with subprocess.Popen(
            ["target/fixture-gallery"], env=env, text=True,
            stdin=subprocess.PIPE, stdout=subprocess.PIPE,
        ) as worker:
            def send(op, *, error=None, write=False, **fields):
                before = snapshot()
                if server.poll() is not None:
                    raise RuntimeError("Isolated Ollama exited early")
                print(json.dumps(dict(op=op, **fields)), file=worker.stdin, flush=True)
                while True:
                    line = worker.stdout.readline()
                    if op != "list":
                        assert str(root) not in line
                    reply = json.loads(line)
                    if "event" not in reply:
                        break
                    assert write and op == "approve"
                if not write:
                    assert snapshot() == before, op
                if error:
                    assert "result" not in reply and reply.get("error") == error, (op, reply.get("error"), error)
                    return
                assert "result" in reply, (op, reply.get("error"))
                return reply["result"]

            listing = send("list", drive=drive)
            assert listing["offline"] is offline and listing["collection"]["id"] == drive
            if offline:
                send("ollamaimport", **request, error="SOURCE_UNAVAILABLE")
                continue

            def preview(context=512):
                plan = send("ollamaimport", **dict(request, context=context))
                selection = plan["input"]
                tag = "reliquary/" + plan["plan_id"]
                # An accidentally substituted production worker must never get approval.
                if selection["port"] != port or plan["destination"] != f"{address}/{tag}":
                    raise RuntimeError("Unexpected Ollama destination")
                assert selection["action"] == "import_ollama" and selection["model"] == model
                assert type(selection["context"]) is int and selection["context"] == context
                assert selection["store_probe_bytes"] == 32 and selection["version"] == "0.35.1"
                assert plan["vault_id"] == drive and not plan["offline"]
                assert plan["caller"] == "desktop" and not plan["trust_change"]
                assert plan["network"] and plan["execution"] and plan["disclosure"]
                assert plan["copy_bytes"] == len(data) and plan["peak_bytes"] >= 2 * len(data)
                assert plan["files"] == [dict(path="weights.gguf", size=len(data), sha256=digest)]
                assert not (manifests / plan["plan_id"]).exists()
                return plan

            def approve(plan, **options):
                fields = dict(hash=plan["plan_hash"], confirmation=address)
                return send("approve", **dict(fields, **options))

            def spent(plan):
                approve(plan, error="PLAN_USED")

            if not apply:
                without_context = {k: v for k, v in request.items() if k != "context"}
                send("ollamaimport", **without_context, error="INVALID_INPUT")
                for invalid in (None, "512", False, 512.0, -1, 0, 4097, 2**32):
                    send("ollamaimport", **dict(request, context=invalid), error="INVALID_INPUT")
                # A second review with another valid context retires the
                # previous approval, even for the same model and destination.
                old = preview(4096)
                current = preview()
                approve(current, hash=old["plan_hash"], error="PLAN_CHANGED")
                spent(current)
                spent(old)
                for extra in (dict(port=port), dict(url="http://" + address), dict(confirmation=address)):
                    send("ollamaimport", **request, **extra, error="INVALID_INPUT")
                send("ollamaimport", **dict(request, drive=model), error="PLAN_CHANGED")
                send("ollamaimport", **dict(request, model="sample"), error="INVALID_INPUT")
                send("ollamaimport", **dict(request, folder=str(vault)), error="INVALID_INPUT")
                plan = preview()
                send("cancel")
                spent(plan)
                plan = preview()
                send("approve", hash=plan["plan_hash"], error="SOURCE_RESTRICTED")
                spent(plan)
                plan = preview()
                approve(plan, confirmation=address + " ", error="SOURCE_RESTRICTED")
                spent(plan)
                plan = preview()
                approve(plan, hash="0" * 64, error="PLAN_CHANGED")
                spent(plan)

                # The location and bytes stay the same, but neither replacement
                # may inherit a grant bound to the original object.
                for target in (models / "blobs", pin):
                    plan = preview()
                    held = root / "prior-gallery-object"
                    target.rename(held)
                    try:
                        if held.is_dir():
                            shutil.copytree(held, target)
                        else:
                            shutil.copy2(held, target)
                        approve(plan, error="PLAN_CHANGED")
                    finally:
                        if held.is_dir():
                            target.rmdir()
                            held.rename(target)
                        else:
                            held.replace(target)
                    spent(plan)
                assert not blob.exists() and not list(manifests.glob("*/latest"))
                continue

            prior = {p: p.read_bytes() for p in manifests.glob("*/latest")}
            assert prior and blob.read_bytes() == data
            plan = preview()
            receipt = approve(plan, write=True)
            operation = plan["plan_id"]
            assert receipt["continuation"] is True
            assert receipt["operation_id"] == operation and receipt["vault_id"] == drive
            assert receipt["model_id"] == model and receipt["ollama_tag"] == "reliquary/" + operation
            assert (state / (operation + ".receipt")).read_text() == plan["plan_hash"]
            dest = manifests / operation / "latest"
            assert set(manifests.glob("*/latest")) == set(prior) | {dest}
            assert all(path.read_bytes() == payload for path, payload in prior.items())
            layer, = [row for row in json.loads(dest.read_bytes())["layers"]
                      if row["mediaType"] == "application/vnd.ollama.image.model"]
            assert layer["digest"] == "sha256:" + digest and layer["size"] == len(data)
            assert blob.read_bytes() == data and not list(state.glob("session-*"))

            # The earlier CLI import has identical weights. Hide only its disposable
            # manifest so an incorrect binding to that tag cannot pass this comparison.
            previous, = prior
            held = root / "prior-cli-manifest"
            check = dict(drive=drive, model=model, engine="ollama", mode="copy", context=512, index="0")
            previous.rename(held)
            try:
                result = send("providercheck", **check)
            finally:
                held.rename(previous)
            assert previous.read_bytes() == prior[previous]
            assert result["vault_id"] == drive and result["index"] == "0"
            assert result["engine"] == "ollama" and result["mode"] == "copy"
            report = result["report"]
            assert report["model_id"] == model and report["inputs"]["context"] == 512
            assert not report["execution"] and not report["history"]
            provider = report["provider"]
            assert provider["weight_match"] is True and provider["weight_copy_bytes"] == 0
            assert not provider["import_approved"]
            offer = result["inquiry"]
            assert set(offer) == {"id", "address"} and offer["address"] == "127.0.0.1:11434"
            assert UUID(offer["id"]).version == 7 and offer["id"] != operation
            # Never grant a provider request. Even a rejected replay with an empty
            # confirmation must see a spent token, not a still-pending inquiry.
            send("cancel")
            send("providerloaded", id=offer["id"], drive=drive, model=model, engine="ollama",
                 confirmation="", error="PLAN_USED")
            send("providercheck", **check, error="PLAN_CHANGED")
            spent(plan)
            print("Gallery isolated import, exact tag review, cancellation, stale object refusal and replay passed")
