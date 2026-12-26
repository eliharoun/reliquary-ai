"""Measure steady payload progress between committed chunks on private TLS."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import hashlib
import json
import subprocess
import tempfile
import threading
import time
from https_gate import BIN, REPO, REV, tls

CHUNK = 8 << 20
DATA = b"x" * (5 * CHUNK)
META = json.dumps(dict(id=REPO, sha=REV, private=False, gated=False, siblings=[
    dict(rfilename="model.bin", size=len(DATA),
         lfs=dict(size=len(DATA), sha256=hashlib.sha256(DATA).hexdigest()))])).encode()


class Origin(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        assert "Authorization" not in self.headers
        metadata = self.path.startswith("/api/")
        data = META if metadata else DATA
        self.send_response(200 if metadata else 206)
        if not metadata:
            assert self.headers["Range"] == f"bytes=0-{len(data)-1}"
            self.send_header("Content-Range", f"bytes 0-{len(data)-1}/{len(data)}")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


def measure(root, port):
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root/"home"),
               RLQ_FIXTURE_PORT=str(port), RLQ_FIXTURE_CA=(root/"ca.pem").read_text())
    cli = [BIN, "--json", "--vault", root/"vault"]
    subprocess.run([*cli, "vault", "create", "--yes"], env=env, check=True, capture_output=True)
    times = []
    with subprocess.Popen([*cli, "save", REPO, "--revision", REV, "--limit", "5MB/s", "--yes"],
                          env=env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE) as proc:
        watchdog = threading.Timer(90, proc.kill)
        watchdog.start()
        try:
            for line in proc.stderr:
                event = json.loads(line)
                if event["phase"] == "bytes_done":
                    times.append((event["completed_bytes"], time.monotonic()))
            assert proc.wait() == 0
        finally:
            watchdog.cancel()
            if proc.poll() is None:
                proc.kill()
    assert [n for n, _ in times] == [CHUNK, len(DATA)], times
    rate = (times[-1][0]-times[0][0])/(times[-1][1]-times[0][1])/1e6
    print(f"32 MiB after warm-up at {rate:.3f} MB/s")
    assert 4.5 <= rate <= 5.5


if __name__ == "__main__":
    assert b"RLQ_FIXTURE_PORT" in BIN.read_bytes()
    with tempfile.TemporaryDirectory() as tmp, ThreadingHTTPServer(("127.0.0.1", 0), Origin) as server:
        root = Path(tmp).resolve()
        server.socket = tls(root).wrap_socket(server.socket, server_side=True)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            measure(root, server.server_port)
        finally:
            server.shutdown()
            thread.join()
