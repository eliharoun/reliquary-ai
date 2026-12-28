"""Repair damaged staged ranges with other complete checkpoints on both sides."""
from hashlib import sha256
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import json
import subprocess
import tempfile
import threading
from https_gate import BIN, REPO, REV, tls

BLOCK = 8 << 20
DATA = b"a"*BLOCK + b"b"*BLOCK + b"c"*BLOCK + b"last"
DIGEST = sha256(DATA).hexdigest()


def exercise(root, direct, index):
    requests = []
    mode = "cut"
    class Origin(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_HEAD(self):
            self.send_response(200)
            self.send_header("Accept-Ranges", "bytes")
            self.headers_for(len(DATA))

        def headers_for(self, size):
            self.send_header("Content-Type", "application/octet-stream")
            self.send_header("Content-Length", str(size))
            self.send_header("ETag", '"v1"')
            self.end_headers()

        def do_GET(self):
            if self.path.startswith("/api/models/"):
                body = json.dumps(dict(id=REPO, sha=REV, private=False, gated=False, siblings=[
                    dict(rfilename="model.bin", size=len(DATA),
                         lfs=dict(size=len(DATA), sha256=DIGEST))])).encode()
                self.send_response(200)
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)
                return
            raw = self.headers.get("Range")
            requests.append(raw)
            if not raw:
                self.send_error(403)
                return
            start, end = map(int, raw.removeprefix("bytes=").split("-"))
            if mode == "deny" or (mode == "cut" and start >= 3*BLOCK):
                self.send_error(403)
                return
            if mode == "mismatch" and raw != f"bytes={BLOCK}-{2*BLOCK-1}":
                self.send_error(403)
                return
            self.send_response(206)
            self.send_header("Content-Range", f"bytes {start}-{end}/{len(DATA)}")
            self.headers_for(end-start+1)
            body = DATA[start:min(end+1,3*BLOCK) if mode == "cut" else end+1]
            self.wfile.write(bytes(len(body)) if mode == "mismatch" else body)

    with ThreadingHTTPServer(("127.0.0.1", 0), Origin) as server:
        server.socket = tls(root).wrap_socket(server.socket, server_side=True)
        thread = threading.Thread(target=server.serve_forever,daemon=True)
        thread.start()
        vault = root/"vault"
        env = dict(HOME=str(root), RELIQUARY_HOME=str(root/"home"),
                   RLQ_FIXTURE_PORT=str(server.server_port), RLQ_FIXTURE_CA=(root/"ca.pem").read_text())

        def cli(*args, code=0):
            result = subprocess.run([BIN, "--json", "--vault", vault, *args, "--yes"],
                                    env=env, capture_output=True, timeout=70)
            assert result.returncode == code, (result.returncode, result.stdout[:300], requests)
            return json.loads(result.stdout).get("data")

        try:
            cli("vault","create")
            args = ["save",REPO,"--revision",REV]
            if direct:
                args = ["save","https://fixture.invalid/model.bin","--name","sample","--sha256",DIGEST]
            cli(*args,code=10)
            record, = vault.rglob("data.part.json")
            part = record.with_name("data.part")
            assert len(json.loads(record.read_bytes())) == 3
            with part.open("r+b") as output:
                output.seek(index*BLOCK+55)
                output.write(b"!")
            damaged = f"bytes={index*BLOCK}-{(index+1)*BLOCK-1}"
            mode = "deny"
            requests.clear()
            before = record.read_bytes(), sha256(part.read_bytes()).digest()
            cli(*args,code=10)
            assert requests == [damaged], requests
            assert before == (record.read_bytes(), sha256(part.read_bytes()).digest())
            if direct and index == 1:
                mode = "mismatch"
                requests.clear()
                cli(*args,code=10)
                assert requests == [damaged, None], requests
                assert before == (record.read_bytes(), sha256(part.read_bytes()).digest())
            mode = "resume"
            requests.clear()
            result = cli(*args)
            assert result["reused_bytes"] == 2*BLOCK, result
            assert requests == [damaged, f"bytes={3*BLOCK}-{len(DATA)-1}"], requests
            assert json.loads(record.read_bytes())[-1]["transfer"]["generation"] == 5
            saved, = (vault/"models").glob("*/*/files/model.bin")
            assert sha256(saved.read_bytes()).hexdigest() == DIGEST
            print("Direct" if direct else "Hub", index, "preserved two complete ranges across refusal and repair")
        finally:
            server.shutdown()
            thread.join()


if __name__ == "__main__":
    assert b"RLQ_FIXTURE_PORT" in BIN.read_bytes()
    for direct, index in ((True, 1), (False, 1), (False, 2), (True, 0)):
        with tempfile.TemporaryDirectory() as tmp:
            exercise(Path(tmp).resolve(), direct, index)
