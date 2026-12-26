"""Synthetic TLS delivery redirects. Never contact a real Hub or use credentials."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile
import threading
from https_gate import BIN, REPO, REV, tls

TOKEN = "synthetic-sentinel"
SIGNATURE = "temporary-sentinel"
ORIGIN = f"/{REPO}/resolve/{REV}/model.bin"
CDN = "https://cdn-lfs.huggingface.co/blob"


def trial(root, mode, expected, resolves, deliveries):
    payload = b"disposable payload"
    if mode == "bodygate":
        payload = b"\xef\xbb\xbf   <HTML><form>Sign in to continue</form></HTML>"
    if mode == "notice":
        payload = b"# Model card\nSome providers ask you to accept the terms before access."
    size = len(payload)
    meta = json.dumps(dict(id=REPO, sha=REV, private=False, gated=False, siblings=[
        dict(rfilename="model.bin", size=size, lfs=dict(size=size,
             sha256=hashlib.sha256(payload).hexdigest()))])).encode()
    requests, served, errors = [], [], []

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_GET(self):
            data = b""
            delivery = self.path.startswith("/blob?")
            if self.headers.get("Authorization") != (None if delivery else "Bearer "+TOKEN):
                errors.append("credential scope")
            if "Referer" in self.headers:
                errors.append("referrer")
            if self.path == f"/api/models/{REPO}/revision/{REV}?blobs=true":
                self.send_response(200)
                data = meta
            elif self.path == ORIGIN:
                requests.append(self.headers.get("Range"))
                expired = mode in ("expired", "always", "gate", "challenge", "ambiguous", "login") and (
                    len(requests) == 1 or mode == "always")
                expiry = 1600000000 if expired else 4102444800
                target = CDN + f"?Expires={expiry}&Signature={SIGNATURE}&Key-Pair-Id=fixture"
                if mode == "ambiguous":
                    target += "&Expires=4102444800"
                if mode == "login":
                    target = target.replace("/blob?", "/%6Cogin?")
                if mode == "terms-query":
                    target += "&%74erms=accept"
                if mode == "identity-query":
                    target += "&action=verify%5Fidentity"
                if mode == "prompt-query":
                    target += "&prompt=login"
                if mode == "nested-login":
                    target = target.replace("/blob?", "/%256Cogin?")
                if mode == "license-label":
                    target += "&license=custom"
                if mode == "outside":
                    target = "https://unapproved.invalid/blob"
                self.send_response(403 if mode == "gate" else 302)
                self.send_header("Location", target)
                if mode == "proxy":
                    self.send_header("Proxy-Authenticate","Basic")
                if mode == "challenge":
                    self.send_header("WWW-Authenticate", "Bearer")
            elif delivery:
                served.append(self.headers.get("Range"))
                if mode == "denied":
                    self.send_response(403)
                else:
                    self.send_response(206)
                    self.send_header("Content-Range", f"bytes 0-{size-1}/{size}")
                    self.send_header("Content-Type", "application/octet-stream")
                    data = payload
            else:
                errors.append("unexpected request")
                self.send_response(451)
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        server.socket = tls(root).wrap_socket(server.socket, server_side=True)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        vault = root/"vault"
        env = dict(HOME=str(root), RELIQUARY_HOME=str(root/"home"), HF_TOKEN=TOKEN,
                   RLQ_FIXTURE_PORT=str(server.server_port), RLQ_FIXTURE_CA=(root/"ca.pem").read_text())
        cli = [BIN, "--json", "--vault", vault]
        try:
            subprocess.run([*cli,"vault","create","--yes"],env=env,capture_output=True,check=True)
            r = subprocess.run([*cli,"save",REPO,"--revision",REV,"--use-hf-token","--yes"],
                               env=env,capture_output=True,timeout=20)
            assert not errors, (mode,errors)
            assert r.returncode == expected, (mode,r.returncode,len(requests),len(served))
            assert requests == [f"bytes=0-{size-1}"]*resolves
            assert served == [f"bytes=0-{size-1}"]*deliveries
            assert bool(list((vault/"models").rglob("model.json"))) == (expected == 0)
            for marker in (TOKEN.encode(), SIGNATURE.encode()):
                assert marker not in r.stdout+r.stderr
                for base in (vault,root/"home"):
                    assert all(marker not in f.read_bytes() for f in base.rglob("*") if f.is_file())
            print(mode, expected, len(requests), len(served), flush=True)
        finally:
            server.shutdown()
            thread.join()


if __name__ == "__main__":
    assert b"RLQ_FIXTURE_PORT" in BIN.read_bytes()
    for case in [("terms-query",10,1,0), ("identity-query",10,1,0), ("prompt-query",10,1,0),
                 ("nested-login",10,1,0), ("license-label",0,1,1), ("bodygate",10,1,1),("notice",0,1,1),("expired",0,2,1),("normal",0,1,1),("always",10,2,0),
                 ("gate",10,1,0),("challenge",10,1,0),("proxy",10,1,0),("denied",10,1,1),
                 ("ambiguous",10,1,0),("outside",10,1,0),("login",10,1,0)]:
        with tempfile.TemporaryDirectory() as tmp:
            trial(Path(tmp).resolve(), *case)
