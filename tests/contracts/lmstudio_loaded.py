"""Inert GGUF and one metadata-only listener. Never contact a live service."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
import pty
import select
import subprocess
import threading
import time


def exercise(root, vault, report, data, binary):
    folder = root/"publisher"/"sample"
    folder.mkdir(parents=True)
    weight = folder/"sample.gguf"
    weight.write_bytes(data)
    pin, = (root/"state").glob("*-"+report["model_id"]+".pin")
    held = root/"held"
    args = [binary, "--vault", vault, "run", "sample", "--engine", "lmstudio",
            "--provider-folder", folder]
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root/"state"), TERM="dumb")
    calls = []
    address = "127.0.0.1:1234"

    class Server(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_POST(self):
            calls.append("POST")
            self.send_error(405)

        def do_GET(self):
            calls.append(self.path)
            assert "Authorization" not in self.headers and "Cookie" not in self.headers
            assert not self.headers.get("Content-Length")
            instance = dict(id="loaded-1", config=dict(context_length=4096))
            row = dict(type="llm", publisher="publisher", key="publisher/sample",
                       format="gguf", size_bytes=len(data), loaded_instances=[instance])
            rows = [row]
            if mode == "context":
                instance["config"]["context_length"] = 128
            elif mode in {"publisher", "key", "format", "type"}:
                row[mode] = "different"
            elif mode == "size":
                row["size_bytes"] += 1
            elif mode == "remote":
                instance["config"]["remote_host"] = "hidden-sentinel"
            elif mode == "unloaded":
                row["loaded_instances"] = []
            elif mode == "alias":
                rows.append(dict(key="loaded-1", loaded_instances=[]))
            elif mode == "duplicate":
                rows.append(row)
            elif mode == "variants":
                row["variants"] = ["one", "two"]
                row["selected_variant"] = "one"
            elif mode == "variant-disagreement":
                row["variants"] = ["one"]
                row["selected_variant"] = "two"
            elif mode == "pin":
                pin.rename(held)
            elif mode == "replace":
                held.write_bytes(data)
                held.replace(weight)
            elif mode == "additional":
                (folder/"second.gguf").write_bytes(data)
            payload = json.dumps(dict(models=rows)).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)

    def terminal(*extra, answer=address):
        master, slave = pty.openpty()
        try:
            with subprocess.Popen([*args, *extra], env=env, stdin=slave,
                                  stdout=slave, stderr=slave) as child:
                try:
                    os.write(master, (answer+"\n").encode())
                    out = bytearray()
                    deadline = time.monotonic()+25
                    while time.monotonic() < deadline:
                        if select.select([master], [], [], .1)[0]:
                            out.extend(os.read(master, 4096))
                        elif child.poll() is not None:
                            break
                    assert child.poll() is not None, out
                    assert b"hidden-sentinel" not in out and str(root).encode() not in out
                    return child.returncode, out
                finally:
                    if child.poll() is None:
                        child.kill()
        finally:
            os.close(slave)
            os.close(master)

    check = "--check-loaded"
    with ThreadingHTTPServer(("127.0.0.1", 1234), Server) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            mode = "match"
            assert terminal(check, "--dry-run")[0] == 0
            assert terminal()[0] != 0
            assert terminal(check, answer="yes")[0] != 0
            for flag in ["--offline", "--json", "--yes", "--connected-drive"]:
                assert terminal(check, flag)[0] != 0
            assert subprocess.run([*args, check], input=(address+"\n").encode(),
                                  env=env, capture_output=True, timeout=30).returncode != 0
            weight.write_bytes(data[:-1]+b"x")
            assert terminal(check)[0] != 0
            weight.write_bytes(data)
            assert not calls, calls
            snapshot = {p:p.stat().st_mtime_ns for p in root.rglob("*")}
            code, out = terminal(check)
            assert code == 0 and b"reports one loaded" in out, out
            assert b"checksum" in out and b"local" in out and b"Chat remains disabled" in out
            assert snapshot == {p:p.stat().st_mtime_ns for p in root.rglob("*")}
            assert calls == ["/api/v1/models"], calls
            for mode in ["unloaded", "context", "size", "publisher", "key", "format", "type",
                         "remote", "duplicate", "variants", "variant-disagreement", "alias",
                         "pin", "replace", "additional"]:
                calls.clear()
                code, out = terminal(check)
                assert code != 0 and b"reports one loaded" not in out, (mode, out)
                assert calls == ["/api/v1/models"], (mode, calls)
                if mode == "pin":
                    held.rename(pin)
        finally:
            server.shutdown()
    print("LM Studio metadata only, consent, loaded identity, revocation and no chat passed")
