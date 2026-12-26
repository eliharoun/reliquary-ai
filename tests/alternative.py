"""F04. Explicit, separate alternate archive with fresh receipt and Hub evidence."""
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import subprocess
import tempfile
import threading
from https_gate import BIN, REPO, REV, tls


def run(root):
    data = b"public test archive" * 999
    digest = hashlib.sha256(data).hexdigest()
    mode = "missing"
    contacts = []
    file = "group/model.bin"

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_GET(self):
            self.reply()

        def do_HEAD(self):
            self.reply()

        def reply(self):
            assert not any(h in self.headers for h in ["Authorization", "Cookie", "Referer"])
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
        def invoke(*args,status=0):
            r=subprocess.run([BIN,"--json","--vault",vault,*args],env=env,
                             timeout=20,capture_output=True)
            assert b"synthetic-sentinel" not in r.stdout+r.stderr
            assert r.stdout, (mode, r.returncode, r.stderr[:250])
            result=json.loads(r.stdout)
            assert r.returncode==status, (mode,r.returncode,result.get("error",{}).get("code"))
            return result.get("data")
        try:
            invoke("vault","create","--yes")
            args=["save","https://fixture.invalid/separate/model.bin","--name","alternate",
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
    assert b"RLQ_FIXTURE_PORT" in BIN.read_bytes()
    with tempfile.TemporaryDirectory() as tmp:
        run(Path(tmp).resolve())
