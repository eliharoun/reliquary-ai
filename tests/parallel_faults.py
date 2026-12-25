"""Exercise conflicting responses on a concurrent wave without serving weights."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import subprocess
import tempfile
import threading
from https_gate import BIN, REPO, REV, tls


def run(root, mode):
    size = (256 << 20) + 1
    chunk = 8 << 20
    meta = json.dumps(dict(id=REPO, sha=REV, private=False, gated=False, siblings=[
        dict(rfilename="model.bin", size=size,
             lfs=dict(size=size, sha256="a"*64))])).encode()
    requests = []
    metadata = []
    wave = threading.Barrier(4, timeout=10)

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_GET(self):
            assert "Authorization" not in self.headers
            if self.path == f"/api/models/{REPO}/revision/{REV}?blobs=true":
                metadata.append(bool(requests))
                self.send_response(200)
                self.send_header("Content-Length", str(len(meta)))
                self.end_headers()
                self.wfile.write(meta)
                return
            assert self.path == f"/{REPO}/resolve/{REV}/model.bin"
            span = self.headers["Range"]
            requests.append(span)
            if span == f"bytes=0-{size-1}":
                # A full retry after ignored ranges must still enforce access.
                self.send_response(451)
            else:
                wave.wait()
                if mode == "expired" or (mode == "expiry-denial" and span.startswith("bytes=0-")):
                    self.send_response(302)
                    self.send_header("Location", "https://cdn-lfs.huggingface.co/blob?Expires=1600000000&Signature=test&Key-Pair-Id=test")
                elif mode == "expiry-denial":
                    self.send_response(403)
                elif span.startswith("bytes=0-") and mode == "mixed":
                    self.send_response(403)
                elif span.startswith("bytes=0-") and mode == "invalid":
                    self.send_response(206)
                    self.send_header("Content-Range", f"bytes 1-{chunk}/{size}")
                elif span.startswith("bytes=0-") and mode in ("changed","conflict"):
                    self.send_response(416)
                elif mode == "conflict":
                    self.send_response(403)
                else:
                    self.send_response(200)
            self.send_header("Content-Length", "0")
            self.end_headers()

    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        server.socket = tls(root).wrap_socket(server.socket, server_side=True)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        vault = root/"vault"
        env = dict(HOME=str(root), RELIQUARY_HOME=str(root/"home"),
                   RLQ_FIXTURE_PORT=str(server.server_port), RLQ_FIXTURE_CA=(root/"ca.pem").read_text())
        cli = [BIN, "--json", "--vault", vault]
        try:
            subprocess.run([*cli,"vault","create","--yes"], env=env, capture_output=True, check=True)
            result = subprocess.run([*cli,"save",REPO,"--revision",REV,"--yes"],
                                    env=env, capture_output=True, timeout=25)
            expected = {"changed":4,"invalid":2}.get(mode,10)
            assert result.returncode == expected, (mode,result.returncode,result.stdout)
            assert not list((vault/"models").iterdir())
            assert not list(vault.rglob("data.part.json"))
            if mode == "ignored":
                assert requests.pop() == f"bytes=0-{size-1}"
                prior = len(requests)
                retry = subprocess.run([*cli,"save",REPO,"--revision",REV,"--yes"],
                                       env=env, capture_output=True, timeout=25)
                assert retry.returncode == 10
                assert requests[prior:] == [f"bytes=0-{size-1}"]
                requests.pop()
            if mode == "changed":
                assert metadata.count(True) == 1, metadata
            if mode == "conflict":
                assert metadata.count(True) == 0, metadata
            wave_requests = [f"bytes={n}-{n+chunk-1}" for n in range(0,4*chunk,chunk)]
            assert sorted(requests) == sorted(wave_requests * (2 if mode == "expired" else 1))
            print(mode, expected)
        finally:
            server.shutdown()
            thread.join()


if __name__ == "__main__":
    assert b"RLQ_FIXTURE_PORT" in BIN.read_bytes()
    for scenario in ("mixed","ignored","invalid","changed","conflict","expired","expiry-denial"):
        with tempfile.TemporaryDirectory() as tmp:
            run(Path(tmp).resolve(), scenario)
