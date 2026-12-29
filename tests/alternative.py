"""F04. Explicit, separate alternate archive with fresh receipt and Hub evidence."""
import argparse
import datetime
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import subprocess
import tempfile
import threading
from https_gate import BIN, REPO, REV, tls


def run(root, gallery=False, native=False):
    data = b"public test archive" * 999
    digest = hashlib.sha256(data).hexdigest()
    mode = "missing"
    contacts = []
    requests = []
    credentials = []
    file = "group/model.bin"
    link = "https://fixture.invalid/separate/model.bin"

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_GET(self):
            self.reply()

        def do_HEAD(self):
            self.reply()

        def reply(self):
            credentials.extend(h for h in ["Authorization", "Proxy-Authorization", "Cookie", "Referer"]
                               if h in self.headers)
            assert not credentials
            requests.append((self.command, self.path))
            if self.path == f"/api/models/{REPO}/revision/{REV}?blobs=true":
                content = json.dumps(dict(id=REPO,sha=REV,private=False,gated=mode=="gated" or (mode in ("late","retrygate","rangegate") and "GET" in contacts),
                    siblings=[dict(rfilename=file, size=len(data),
                    lfs=dict(sha256=digest,size=len(data)))])).encode()
                self.send_response(200)
            elif self.path == f"/{REPO}/resolve/{REV}/{file}":
                assert self.command == "HEAD"
                content = b""
                self.send_response(int(mode) if mode.isnumeric() else 404)
                if mode == "proxy":
                    self.send_header("Proxy-Authenticate","Basic")
                    self.send_header("X-Error-Code","EntryNotFound")
                elif mode == "ambiguous":
                    self.send_header("WWW-Authenticate", "Bearer")
                elif mode == "terms":
                    self.send_header("X-Error-Message", "terms")
                elif mode == "hidden":
                    self.send_header("X-Error-Code", "RepoNotFound")
                elif mode == "redirect":
                    self.send_header("Location", "https://fixture.invalid/login")
                elif not mode.isnumeric():
                    self.send_header("X-Error-Code", "EntryNotFound")
            else:
                assert self.path == "/separate/model.bin"
                contacts.append(self.command)
                if mode in ("retrygate","rangegate") and self.command=="GET" and contacts.count("GET")==1:
                    assert ("Range" in self.headers)==(mode=="rangegate")
                    self.send_response(503)
                    self.end_headers()
                    return
                content = data if mode not in ("bad","late") else bytes(len(data))
                self.send_response(200)
                self.send_header("Content-Type", "application/octet-stream")
                if mode=="rangegate":
                    self.send_header("ETag",'"original"')
                    self.send_header("Accept-Ranges","bytes")
            self.send_header("Content-Length", str(len(content)))
            self.end_headers()
            if self.command == "GET":
                self.wfile.write(content)

    with ThreadingHTTPServer(("127.0.0.1",0),Handler) as server:
        server.socket=tls(root).wrap_socket(server.socket,server_side=True)
        thread=threading.Thread(target=server.serve_forever,daemon=True)
        thread.start()
        vault=root/"vault"
        env=dict(HOME=str(root),RELIQUARY_HOME=str(root/"state"),HF_TOKEN="synthetic-sentinel",
                 RLQ_FIXTURE_PORT=str(server.server_port),RLQ_FIXTURE_CA=(root/"ca.pem").read_text())

        def exercise_ui(window):
            nonlocal mode
            mode = "missing"
            contacts.clear()
            requests.clear()
            folder = root / ("native" if window else "worker")
            folder.mkdir()
            vault = folder / "Travel"
            settings = dict(env, RELIQUARY_HOME=str(folder / "state"))
            binary = Path("target/fixture-gallery")
            assert b"RLQ_FIXTURE_PORT" in binary.read_bytes()
            original = dict(repo=REPO, revision=REV, path=file)
            fields = dict(original, sha256=digest, url=link)
            with subprocess.Popen([binary], env=settings, stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE, text=True) as worker:
                def send(op, error=None, **args):
                    print(json.dumps(dict(op=op, **args)), file=worker.stdin, flush=True)
                    while True:
                        line = worker.stdout.readline()
                        assert line and "synthetic-sentinel" not in line
                        reply = json.loads(line)
                        if "event" not in reply:
                            assert reply.get("error") == error, (mode, op, reply)
                            return reply.get("result")

                def approve(plan, error=None):
                    return send("approve", hash=plan["plan_hash"], error=error)

                def preview(**controls):
                    before = len(contacts)
                    plan = send("alternative", **fields, **controls)
                    assert contacts[before:] and set(contacts[before:]) == {"HEAD"}
                    assert plan["caller"] == "desktop" and plan["vault_id"] == drive
                    assert plan["network"] and not plan["offline"] and not plan["execution"]
                    assert plan["download_bytes"] == plan["web_retry_bytes"] == len(data)
                    entry = plan["input"]
                    assert entry["action"] == "web" and entry["alternative"] == original
                    assert entry["sha256"] == digest and entry["file"] == "model.bin"
                    assert entry["source_digest"] == hashlib.sha256(link.encode()).hexdigest()
                    assert link not in json.dumps(plan)
                    assert all(entry[k] == v for k, v in controls.items())
                    return plan

                drive = approve(send("create", folder=str(folder), name="Travel"))["vault_id"]
                assert send("list")["collection"]["id"] == drive and not requests
                if not window:
                    for key in fields:
                        send("alternative", error="INVALID_INPUT",
                             **{k: v for k, v in fields.items() if k != key})
                    send("alternative", **fields, use_hf_token=True, error="INVALID_INPUT")
                    send("direct", **fields, error="INVALID_INPUT")
                    for invalid in (dict(revision="main"), dict(path="group/other.bin"),
                                    dict(path="../model.bin"), dict(sha256="unknown"),
                                    dict(limit=None), dict(between=None), dict(limit="0MB/s"),
                                    dict(between="10:00-10:00"), dict(drive=drive)):
                        send("alternative", **dict(fields, **invalid), error="INVALID_INPUT")
                    assert not requests
                    send("alternative", **dict(fields, sha256="0"*64), error="PLAN_CHANGED")
                    for mode in ("ambiguous", "gated", "terms", "redirect", "404"):
                        send("alternative", **fields, error="SOURCE_RESTRICTED")
                    assert not contacts
                    mode = "rangegate"
                    now = datetime.datetime.now()
                    start = (now - datetime.timedelta(hours=2)).strftime("%H:%M")
                    end = (now + datetime.timedelta(hours=2)).strftime("%H:%M")
                    plan = preview(limit="3MB/s", between=f"{start}-{end}")
                    before = len(requests)
                    send("cancel")
                    approve(plan, "PLAN_USED")
                    assert len(requests) == before
                    mode = "missing"
                    plan = preview()
                    before = len(requests)
                    send("list", drive=drive)
                    approve(plan, "PLAN_USED")
                    assert len(requests) == before
                    plan = preview()
                    send("approve", hash="0"*64, error="PLAN_CHANGED")
                    approve(plan, "PLAN_USED")
                    plan = preview()
                    contacts.clear()
                    mode = "gated"
                    approve(plan, "SOURCE_RESTRICTED")
                    approve(plan, "PLAN_USED")
                    assert not contacts
                    for mode in ("late", "retrygate", "rangegate"):
                        approve(preview(), "SOURCE_RESTRICTED")
                        assert contacts.count("GET") == 1 and contacts[-1] == "GET"
                        contacts.clear()
                    mode = "bad"
                    approve(preview(), "DAMAGED")
                    assert contacts.count("GET") == 2
                    assert not list((vault/"models").iterdir())
                    contacts.clear()
                    mode = "410"
                    plan = preview()
                    receipt = approve(plan)
                    before = len(requests)
                    approve(plan, "PLAN_USED")
                    assert receipt["vault_id"] == drive and receipt["operation_id"] == plan["plan_id"]
                    model = receipt["model_id"]
                    assert model != plan["plan_id"]
                    (saved,) = send("list", drive=drive)["collection"]["models"]
                    assert saved["id"] == model and saved["confirmed"]
                    assert send("inspect", model=model)["scan"]["intact"]
                    assert send("runcheck", drive=drive, model=model)["report"]["status"] == "archive_only"
                    assert len(requests) == before
                worker.stdin.close()
                assert worker.wait(timeout=10) == 0
            if window:
                from gallery_host import compile_host
                compile_host(folder, settings)
                host_env = {**os.environ, **settings}
                host_env.pop("RELIQUARY_OFFLINE", None)
                subprocess.run([folder / "preview", folder, "--alternative", json.dumps(fields)],
                               env=host_env, timeout=90, check=True)
            assert contacts.count("GET") == 1 and not credentials
            (manifest,) = (vault / "models").glob("*/*/model.json")
            assert (manifest.parent / "files/model.bin").read_bytes() == data
            source = json.loads(manifest.read_bytes())["source"]
            assert source["kind"] == "web"
            assert all(source.get(key) is None for key in ("repo", "revision", "requested"))
            assert link.encode() not in manifest.read_bytes()
            print("F04 separate archive passed in", "native gallery" if window else "gallery worker")

        def invoke(*args,status=0):
            r=subprocess.run([BIN,"--json","--vault",vault,*args],env=env,
                             timeout=20,capture_output=True)
            assert b"synthetic-sentinel" not in r.stdout+r.stderr
            assert r.stdout, (mode, r.returncode, r.stderr[:250])
            result=json.loads(r.stdout)
            assert r.returncode==status, (mode,r.returncode,result.get("error",{}).get("code"))
            return result.get("data")
        try:
            if gallery or native:
                if gallery:
                    exercise_ui(False)
                if native:
                    exercise_ui(True)
                return
            assert b"RLQ_FIXTURE_PORT" in BIN.read_bytes()
            invoke("vault","create","--yes")
            args=["save",link,"--name","alternate",
                  "--alternative-for",REPO,"--revision",REV,"--include",file,"--sha256",digest]
            invoke(*args,"--offline","--yes",status=5)
            invoke(*args,"--use-hf-token","--yes",status=2)
            invoke(*args[:-1],"0"*64,"--yes",status=4)
            for mode in ["proxy","407","401","403","451","gated","ambiguous","terms","hidden","redirect"]:
                invoke(*args,"--yes",status=10)
                assert not contacts, mode
            assert not contacts
            mode="missing"
            invoke(*args,status=4)
            plan=invoke(*args,"--dry-run")
            assert plan["input"]["alternative"]["repo"]==REPO
            assert set(contacts)=={"HEAD"}
            saved=root/"plan"
            saved.write_text(json.dumps(plan))
            contacts.clear()
            mode="gated"
            invoke("--apply-plan",saved,"--yes",*args,status=10)
            assert not contacts
            mode="late"
            invoke("--apply-plan",saved,"--yes",*args,status=10)
            assert contacts.count("GET")==1 and contacts[-1]=="GET"
            contacts.clear()
            for mode in ("retrygate","rangegate"):
                invoke(*args,"--yes",status=10)
                assert contacts.count("GET")==1 and contacts[-1]=="GET"
                contacts.clear()
            mode="bad"
            plan=invoke(*args,"--dry-run")
            assert plan["web_retry_bytes"]==len(data)
            saved.write_text(json.dumps(plan))
            invoke("--apply-plan",saved,"--yes",*args,status=6)
            assert not list((vault/"models").iterdir())
            assert contacts.count("GET")==2
            mode="410"
            invoke(*args,"--yes")
            version,=(vault/"models/alternate").iterdir()
            assert (version/"files/model.bin").read_bytes()==data
            assert json.loads((version/"model.json").read_bytes())["source"]["kind"]=="web"
            print("Gates, separate approval, live recheck, mismatch refusal and independent archive OK")
        finally:
            server.shutdown()
            thread.join()


if __name__=="__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--gallery", action="store_true", help="Exercise the gallery worker")
    parser.add_argument("--native", action="store_true", help="Exercise the native Mac gallery")
    options = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        run(Path(tmp).resolve(), options.gallery, options.native)
