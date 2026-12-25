"""Gate 1 CLI test. Use a separate --profile test build with fixture-hub."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import signal
import time
import shutil
import ssl
import subprocess
import tempfile
import threading
import local_gate

BIN = Path("target/fixture-rlq").resolve()
REPO = "synthetic/input"
REV = "1" * 40
CUT = 512 << 20
TAIL = 65536


def tls(root):
    (root/"tls.cnf").write_text("""[req]
distinguished_name=dn
prompt=no
x509_extensions=ca
[dn]
CN=Disposable
[ca]
basicConstraints=critical,CA:true
keyUsage=critical,keyCertSign
[leaf]
basicConstraints=critical,CA:false
extendedKeyUsage=serverAuth
subjectAltName=IP:127.0.0.1
""")

    def openssl(*args):
        subprocess.run(["openssl", *args], check=True, cwd=root,
                       stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)

    for name, extra in (("ca", ["-x509", "-days", "1"]), ("leaf", [])):
        openssl("req", "-new", "-nodes", "-newkey", "rsa:2048", "-sha256",
                "-config", "tls.cnf", "-subj", "/CN="+name, *extra,
                "-keyout", name+".key", "-out", name+".pem")
    openssl("x509", "-req", "-in", "leaf.pem", "-CA", "ca.pem", "-CAkey", "ca.key",
            "-set_serial", "23", "-days", "1", "-sha256", "-extfile", "tls.cnf",
            "-extensions", "leaf", "-out", "server.pem")
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(root/"server.pem", root/"leaf.key")
    return context


def acquire(root, vault, source, offline, sha):
    weights = "weights.safetensors"
    files = {p.name: p for p in source.iterdir()}
    meta = dict(id=REPO, sha=REV, private=False, gated=False,
                cardData=dict(license="custom-trial"), siblings=[
                    dict(rfilename=n, size=p.stat().st_size,
                         lfs=dict(sha256=sha(p), size=p.stat().st_size))
                    for n, p in files.items()])
    authenticated = False
    requests = []
    streams = []
    chunk = 8 << 20
    overlap = threading.Barrier(4, timeout=15)
    draining = threading.Barrier(4, timeout=15)
    cut = threading.Event()
    release = threading.Event()

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_GET(self):
            requests.append(self.path)
            if authenticated:
                assert self.headers.get("Authorization") == "Bearer synthetic-sentinel"
            else:
                assert "Authorization" not in self.headers
            if self.path == f"/api/models/{REPO}/revision/{REV}?blobs=true":
                data = json.dumps(meta).encode()
                self.send_response(200)
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)
                return
            prefix = f"/{REPO}/resolve/{REV}/"
            assert self.path.startswith(prefix)
            name = self.path.removeprefix(prefix)
            path = files[name]
            size = path.stat().st_size
            first, last = self.headers["Range"].removeprefix("bytes=").split("-")
            start, end = int(first), int(last)+1
            assert start % chunk == 0 and end == min(start+chunk, size)
            streams.append((name, start))
            if name == weights and start < 4 * chunk:
                overlap.wait()
            self.send_response(206)
            self.send_header("Content-Range", f"bytes {start}-{end-1}/{size}")
            self.send_header("Content-Length", str(end-start))
            self.end_headers()
            interrupt = name == weights and start == CUT and not release.is_set()
            count = TAIL if interrupt else end-start
            with path.open("rb") as src:
                src.seek(start)
                while count:
                    data = src.read(min(count, 1 << 20))
                    assert data
                    self.wfile.write(data)
                    count -= len(data)
            self.close_connection = True
            if name == weights and CUT <= start < CUT + 4*chunk and not release.is_set():
                draining.wait()
            if interrupt:
                cut.set()
                release.wait(30)

    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        server.socket = tls(root).wrap_socket(server.socket, server_side=True)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        env = dict(offline, RLQ_FIXTURE_PORT=str(server.server_port),
                   RLQ_FIXTURE_CA=(root/"ca.pem").read_text(), HF_TOKEN="synthetic-sentinel")
        del env["RELIQUARY_OFFLINE"]

        def save(*args, code=0, token=False):
            with subprocess.Popen([BIN, "--json", "--vault", vault, *args, "save",
                                REPO, "--revision", REV, "--variant", "original", *(["--use-hf-token"] if token else [])], env=env,
                               stdout=subprocess.PIPE, stderr=subprocess.PIPE) as child:
                if code == 130:
                    if not cut.wait(180):
                        child.kill()
                        raise AssertionError("missing cut")
                    deadline = time.monotonic()+15
                    while time.monotonic() < deadline:
                        if any(json.loads(p.read_bytes())[-1]["end"] == CUT for p in
                               (vault/".reliquary/staging").rglob("data.part.json")):
                            break
                        time.sleep(.025)
                    else:
                        child.kill()
                        raise AssertionError("no durable checkpoint")
                    start = time.monotonic()
                    child.send_signal(signal.SIGINT)
                try:
                    out, err = child.communicate(timeout=3 if code == 130 else 900)
                except subprocess.TimeoutExpired:
                    child.kill()
                    raise
                if code == 130:
                    release.set()
                    assert time.monotonic()-start < 2
                r = subprocess.CompletedProcess(child.args, child.returncode, out, err)
            assert b"synthetic-sentinel" not in r.stderr+r.stdout
            data = json.loads(r.stdout)
            assert r.returncode == code, (r.returncode, data.get("error", {}).get("code"))
            return data.get("data")

        try:
            save("--offline", "--dry-run", code=5)
            assert requests == []
            meta["gated"] = True
            save("--dry-run", code=10)
            assert len(requests) == 1
            meta["gated"] = False
            authenticated = True
            assert save("--dry-run", token=True)["disclosure"]
            authenticated = False
            for attempt in range(2):
                plan = save("--dry-run")
                assert plan["remote"]["licence"] == "custom-trial"
                assert plan["download_bytes"] == sum(p.stat().st_size for p in files.values())
                preview = root / f"plan-{attempt}"
                preview.write_text(json.dumps(plan))
                if not attempt:
                    assert not streams
                    meta["sha"] = "b"*40
                    save("--apply-plan", preview, "--yes", code=4)
                    assert not streams
                    meta["sha"] = REV
                result = save("--apply-plan", preview, "--yes", code=0 if attempt else 130)
                if not attempt:
                    assert not list((vault/"models").iterdir())
                    assert sorted(offset for name, offset in streams if name == weights) == list(range(0, CUT+4*chunk, chunk))
                    prior = len(streams)
                    print("Interrupted after", CUT+TAIL, flush=True)
            assert result["reused_bytes"] == CUT + sum(
                p.stat().st_size for n, p in files.items() if n != weights)
            record = json.loads((vault / "models/input" / (REV[:12]+"-original") / "model.json").read_bytes())
            assert record["variant"]["label"] == "original"
            assert {f["role"] for f in record["files"]} == {"template", "licence", "weights"}
            assert [pair for pair in streams if pair[0] != weights] == [(n, 0) for n in sorted(files) if n != weights]
            assert sorted(streams[prior:]) == [(weights, n) for n in range(CUT, files[weights].stat().st_size, chunk)]
            print("Validated and reused", CUT, "bytes without requesting companions again", flush=True)
            return result
        finally:
            release.set()
            server.shutdown()
            thread.join()


if __name__ == "__main__":
    marker = b"RLQ_FIXTURE_PORT"
    assert marker in BIN.read_bytes()
    for binary in (local_gate.BIN, local_gate.KIT):
        assert marker not in binary.read_bytes()
    with tempfile.TemporaryDirectory() as temp:
        assert shutil.disk_usage(temp).free >= 8 << 30
        local_gate.run(Path(temp).resolve(), acquire)
