"""Gallery runtime fetch over fixture-only loopback TLS. Never run an archive."""
from base64 import b64decode
from hashlib import sha256
from http.server import ThreadingHTTPServer
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import threading

from engine_fetch import API, ARCHIVE, ASSET, COMMIT, Handler, SOURCE, TARGET, VERSION
from engine_add import FIX, KEY, OTHER
from https_gate import tls


def exercise(root, server):
    binary = Path("target/fixture-gallery")
    assert b"RLQ_FIXTURE_PORT" in binary.read_bytes()
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root / "profile"),
               RLQ_FIXTURE_CA=(root / "ca.pem").read_text(),
               RLQ_FIXTURE_PORT=str(server.server_port))
    offline = dict(env, RELIQUARY_OFFLINE="1")
    vault, records, output = (root / name for name in ("vault", "signed", "external"))
    (records / TARGET).mkdir(parents=True)
    for name in ("source.json", "source.json.sig"):
        shutil.copyfile(FIX / "source" / name, records / name)
    shutil.copyfile(FIX / "stage/tar.json", records / TARGET / "engine.json")
    shutil.copyfile(FIX / "source/tar.sig", records / TARGET / "engine.json.sig")
    output.mkdir(mode=0o700)
    server.mode, server.metadata, server.requests = "ok", [], []
    server.records, server.output = records, output
    signer = sha256(b64decode(KEY.split(":")[1])).hexdigest()
    lookup = [API + "releases/latest", API + "git/ref/tags/" + VERSION]

    def cli(*args):
        result = subprocess.run(
            ["target/debug/rlq", "--json", "--vault", vault, *args], env=offline,
            stdin=subprocess.DEVNULL, capture_output=True, check=True, timeout=40,
        )
        return json.loads(result.stdout)["data"]

    def snapshot(folder):
        return {p: (p.stat().st_ino, p.stat().st_mtime_ns, p.stat().st_size)
                for p in folder.rglob("*")}

    def request(parent=output, resume=""):
        return dict(drive=drive, version=VERSION, key=KEY, selection=TARGET,
                    folder=str(records), output=str(parent), resume=resume)

    drive = cli("vault", "create", "--yes")["vault_id"]
    before = snapshot(root)
    disabled = subprocess.run(
        [binary], env=offline, text=True, capture_output=True, timeout=30, check=True,
        input=json.dumps(dict(op="list", drive=drive)) + "\n" +
              json.dumps(dict(op="fetchengine", **request())) + "\n",
    )
    listed, denied = map(json.loads, disabled.stdout.splitlines())
    assert "result" in listed and denied == {"error": "SOURCE_UNAVAILABLE"}
    assert snapshot(root) == before and not server.metadata and not server.requests

    with subprocess.Popen(
        [binary], env=env, text=True, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
    ) as worker:
        def send(op, error=None, **fields):
            print(json.dumps(dict(op=op, **fields)), file=worker.stdin, flush=True)
            while True:
                line = worker.stdout.readline()
                assert all(secret not in line for secret in
                           (KEY, OTHER, "private-sentinel", str(records), str(root / "profile")))
                reply = json.loads(line)
                if "event" in reply:
                    assert op == "approve" and str(root) not in line
                    continue
                if error or op not in ("list", "fetchengine"):
                    assert str(root) not in line
                assert reply.get("error") == error, (op, reply.get("error"), error)
                return reply.get("result")

        def preview(parent=output, resume=""):
            server.metadata.clear()
            server.requests.clear()
            previous = snapshot(root)
            plan = send("fetchengine", **request(parent, resume))
            assert snapshot(root) == previous and not server.requests
            assert server.metadata == lookup * 2, server.metadata
            server.metadata.clear()
            assert plan["caller"] == "desktop" and plan["vault_id"] == drive
            assert plan["version"] == 1 and plan["expires_at"] == plan["created_at"] + 1800
            assert plan["network"] and plan["trust_change"] and plan["effect"] == "costly"
            assert not any(plan[k] for k in ("permanent", "execution", "offline", "disclosure"))
            data = plan["input"]
            assert data["action"] == "fetch_engine" and data["signer"] == signer
            assert data["version"] == VERSION and data["commit"] == COMMIT
            assert data["target"] == TARGET and not data["all"]
            assert plan["destination"] == data["to"] == str(parent / ("llama-" + VERSION))
            assert data.get("resume_from", "") == resume
            assert data.get("reused_archives", []) == (["source.tar.gz"] if resume else [])
            assert plan["download_bytes"] == len(ARCHIVE) + (0 if resume else len(SOURCE))
            assert plan["peak_bytes"] > plan["download_bytes"]
            expected = {"source.tar.gz": SOURCE, TARGET + "/" + ASSET: ARCHIVE}
            expected.update({str(p.relative_to(records)): p.read_bytes()
                             for p in records.rglob("*") if p.is_file()})
            assert {f["path"]: (f["size"], f["sha256"]) for f in plan["files"]} == {
                name: (len(data), sha256(data).hexdigest()) for name, data in expected.items()}
            # Exercise the renderer against the actual serialized worker contract.
            selected = dict(drive=drive, version=VERSION, selection=TARGET,
                            signer=signer, output=str(parent), resume=resume)
            subprocess.run(["node", "--input-type=module", "-e", """
              import {fetchMatches} from './desktop/runtimes.mjs'
              import {readFileSync} from 'node:fs'
              import assert from 'node:assert/strict'
              const [p, s] = JSON.parse(readFileSync(0, 'utf8'))
              assert.ok(fetchMatches(p, s))
              for (const change of [{execution:true}, {network:false}, {caller:'cli'},
                  {download_bytes:0}, {destination:s.output}, {free_bytes:0},
                  {files:p.files.slice(1)}, {files:p.files.map(() => p.files[0])},
                  {files:p.files.map(f => ({...f,sha256:'bad'}))}])
                assert.ok(!fetchMatches({...p,...change}, s))
              for (const change of [{signer:'0'.repeat(64)}, {selection:'extended'},
                  {output:s.output+'/other'}, {resume:'../other'}, {drive:'other'}])
                assert.ok(!fetchMatches(p, {...s,...change}))
            """], input=json.dumps([plan, selected]), text=True, check=True, timeout=15)
            return plan

        def approve(plan, error=None, typed=signer):
            fields = {} if typed is None else dict(confirmation=typed)
            result = send("approve", hash=plan["plan_hash"], error=error, **fields)
            calls = server.metadata.copy(), server.requests.copy()
            send("approve", hash=plan["plan_hash"], confirmation=signer, error="PLAN_USED")
            assert calls == (server.metadata, server.requests)
            assert not (vault / "engines").exists()
            if not error:
                assert set(result) == {"operation_id", "vault_id", "model_id", "reused_bytes"}
                assert result["model_id"] is None
                assert result["operation_id"] == plan["plan_id"] and result["vault_id"] == drive
                assert result["reused_bytes"] == (len(SOURCE) if plan["input"].get("resume_from") else 0)
            return result

        def quiet():
            assert not server.metadata and not server.requests
            assert not list(output.iterdir())

        send("list", drive=drive)
        send("engines", drive=drive)
        for field in request():
            send("fetchengine", error="INVALID_INPUT", **{k: v for k, v in request().items() if k != field})
        for bad in (dict(drive=str(vault)), dict(version="latest"), dict(selection=""),
                    dict(selection="linux-x64-cudart"), dict(folder="relative"),
                    dict(output="relative"), dict(output=str(records)), dict(output=str(vault)),
                    dict(resume="../stage"), dict(resume=".fetch-no.partial"), dict(resume=None),
                    dict(target=TARGET), dict(confirmation=signer)):
            send("fetchengine", error="INVALID_INPUT", **dict(request(), **bad))
        for key in (OTHER, "bad"):
            send("fetchengine", error="IDENTITY_UNCONFIRMED", **dict(request(), key=key))
        for missing in ("standard", "extended"):
            send("fetchengine", error="DAMAGED", **dict(request(), selection=missing))
        quiet()
        assert snapshot(root) == before

        for typed in (None, signer[:12], signer.upper()):
            approve(preview(), "SOURCE_RESTRICTED", typed)
            quiet()
        plan = preview()
        send("cancel")
        approve(plan, "PLAN_USED")
        quiet()
        plan = preview()
        send("approve", hash="0" * 64, confirmation=signer, error="PLAN_CHANGED")
        approve(plan, "PLAN_USED")
        quiet()
        plan = preview()
        send("engines", drive=drive)
        approve(plan, "PLAN_USED")
        quiet()
        plan = preview()
        record = records / TARGET / "engine.json"
        replacement = root / "replacement"
        shutil.copy2(record, replacement)
        replacement.replace(record)
        approve(plan, "PLAN_CHANGED")
        quiet()
        plan = preview()
        (output / ".reliquary").mkdir()
        approve(plan, "PLAN_CHANGED")
        (output / ".reliquary").rmdir()
        quiet()
        plan = preview()
        server.mode = "mismatch"
        approve(plan, "ALTERED")
        assert server.metadata == lookup and not server.requests and not list(output.iterdir())
        server.mode = "ok"
        plan = preview()
        approve(plan)
        assert server.requests == ["source", "github", "delivery"]
        dest = Path(plan["destination"])
        assert (dest / TARGET / ASSET).read_bytes() == ARCHIVE
        assert (dest / "source.tar.gz").read_bytes() == SOURCE
        assert all(not p.stat().st_mode & 0o177 for p in dest.rglob("*") if p.is_file())
        server.metadata.clear()
        server.requests.clear()
        send("fetchengine", error="PLAN_CHANGED", **request())
        assert not server.metadata and not server.requests

        # Installation is a different offline plan. A fetch approval cannot install it.
        install = send("addengine", drive=drive, version=VERSION, folder=str(dest),
                       key=KEY, selection=TARGET)
        assert install["offline"] and install["input"]["action"] == "add_engine"
        approve(plan, "PLAN_CHANGED")
        assert not server.metadata and not server.requests
        assert cli("engines", "add", VERSION, "--from", dest, "--target", TARGET,
                   "--verify-key", KEY, "--dry-run")["files"] == install["files"]
        assert not (vault / "engines").exists()

        # Refuse delivery after a complete source download. Resume into a fresh
        # stage, preserving the original partial and skipping only verified bytes.
        retry = root / "retry"
        retry.mkdir(mode=0o700)
        server.output = retry
        server.mode = "gate"
        failed = preview(retry)
        approve(failed, "SOURCE_RESTRICTED")
        assert server.requests == ["source", "github", "delivery"]
        partial, = retry.iterdir()
        assert partial.name == ".fetch-" + failed["plan_id"] + ".partial"
        assert (partial / "source.tar.gz").read_bytes() == SOURCE
        server.mode = "ok"
        server.requests.clear()
        server.metadata.clear()
        for name in (str(partial), "../" + partial.name):
            send("fetchengine", error="INVALID_INPUT", **request(retry, name))
        assert not server.requests and not server.metadata
        resumed = preview(retry, partial.name)
        original = partial / "source.tar.gz"
        shutil.copy2(original, replacement)
        replacement.replace(original)
        approve(resumed, "PLAN_CHANGED")
        assert not server.metadata and not server.requests
        untouched = snapshot(partial)
        resumed = preview(retry, partial.name)
        assert resumed["copy_bytes"] == failed["copy_bytes"] + len(SOURCE)
        approve(resumed)
        assert server.requests == ["github", "delivery"] and snapshot(partial) == untouched
        assert (Path(resumed["destination"]) / TARGET / ASSET).read_bytes() == ARCHIVE
        assert (Path(resumed["destination"]) / "source.tar.gz").read_bytes() == SOURCE
        worker.stdin.close()
        assert worker.wait(timeout=10) == 0


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Run with assertions enabled")
    with tempfile.TemporaryDirectory() as tmp, ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        root = Path(tmp).resolve()
        server.socket = tls(root).wrap_socket(server.socket, server_side=True)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            exercise(root, server)
        finally:
            server.shutdown()
    print("Gallery signed runtime review, separate download and verified resume passed")
