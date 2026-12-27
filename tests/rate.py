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


def metadata(files):
    return json.dumps(dict(id=REPO, sha=REV, private=False, gated=False, siblings=[
        dict(rfilename=name, size=len(data),
             lfs=dict(size=len(data), sha256=hashlib.sha256(data).hexdigest()))
        for name, data in files.items()])).encode()


class Origin(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        assert "Authorization" not in self.headers
        metadata = self.path.startswith("/api/")
        data = self.server.meta if metadata else self.server.files[self.path.rsplit("/", 1)[1]]
        self.send_response(200 if metadata else 206)
        if not metadata:
            assert self.headers["Range"] == f"bytes=0-{len(data)-1}"
            self.send_header("Content-Range", f"bytes 0-{len(data)-1}/{len(data)}")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


def measure(root, server, files, expected):
    server.files = files
    server.meta = metadata(files)
    port = server.server_port
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root/"home"),
               RLQ_FIXTURE_PORT=str(port), RLQ_FIXTURE_CA=(root/"ca.pem").read_text())
    cli = [BIN, "--json", "--vault", root/f"vault-{len(files)}"]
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
    assert [n for n, _ in times] == expected, times
    rate = (times[-1][0]-times[0][0])/(times[-1][1]-times[0][1])/1e6
    print(f"{len(files)} file(s), {(expected[-1]-expected[0])//(1<<20)} MiB after warm-up at {rate:.3f} MB/s")
    assert 4.5 <= rate <= 5.5


if __name__ == "__main__":
    assert b"RLQ_FIXTURE_PORT" in BIN.read_bytes()
    with tempfile.TemporaryDirectory() as tmp, ThreadingHTTPServer(("127.0.0.1", 0), Origin) as server:
        root = Path(tmp).resolve()
        server.socket = tls(root).wrap_socket(server.socket, server_side=True)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            measure(root, server, {"model.bin": DATA}, [CHUNK, len(DATA)])
            # Replenishing the initial burst on every file would exceed the limit.
            parts = {f"part-{i}.bin": bytes([i]) * CHUNK for i in range(9)}
            measure(root, server, parts, [CHUNK*i for i in range(1, len(parts)+1)])
        finally:
            server.shutdown()
            thread.join()
