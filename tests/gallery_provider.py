"""Provider comparisons over inert local GGUF data. No service or runtime is started."""
from hashlib import sha256
import json
from pathlib import Path
import shutil
import subprocess
import tempfile

from local_chat import weights


def write_ollama(root, payload):
    item = "manifests/registry.example/user/sample/latest"
    manifest = root / item
    manifest.parent.mkdir(parents=True, exist_ok=True)
    (root / "blobs").mkdir(exist_ok=True)

    def blob(media, payload):
        digest = sha256(payload).hexdigest()
        (root / "blobs" / ("sha256-" + digest)).write_bytes(payload)
        return dict(mediaType=media, digest="sha256:" + digest, size=len(payload))

    config = blob("application/vnd.oci.image.config.v1+json", b"{}")
    layer = blob("application/vnd.ollama.image.model", payload)
    manifest.write_text(json.dumps(dict(schemaVersion=2, config=config, layers=[layer])))
    return item


def exercise(root):
    vault, home = root / "vault", root / "state"
    env = dict(HOME=str(root), RELIQUARY_HOME=str(home), RELIQUARY_OFFLINE="1")

    def cli(path, *args):
        result = subprocess.run(
            ["target/debug/rlq", "--json", "--vault", path, *args], env=env,
            stdin=subprocess.DEVNULL, capture_output=True, timeout=45,
        )
        assert result.returncode == 0, (args[:2], result.returncode, result.stdout[:240])
        return json.loads(result.stdout)["data"]

    def snapshot():
        return {p: (p.lstat().st_ino, p.lstat().st_mtime_ns) for p in root.rglob("*")}

    drive = cli(vault, "vault", "create", "--yes")["vault_id"]
    travel = root / "Travel Drive 資料"
    other = cli(travel, "vault", "create", "--yes")["vault_id"]
    sample = root / "sample"
    sample.mkdir()
    data = weights()
    (sample / "model.gguf").write_bytes(data)
    model = cli(vault, "add", sample, "--source", "folder-chat", "--yes")["model_id"]
    archive = cli(vault, "add", sample, "--yes")["model_id"]
    lm = root / "external"
    folder = lm / "publisher" / "private-model"
    folder.mkdir(parents=True)
    weight = folder / "private-name.gguf"
    weight.write_bytes(data)
    ollama = root / "ollama"
    item = write_ollama(ollama, data)
    with subprocess.Popen(
        ["target/debug/examples/gallery"], env=env, text=True,
        stdin=subprocess.PIPE, stdout=subprocess.PIPE,
    ) as worker:
        def send(op, error=None, **fields):
            before = snapshot()
            print(json.dumps(dict(op=op, **fields)), file=worker.stdin, flush=True)
            line = worker.stdout.readline()
            if op in ("providercheck", "lmstudiofolder", "ollamahints") or error:
                assert all(secret not in line for secret in
                           (str(root), item, "private-name", "private-model", "private-sibling"))
            reply = json.loads(line)
            assert "event" not in reply and reply.get("error") == error, (op, reply.get("error"), error)
            assert snapshot() == before
            return reply.get("result")

        def discover(engine="lmstudio"):
            path = lm if engine == "lmstudio" else ollama
            row, = send("discover", kind=engine, folder=str(path))["candidates"]
            assert row == dict(source=engine, folder=str(folder if engine == "lmstudio" else ollama),
                               verified=False, item=None if engine == "lmstudio" else item)

        def review(engine, mode="copy", compare=False, selected=model):
            fields = dict(drive=drive, model=selected, engine=engine, mode=mode, context=512)
            args = ["run", selected, "--dry-run", "--no-history", "--engine", engine, "--context", "512"]
            if mode == "connected":
                args.append("--connected-drive")
            if compare:
                discover(engine)
                fields["index"] = "0"
                args += ["--provider-folder", folder if engine == "lmstudio" else ollama]
                if engine == "ollama":
                    args += ["--provider-item", item]
            before = snapshot()
            expected = cli(vault, *args)
            assert before == snapshot()
            result = send("providercheck", **fields)
            assert result == dict(vault_id=drive, engine=engine, mode=mode, index=fields.get("index"), report=expected)
            assert not expected["execution"] and not expected["history"]
            if expected["provider"]:
                assert not expected["provider"]["import_approved"]
                if engine == "lmstudio":
                    assert expected["provider"]["lmstudio"] == dict(
                        repository="reliquary/" + selected, mode=mode, source_sha256=sha256(data).hexdigest(),
                        compared_sha256=sha256(weight.read_bytes()).hexdigest() if compare else None)
                else:
                    assert "lmstudio" not in expected["provider"]
            subprocess.run(["node", "--input-type=module", "-e", """
                import {providerMatches} from './desktop/run-check.mjs'
                import {readFileSync} from 'node:fs'
                import {strictEqual} from 'node:assert'
                const [result, fields] = JSON.parse(readFileSync(0))
                strictEqual(providerMatches(result, fields), true)
            """], input=json.dumps([result, fields]), text=True, check=True, timeout=10)
            if compare:
                send("providercheck", error="PLAN_CHANGED", **fields)
            return expected["provider"]

        base = dict(drive=drive, model=model, engine="lmstudio", mode="copy")
        direct = dict(drive=drive, model=model, mode="copy", folder=str(folder))

        def exact_folder(mode, *, match, context=None):
            fields = dict(direct, mode=mode)
            args = ["run", model, "--dry-run", "--no-history", "--engine", "lmstudio",
                    "--provider-folder", folder]
            if mode == "connected":
                args.append("--connected-drive")
            if context is not None:
                fields["context"] = context
                args += ["--context", str(context)]
            before = snapshot()
            expected = cli(vault, *args)
            assert snapshot() == before
            result = send("lmstudiofolder", **fields)
            assert result == dict(vault_id=drive, engine="lmstudio", mode=mode, index="0", report=expected)
            assert not expected["execution"] and not expected["history"]
            provider = expected["provider"]
            assert provider["weight_match"] is match and not provider["import_approved"]
            assert provider["lmstudio"] == dict(repository="reliquary/" + model, mode=mode,
                source_sha256=sha256(data).hexdigest(), compared_sha256=sha256(weight.read_bytes()).hexdigest())

        send("providercheck", **base, error="NOT_FOUND")
        send("lmstudiofolder", **direct, error="NOT_FOUND")
        assert send("list", drive=drive)["collection"]["id"] == drive
        for key in direct:
            send("lmstudiofolder", error="INVALID_INPUT", **{k: v for k, v in direct.items() if k != key})
        for change in (dict(mode="other"), dict(model="sample"), dict(drive=str(vault)),
                       dict(context=None), dict(context=0), dict(context="512"), dict(context=4097),
                       dict(folder=None), dict(folder=str(vault)), dict(folder=str(home)),
                       dict(index="0"), dict(item=item), dict(engine="lmstudio"), dict(port=1234),
                       dict(prompt="hello"), dict(execution=True), dict(approve="yes")):
            send("lmstudiofolder", **dict(direct, **change), error="INVALID_INPUT")
        send("lmstudiofolder", **dict(direct, drive=other), error="PLAN_CHANGED")
        send("lmstudiofolder", **dict(direct, model=other), error="NOT_FOUND")
        # Choosing one model directory must bypass discovery entirely.
        # A malformed sibling cannot spoil the match or be returned as an option.
        discover()
        sibling = folder.parent / "private-sibling"
        sibling.mkdir()
        broken = sibling / "invalid.gguf"
        broken.write_bytes(b"not a model")
        exact_folder("copy", match=True)
        send("providercheck", index="0", error="PLAN_CHANGED", **base)
        exact_folder("connected", match=True, context=512)
        send("import", index="0", error="PLAN_CHANGED")
        send("lmstudiofolder", **dict(direct, folder=str(sibling)), error="CHECK_INCOMPLETE")
        broken.unlink()
        sibling.rmdir()
        for change in (dict(drive=str(vault)), dict(model="sample"), dict(engine="hf_cache"),
                       dict(mode="other"), dict(engine="ollama", mode="connected"),
                       dict(context=None), dict(context=0), dict(context="512"), dict(context=4097),
                       dict(folder=str(folder)), dict(item=item), dict(port=1234), dict(prompt="hello"),
                       dict(execution="true"), dict(approve="yes")):
            send("providercheck", error="INVALID_INPUT", **dict(base, **change))
        send("providercheck", error="PLAN_CHANGED", **dict(base, drive=other))
        send("providercheck", error="NOT_FOUND", **dict(base, model=other))
        for index in (None, 0, "", "+0", "-1", " 0", "00", "0.0", "0" * 100):
            discover()
            send("providercheck", index=index, error="INVALID_INPUT", **base)
            send("providercheck", index="0", error="PLAN_CHANGED", **base)
        discover()
        send("providercheck", index="1", error="PLAN_CHANGED", **base)
        discover()
        send("providercheck", index="0", error="PLAN_CHANGED", **dict(base, engine="ollama"))
        discover()
        send("list", drive=other)
        send("list", drive=drive)
        send("providercheck", index="0", error="PLAN_CHANGED", **base)
        discover()
        folder.rename(root / "original")
        shutil.copytree(root / "original", folder)
        send("providercheck", index="0", error="PLAN_CHANGED", **base)
        # The same discovery list is used for separately approved imports.
        # Swapping the folder after review must also stop a pending copy.
        discover()
        pending = send("import", index="0")
        folder.rename(root / "reviewed")
        shutil.copytree(root / "reviewed", folder)
        send("approve", hash=pending["plan_hash"], error="PLAN_CHANGED")
        send("approve", hash=pending["plan_hash"], error="PLAN_USED")
        assert len(send("list", drive=drive)["collection"]["models"]) == 2
        plan = send("rememberfit")
        assert review("lmstudio")["weight_copy_bytes"] == len(data)
        send("approve", hash=plan["plan_hash"], error="PLAN_USED")
        linked = review("lmstudio", "connected")
        assert linked["requires_drive"] and linked["weight_copy_bytes"] == 0
        assert review("lmstudio", selected=archive) is None
        for engine in ("lmstudio", "ollama"):
            matched = review(engine, compare=True)
            assert matched["weight_match"] is True and matched["weight_copy_bytes"] == 0
        assert review("lmstudio", "connected", compare=True)["weight_match"] is True
        weight.write_bytes(data[:-1] + b"x")
        exact_folder("copy", match=False, context=512)
        send("providercheck", index="0", error="PLAN_CHANGED", **base)
        exact_folder("connected", match=False)
        send("import", index="0", error="PLAN_CHANGED")
        write_ollama(ollama, b"other")
        for engine in ("lmstudio", "ollama"):
            mismatch = review(engine, compare=True)
            assert mismatch["weight_match"] is False and mismatch["weight_copy_bytes"] == len(data)
        (ollama / "blobs" / ("sha256-" + sha256(b"other").hexdigest())).write_bytes(b"bad")
        discover("ollama")
        send("providercheck", index="0", error="CHECK_INCOMPLETE", **dict(base, engine="ollama"))
        send("providercheck", index="0", error="PLAN_CHANGED", **dict(base, engine="ollama"))
        # A folder lookup must give the same full, read-only comparison as
        # selecting the exact receipt manually. Never accept a hint as proof.
        def lookup_args():
            yield ["run", model, "--engine", "ollama"]
            for operation in ("load", "unload"):
                yield ["ollama-memory", operation, model, "--context", "512"]

        def refuse_lookup(commands, *, unresolved=False):
            before = snapshot()
            for command in commands:
                rejected = subprocess.run(
                    ["target/debug/rlq", "--json", "--vault", vault, *command,
                     "--provider-folder", ollama, "--find-copy", "--dry-run"],
                    env=env, stdin=subprocess.DEVNULL, capture_output=True, timeout=45,
                )
                assert rejected.returncode != 0, command[:2]
                if unresolved:
                    reply = json.loads(rejected.stdout)
                    assert rejected.returncode == 4 and not reply["ok"]
                    assert reply["action"] == command[0] and reply["error"]["code"] == "OLLAMA_COPY_UNRESOLVED"
                    assert "--for-model" in reply["error"]["next"][0]
                assert str(root).encode() not in rejected.stdout + rejected.stderr
            assert snapshot() == before

        # Manifest suggestions are not verification. A matching declaration
        # with a damaged blob must still fail the full comparison.
        tag = "manifests/registry.ollama.ai/reliquary/0193a000-1111-7000-8000-1111ccdd5678/latest"
        canonical = ollama / tag
        canonical.parent.mkdir(parents=True)
        (ollama / item).unlink()
        refuse_lookup(lookup_args())  # Empty manifest tree.
        ordinary = ollama / write_ollama(ollama, data)
        refuse_lookup(lookup_args())  # Matching ordinary tag, no Reliquary receipt.
        ordinary.replace(canonical)
        before = snapshot()
        for command in lookup_args():
            flags = [*command, "--provider-folder", ollama, "--dry-run"]
            checked = cli(vault, *flags, "--find-copy")
            assert checked == cli(vault, *flags, "--provider-item", tag)
            assert checked["model_id"] == model and not checked["execution"] and not checked["history"]
            assert checked["inputs"]["weight_bytes"] == len(data)
            if command[0] == "ollama-memory":
                assert checked["inputs"]["context"] == 512
            provider = checked["provider"]
            assert provider["weight_match"] is True and provider["weight_copy_bytes"] == 0
            assert not provider["import_approved"] and str(root) not in json.dumps(checked)
        assert snapshot() == before
        refuse_lookup([["run", model, "--engine", "lmstudio"]])
        refuse_lookup([cmd + ["--provider-item", tag] for cmd in lookup_args()])
        duplicate = ollama / tag.replace("1111ccdd5678", "1111ccdd1234")
        duplicate.parent.mkdir(parents=True)
        duplicate.write_bytes(canonical.read_bytes())
        refuse_lookup(lookup_args(), unresolved=True)  # Even byte-identical imports have distinct tags.
        duplicate.write_bytes(b"bad")
        query = ["add", ollama, "--discover", "--source", "ollama", "--for-model", model]
        partial = cli(vault, *query)
        assert partial["partial"] and [c["item"] for c in partial["candidates"]] == [tag]
        refuse_lookup(lookup_args(), unresolved=True)  # A single match in an incomplete search is ambiguous.
        duplicate.unlink()
        duplicate.parent.rmdir()
        blob = ollama / "blobs" / ("sha256-" + sha256(data).hexdigest())
        blob.write_bytes(data[:-1] + bytes([data[-1] ^ 1]))
        refuse_lookup(lookup_args())  # Even a same-length substitution must fail.
        blob.write_bytes(b"changed")
        hints = dict(drive=drive, model=model)
        send("ollamahints", error="PLAN_CHANGED", **hints)
        discover()
        send("ollamahints", error="PLAN_CHANGED", **hints)
        send("discover", kind="ollama", folder=str(ollama))
        send("ollamahints", error="INVALID_INPUT", folder=str(ollama), **hints)
        send("discover", kind="ollama", folder=str(ollama))
        assert send("ollamahints", **hints) == dict(**hints, count=1, indices=[0], partial=False)
        before = snapshot()
        result = cli(vault, *query)
        assert result == dict(possible_copies_for=model, partial=False, unavailable=[], candidates=[
            dict(source="ollama", folder=str(ollama), item=tag, verified=False)])
        for invalid in [query + ["--yes"], query + ["--item", tag],
                        ["add", ollama, "--source", "ollama", "--for-model", model],
                        ["add", lm, "--discover", "--source", "lmstudio", "--for-model", model]]:
            rejected = subprocess.run(["target/debug/rlq", "--json", "--vault", vault, *invalid],
                                      env=env, stdin=subprocess.DEVNULL, capture_output=True, timeout=30)
            assert rejected.returncode != 0
        assert snapshot() == before
        send("providercheck", index="0", error="CHECK_INCOMPLETE", **dict(base, engine="ollama"))
        # A tag beyond the bounded search is still available for manual
        # selection. Incomplete searches never report exhaustive coverage.
        capped = root / "large-library"
        for n in range(257):
            leaf = capped / tag.replace("1111ccdd5678", f"{n:012x}")
            leaf.parent.mkdir(parents=True)
            leaf.write_bytes(canonical.read_bytes())
        before = snapshot()
        result = cli(vault, "add", capped, *query[2:])
        assert result["partial"] and len(result["candidates"]) == 256
        assert all(row["verified"] is False for row in result["candidates"])
        assert len(send("discover", kind="ollama", folder=str(capped))["candidates"]) == 257
        assert snapshot() == before
        canonical.write_bytes(b"bad")
        assert cli(vault, *query) == dict(possible_copies_for=model, partial=True, unavailable=[], candidates=[])
        send("discover", kind="ollama", folder=str(ollama))
        assert send("ollamahints", **hints) == dict(**hints, count=1, indices=[], partial=True)
        send("discover", kind="ollama", folder=str(ollama))
        ollama.rename(root / "detached-library")
        shutil.copytree(root / "detached-library", ollama)
        send("ollamahints", error="PLAN_CHANGED", **hints)
        vault.rename(root / "detached")
        shutil.copytree(root / "detached", vault)
        send("providercheck", error="PLAN_CHANGED", **base)
        send("lmstudiofolder", error="PLAN_CHANGED", **direct)
        worker.stdin.close()
        assert worker.wait(timeout=10) == 0
    saved = cli(travel, "add", sample, "--source", "folder-chat", "--yes")["model_id"]
    before = snapshot()
    estimate = cli(travel, "run", saved, "--dry-run", "--engine", "lmstudio")
    assert snapshot() == before and "Travel Drive" not in json.dumps(estimate)
    assert estimate["provider"]["lmstudio"]["repository"] == "reliquary/" + saved


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve())
    print("Gallery offline provider comparison, CLI parity, candidate lifetime and drive binding passed")
