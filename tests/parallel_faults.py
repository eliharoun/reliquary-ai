"""Exercise conflicting responses on a concurrent wave without serving weights."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import subprocess
import tempfile
import threading
import time
from https_gate import BIN, REPO, REV, tls


def run(root, mode):
    size = (256 << 20) + 1
    chunk = 8 << 20
    meta = json.dumps(dict(id=REPO, sha=REV, private=False, gated=False, siblings=[
        dict(rfilename="model.bin", size=size,
             lfs=dict(size=size, sha256="a"*64))])).encode()
    requests = []
    deadlines = []
    retries = []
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
            if mode.startswith("cut-"):
                # Allow one genuine wave. A short peer must not trigger fresh
                # requests for the three complete, still-buffered ranges.
                start = int(span.split("=")[1].split("-")[0])
                if start < 4*chunk and requests.count(span) == 1:
                    wave.wait()
                    if mode == "cut-expired" and start == 2*chunk:
                        self.send_response(302)
                        self.send_header("Location", "https://cdn-lfs.huggingface.co/blob?Expires=1600000000&Signature=test&Key-Pair-Id=test")
                        self.end_headers()
                        return
                    cut = start == chunk
                elif start < 4*chunk and mode != "cut-denied":
                    cut = False
                else:
                    self.send_response(403)
                    self.end_headers()
                    return
                self.send_response(206)
                self.send_header("Content-Range", f"bytes {start}-{start+chunk-1}/{size}")
                self.send_header("Content-Length", str(chunk))
                self.end_headers()
                self.wfile.write(bytes([65 + start//chunk]) * (4096 if cut else chunk))
                return
            if mode.startswith("wave-") and len(requests)>4:
                retries.append(time.monotonic())
                self.send_response(403)
            elif span == f"bytes=0-{size-1}":
                # A full retry after ignored ranges must still enforce access.
                self.send_response(451)
            else:
                wave.wait()
                if mode=="wave-body" and span.startswith("bytes=0-"):
                    denial = b'{"code":403,"detail":"Sign in to continue"}'
                    self.send_response(503)
                    self.send_header("Content-Length",str(len(denial)))
                    self.end_headers()
                    self.wfile.write(denial[:10])
                    self.wfile.flush()
                    # Outlive the sibling retry including its jitter.
                    time.sleep(2.2)
                    self.wfile.write(denial[10:])
                    return
                if mode=="bodygate" and span.startswith(f"bytes={chunk}-"):
                    denial = b"<html><title>Sign in to continue</title></html>"
                    self.send_response(200)
                    self.send_header("Content-Type","application/octet-stream")
                    self.send_header("Content-Length",str(len(denial)))
                    self.end_headers()
                    self.wfile.write(denial)
                    return
                if mode.startswith("wave-") and span.startswith("bytes=0-"):
                    time.sleep(0.15)
                    self.send_response(429)
                    deadlines.append(time.monotonic()+4)
                    self.send_header("Retry-After", "4" if mode=="wave-delay" else "9"*80)
                elif mode.startswith("wave-") and span.startswith(f"bytes={chunk}-"):
                    self.send_response(503)
                    self.send_header("Retry-After", "1" if mode in ("wave-delay","wave-body") else "120")
                elif mode=="wave-denied":
                    time.sleep(0.3)
                    self.send_response(403)
                elif mode == "expired" or (mode == "expiry-denial" and span.startswith("bytes=0-")):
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
                                    env=env, capture_output=True, timeout=10 if mode.startswith("wave-") else 25)
            expected = {"changed":4,"invalid":2,"wave-pause":5}.get(mode,10)
            assert result.returncode == expected, (mode,result.returncode,result.stdout)
            assert not list((vault/"models").iterdir())
            if mode in ("cut-success", "cut-expired"):
                part, = vault.rglob("data.part")
                with part.open("rb") as stream:
                    for index in range(4):
                        assert stream.read(chunk) == bytes([65+index])*chunk
                    assert not stream.read(1)
                checkpoints, = vault.rglob("data.part.json")
                assert [entry["end"] for entry in json.loads(checkpoints.read_bytes())] == [chunk*i for i in range(1,5)]
            else:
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
            if mode.startswith("cut-"):
                assert sorted(requests[:4]) == sorted(wave_requests)
                retried = [r for r in requests[4:] if r in wave_requests]
                expected_retries = wave_requests[1:3] if mode == "cut-expired" else [wave_requests[1]]
                assert sorted(retried) == sorted(expected_retries), requests
                if mode == "cut-denied":
                    assert len(requests) == 5, requests
            elif mode=="wave-delay":
                assert retries and min(retries)>=deadlines[0], (retries, deadlines)
                assert sorted(requests[:4]) == sorted(wave_requests)
                assert len(requests[4:]) <= 2 and set(requests[4:]) <= set(wave_requests[:2])
            else:
                assert sorted(requests) == sorted(wave_requests * (2 if mode == "expired" else 1))
            print(mode, expected)
        finally:
            server.shutdown()
            thread.join()


if __name__ == "__main__":
    assert b"RLQ_FIXTURE_PORT" in BIN.read_bytes()
    for scenario in ("cut-success","cut-denied","cut-expired","bodygate","wave-body","wave-delay","wave-pause","wave-denied","mixed","ignored","invalid","changed","conflict","expired","expiry-denial"):
        with tempfile.TemporaryDirectory() as tmp:
            run(Path(tmp).resolve(), scenario)
