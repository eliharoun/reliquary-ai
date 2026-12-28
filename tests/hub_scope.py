"""No download follow-up after loss of the original profile or named vault."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import subprocess
import tempfile
import threading
import time
from https_gate import BIN, REPO, REV, tls


def run(root, mode):
    vault, home = root/"vault", root/"profile"
    stall = next((suffix for suffix in ("-headers", "-body", "-error", "-trickle") if mode.endswith(suffix)), "")
    mode = mode.removesuffix(stall)
    release = threading.Event()
    delayed = mode.endswith("-waiting")
    mode = mode.removesuffix("-waiting")
    size = (256 << 20) + 1 if mode == "parallel" else 100
    if stall and mode != "parallel":
        size = 16384
    meta = json.dumps(dict(id=REPO, sha=REV, private=False, gated=False, siblings=[
        dict(rfilename="model.bin", size=size, lfs=dict(size=size, sha256="a"*64))])).encode()
    changed = threading.Event()
    later = []
    wave = threading.Barrier(4, timeout=10)
    path = vault if mode in ("redirect", "parallel", "direct-range", "preview-vault") else home

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_HEAD(self):
            if changed.is_set() or mode == "direct-preview" or (
                    mode == "direct-head" and set(home.glob("*.receipt")) - initial):
                self.do_GET()
                return
            self.send_response(200)
            self.send_header("Content-Length", str(size))
            self.send_header("Content-Type", "application/octet-stream")
            if mode == "direct-range":
                self.send_header("Accept-Ranges", "bytes")
                self.send_header("ETag", '"v1"')
            self.end_headers()

        def do_GET(self):
            if changed.is_set():
                later.append(self.path)
                self.send_error(403)
                return
            metadata = self.path == f"/api/models/{REPO}/revision/{REV}?blobs=true"
            # Wait for the approved operation to own the profile lock and receipt.
            if metadata and not mode.startswith("preview-") and (
                    mode != "metadata" or not (set(home.glob("*.receipt")) - initial)):
                self.send_response(200)
                self.send_header("Content-Length", str(len(meta)))
                self.end_headers()
                self.wfile.write(meta)
                return
            if stall:
                if stall != "-headers":
                    requested = self.headers.get("Range")
                    length = len(meta) if metadata and stall != "-trickle" else size
                    self.send_response(503 if stall == "-error" else 206 if requested else 200)
                    if requested:
                        start, end = map(int, requested.removeprefix("bytes=").split("-"))
                        length = end-start+1
                        self.send_header("Content-Range", f"bytes {start}-{end}/{size}")
                    self.send_header("Content-Length", str(length))
                    self.send_header("Content-Type", "application/json" if metadata else "application/octet-stream")
                    if mode == "direct-range":
                        self.send_header("ETag", '"v1"')
                    self.end_headers()
                    if stall == "-trickle":
                        self.wfile.write(b" ")
                    else:
                        self.wfile.write(meta[:10] if metadata else b"x" * (12 if stall == "-error" else 8192))
                    self.wfile.flush()
                if stall == "-trickle":
                    for _ in range(12):
                        time.sleep(0.025)
                        self.wfile.write(b" ")
                else:
                    time.sleep(0.3)
            if delayed:
                self.send_response(503)
                self.send_header("Retry-After", "120")
                self.send_header("Content-Length", "0")
                self.end_headers()
                self.wfile.flush()
                time.sleep(0.3)
            if mode != "parallel" or wave.wait() == 0:
                path.rename(root/"held")
                path.mkdir(mode=0o700)
                changed.set()
            assert changed.wait(timeout=5)
            if stall == "-trickle":
                for _ in range(220):
                    if release.wait(0.025):
                        return
                    try:
                        self.wfile.write(b" ")
                    except OSError:
                        return
                return
            if stall:
                release.wait(10)
                return
            if delayed:
                return
            if mode == "direct-range":
                self.send_response(416)
            elif mode == "redirect":
                self.send_response(302)
                self.send_header("Location", "https://cdn-lfs.huggingface.co/blob")
            else:
                self.send_response(503)
                self.send_header("Retry-After", "1")
            self.send_header("Content-Length", "0")
            self.end_headers()

    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        server.socket = tls(root).wrap_socket(server.socket, server_side=True)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        env = dict(HOME=str(root), RELIQUARY_HOME=str(home),
                   RLQ_FIXTURE_PORT=str(server.server_port), RLQ_FIXTURE_CA=(root/"ca.pem").read_text())
        cli = [BIN, "--json", "--vault", vault]
        try:
            subprocess.run([*cli, "vault", "create", "--yes"], env=env, capture_output=True, check=True)
            initial = set(home.glob("*.receipt"))
            args = [REPO, "--revision", REV]
            if mode.startswith("direct-"):
                args = ["https://fixture.invalid/model.bin", "--name", "review", "--sha256", "a"*64]
            result = subprocess.run([*cli, "save", *args, "--yes"],
                                    env=env, capture_output=True, timeout=5 if delayed or stall else 15)
            assert changed.is_set()
            assert not later, (mode, later)
            assert result.returncode == 4, (mode, result.returncode, result.stdout[:350])
            assert not list(root.rglob("data.part.json"))
            assert not list(root.glob("*/models/*/*"))
            print(mode+stall, "stopped during backoff" if delayed else "stopped before follow-up")
        finally:
            release.set()
            server.shutdown()
            thread.join()


if __name__ == "__main__":
    assert b"RLQ_FIXTURE_PORT" in BIN.read_bytes()
    for scenario in ("metadata-trickle", "direct-range-trickle", "metadata-headers", "metadata-body", "retry-headers", "retry-body",
                     "parallel-body", "direct-head-headers", "direct-stream-body",
                     "direct-range-headers", "direct-range-body", "direct-range-error",
                     "retry-waiting", "metadata-waiting", "direct-head-waiting",
                     "direct-stream-waiting", "direct-range-waiting", "preview-vault", "preview-home", "direct-preview", "direct-head",
                     "direct-stream", "direct-range", "retry", "redirect", "parallel", "metadata"):
        with tempfile.TemporaryDirectory() as tmp:
            run(Path(tmp).resolve(), scenario)
