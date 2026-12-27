"""R07. Interrupt live loopback waits, then replay only the failed suffix."""
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import signal
import shlex
import subprocess
import tempfile
import threading
import time
from https_gate import BIN, REPO, REV, tls


def run(root):
    vault = root/"vault"
    ready = threading.Event()
    done = threading.Event()
    chunk = 8 << 20
    payload = b"x" * chunk + b"y" * (1 << 20)
    size = len(payload)
    meta = json.dumps(dict(id=REPO, sha=REV, private=False, gated=False, siblings=[
        dict(rfilename="model.bin", size=size,
             lfs=dict(size=size, sha256=hashlib.sha256(payload).hexdigest()))])).encode()
    requests = []
    ranges = []
    mode = "stall"
    trace=[]

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_GET(self):
            trace.append(self.path)
            if mode=="payload" and not self.path.startswith("/api/"):
                ready.set()
                done.wait(12)
                return
            if mode == "auth":
                assert self.headers.get("Authorization") == "Bearer synthetic-sentinel"
                requests.append(self.path)
            else:
                assert "Authorization" not in self.headers
            if mode == "stall":
                ready.set()
                done.wait(8)
                return
            if mode in ("too-deep", "too-long"):
                name = "d/" * 64 + "payload.bin" if mode == "too-deep" else "/".join(["z"*255]*16)
                content = meta.replace(b"model.bin", name.encode())
                self.send_response(200)
                self.send_header("Content-Length", str(len(content)))
                self.end_headers()
                self.wfile.write(content)
                return
            if mode in ("stall-error", "timeout-error"):
                self.send_response(503)
                self.send_header("Content-Length","100")
                self.end_headers()
                self.wfile.write(b"waiting")
                self.wfile.flush()
                ready.set()
                done.wait(12)
                return
            if mode in ("gate503","gate429","gatecut"):
                content = b'{"status":403,"error":"You must accept the terms to access this repository"}'
                self.send_response(429 if mode=="gate429" else 503)
                self.send_header("Content-Length", str(len(content) + int(mode=="gatecut")))
                self.send_header("Retry-After","9"*80)
                self.end_headers()
                self.wfile.write(content)
                return
            if mode == "overflow":
                self.send_response(429)
                self.send_header("Retry-After", "18446744073709552")
                self.end_headers()
                return
            if mode == "throttle":
                self.send_response(429)
                self.send_header("Retry-After", "120")
                self.end_headers()
                ready.set()
                return
            if self.path.startswith("/api/"):
                self.send_response(200)
                self.send_header("Content-Length", str(len(meta)))
                self.end_headers()
                self.wfile.write(meta)
                return
            start = 0 if not ranges else chunk
            assert self.headers["Range"] == f"bytes={start}-{size-1}"
            ranges.append((start, time.monotonic()))
            self.send_response(206)
            self.send_header("Content-Length", str(size-start))
            self.send_header("Content-Range", f"bytes {start}-{size-1}/{size}")
            self.end_headers()
            self.wfile.write(payload[start:chunk+1024 if not start else size])

    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        server.socket = tls(root).wrap_socket(server.socket, server_side=True)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        env = dict(HOME=str(root), RELIQUARY_HOME=str(root/"home"),
                   RLQ_FIXTURE_PORT=str(server.server_port), RLQ_FIXTURE_CA=(root/"ca.pem").read_text())
        cli = [BIN, "--json", "--vault", vault]
        args = [*cli, "save", REPO, "--revision", REV, "--yes"]
        try:
            subprocess.run([*cli, "vault", "create", "--yes"], env=env, check=True, capture_output=True)
            for mode in ("too-deep", "too-long"):
                trace.clear()
                result = subprocess.run(args, env=env, capture_output=True, timeout=8)
                assert result.returncode == 2, (mode, result.returncode)
                assert len(trace)==1 and trace[0].startswith("/api/")
                assert not list((vault/".reliquary/staging").iterdir())
            trace.clear()
            for mode in ("gate503","gate429","gatecut"):
                trace.clear()
                result = subprocess.run(args, env=env, capture_output=True, timeout=8)
                assert result.returncode == 10, (mode, result.returncode)
                assert len(trace)==1 and not ranges
                assert b"accept the terms" not in result.stdout+result.stderr
            trace.clear()
            mode = "overflow"
            result = subprocess.run(args, env=env, capture_output=True, timeout=8)
            assert result.returncode == 5 and json.loads(result.stdout)["error"]["code"] == "TRANSFER_PAUSED"
            assert len(trace) == 1 and not ranges
            mode = "timeout-error"
            trace.clear()
            result = subprocess.run(args, env=env, capture_output=True, timeout=9)
            assert result.returncode == 5 and len(trace)==1
            assert json.loads(result.stdout)["error"]["code"] == "TRANSFER_PAUSED"
            for mode in ("stall", "throttle", "stall-error"):
                ready.clear()
                with subprocess.Popen(args, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as proc:
                    try:
                        assert ready.wait(5)
                        time.sleep(0.2)
                        start = time.monotonic()
                        proc.send_signal(signal.SIGINT)
                        out, _ = proc.communicate(timeout=2)
                        elapsed = time.monotonic()-start
                        assert proc.returncode == 130 and elapsed < 2, (proc.returncode, elapsed)
                        assert json.loads(out)["error"]["code"] == "CANCELLED"
                        print(mode, round(elapsed, 3), flush=True)
                    finally:
                        if proc.poll() is None:
                            proc.kill()
            done.set()
            assert not ranges and not list((vault/"models").iterdir())
            mode = "auth"
            cache = root/".cache/huggingface"
            cache.mkdir(parents=True, mode=0o700)
            token = cache/"token"
            token.write_text("synthetic-sentinel\n")
            token.chmod(0o600)
            preview = [*args[:-1], "--use-hf-token", "--allow-hf-token-file", "--dry-run"]

            def check(command, status):
                before = len(requests)
                result = subprocess.run(command, env=env, capture_output=True, timeout=10)
                assert b"synthetic-sentinel" not in result.stdout+result.stderr
                answer = json.loads(result.stdout)
                assert result.returncode == status, (result.returncode, answer.get("error"))
                assert len(requests)-before == int(status == 0)
                if status == 0:
                    assert answer["data"]["disclosure"]
                    return answer["data"]

            check([*args[:-1], "--use-hf-token", "--dry-run"], 10)
            check([*args[:-1], "--allow-hf-token-file", "--dry-run"], 2)
            plan = check(preview, 0)
            assert plan["input"]["cached_token"]
            stored = root/"plan"
            stored.write_text(json.dumps(plan))
            token.chmod(0o644)
            check(preview, 10)
            token.rename(cache/"old")
            token.symlink_to("old")
            check(preview, 10)
            token.unlink()
            token.hardlink_to(cache/"old")
            (cache/"old").chmod(0o600)
            check(preview, 10)
            env["HF_TOKEN"] = "synthetic-sentinel"
            assert not check(preview, 0)["input"].get("cached_token")
            check([*cli,"--apply-plan",stored,"--yes",*args[len(cli):-1],"--use-hf-token","--allow-hf-token-file"], 4)
            env["HF_TOKEN"] = ""
            check(preview, 10)
            del env["HF_TOKEN"]
            print("Private token opt-in, environment precedence, reapproval and link refusal OK")
            mode = "payload"
            done.clear()
            ready.clear()
            before=tuple(ranges)
            with subprocess.Popen([*cli,"save",REPO,"--include","*.bin","--limit","3MB/s","--yes"],
                                  env=env,stdout=subprocess.PIPE,stderr=subprocess.PIPE) as p:
                try:
                    assert ready.wait(10)
                    p.send_signal(signal.SIGINT)
                    out,err=p.communicate(timeout=2)
                    assert p.returncode==130 and not tuple(ranges)
                    error=json.loads(out)["error"]
                    command,=error["next"]
                    assert REV in command and "--dry-run" in command and "--yes" not in command
                    assert str(root) not in command
                finally:
                    done.set()
                    if p.poll() is None:
                        p.kill()
            recover=shlex.split(command)[1:]
            trace.clear()
            changed=["main" if arg==REV else arg for arg in recover]
            assert changed!=recover
            result=subprocess.run([*cli,*changed],env=env,capture_output=True,timeout=10)
            assert result.returncode==4 and not trace
            result=subprocess.run([*cli,*recover],env=env,capture_output=True,timeout=10)
            assert result.returncode==0,(result.stdout[:300],result.stderr[:300])
            retry=json.loads(result.stdout)["data"]
            assert retry["input"]["revision"]==REV and retry["input"]["include"]==["*.bin"]
            assert retry["input"]["limit"]=="3MB/s"
            assert tuple(ranges)==before and len(trace)==1 and REV in trace[0]
            old=meta
            meta=meta.replace(hashlib.sha256(payload).hexdigest().encode(),b"0"*64)
            result=subprocess.run([*cli,*recover],env=env,capture_output=True,timeout=10)
            assert result.returncode==4 and len(trace)==2 and not ranges
            meta=old
            part,=vault.rglob("data.part")
            tail=b"unapproved extra bytes"
            assert not part.stat().st_size
            part.write_bytes(bytes(len(payload))+tail)
            mode = "cut"
            r = subprocess.run([*cli,*["--yes" if arg=="--dry-run" else arg for arg in recover]], env=env, capture_output=True, timeout=30)
            assert r.returncode == 0, (r.returncode, json.loads(r.stdout).get("error"))
            events = [json.loads(line) for line in r.stderr.splitlines()]
            assert [e["sequence"] for e in events] == list(range(1, len(events)+1))
            assert {e["operation_id"] for e in events} == {json.loads(r.stdout)["data"]["operation_id"]}
            assert [e["phase"] for e in events] == [
                "started", "bytes_done", "bytes_done", "file_done", "checking", "finished"]
            assert [e["completed_bytes"] for e in events] == [0, chunk] + [len(payload)] * 4
            assert all(e["total_bytes"] == len(payload) for e in events)
            assert all(e["file"] == 1 for e in events[1:4])
            assert b"model.bin" not in r.stderr
            assert [offset for offset, _ in ranges] == [0, chunk]
            assert ranges[1][1]-ranges[0][1] >= 1
            folder, = (vault/"models/input").iterdir()
            assert (folder/"files/model.bin").read_bytes() == payload
            assert part.read_bytes()==payload+tail
            print("Reopened at the durable 8 MiB boundary and verified the seal payload")
        finally:
            done.set()
            server.shutdown()
            thread.join()


if __name__ == "__main__":
    assert b"RLQ_FIXTURE_PORT" in BIN.read_bytes()
    with tempfile.TemporaryDirectory() as tmp:
        run(Path(tmp).resolve())
