"""Inert GGUF and one metadata-only listener. Never contact a live service."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
import pty
import select
import shutil
import subprocess
import threading
import time


def exercise(root, vault, report, data, binary):
    folder = root/"publisher"/"sample"
    folder.mkdir(parents=True)
    weight = folder/"sample.gguf"
    weight.write_bytes(data)
    pin, = (root/"state").glob("*-"+report["model_id"]+".pin")
    profile = root/"state"/"host.id"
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
            instance = dict(id="loaded-1", config=dict(context_length=reported))
            row = dict(type="llm", publisher="publisher", key="publisher/sample",
                       format="gguf", size_bytes=len(data), loaded_instances=[instance])
            rows = [row]
            if mode in {"publisher", "key", "format", "type"}:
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
            elif mode == "instances":
                row["loaded_instances"].append(dict(instance,id="loaded-2"))
            elif mode == "missing":
                del instance["config"]["context_length"]
            elif mode == "variants":
                row["variants"] = ["one", "two"]
                row["selected_variant"] = "one"
            elif mode == "variant-disagreement":
                row["variants"] = ["one"]
                row["selected_variant"] = "two"
            elif mode in ("pin", "pin-swap"):
                pin.rename(held)
                if mode == "pin-swap":
                    shutil.copy2(held, pin)
            elif mode == "profile":
                profile.rename(held)
                shutil.copy2(held, profile)
                profile.write_text("018f7c60-2222-7777-9999-111111111111")
            elif mode == "replace":
                weight.rename(held)
                shutil.copy2(held, weight)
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
            reported = 4096
            assert terminal(check, "--dry-run")[0] == 0
            assert terminal()[0] != 0
            for answer in ("yes", " "+address, address+" ", "\t"+address):
                assert terminal(check, answer=answer)[0] != 0
                assert not calls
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

            # A context hint is not a match. Only another approved GET with
            # an explicit context can confirm the reported configuration.
            reported = 128
            calls.clear()
            code, out = terminal(check)
            assert code != 0 and b"--context 128" in out and b"reports one loaded" not in out
            assert calls == ["/api/v1/models"]
            calls.clear()
            code, out = terminal(check, "--context", "128")
            assert code == 0 and b"reports one loaded" in out and b"Chat remains disabled" in out
            assert calls == ["/api/v1/models"]
            assert snapshot == {p:p.stat().st_mtime_ns for p in root.rglob("*")}

            invalid = ["unloaded", "size", "publisher", "key", "format", "type", "missing",
                       "remote", "duplicate", "instances", "variants", "variant-disagreement", "alias",
                       "pin", "pin-swap", "profile", "replace", "additional"]
            cases = [(failure, value) for failure in invalid for value in (4096, 128)]
            cases += [("invalid", value) for value in (0, -1, 1 << 32, None, True, "128", 1.5)]
            for mode, reported in cases:
                calls.clear()
                try:
                    code, out = terminal(check)
                    assert code != 0 and b"reports one loaded" not in out, (mode, reported)
                    assert b"--context " not in out, (mode, reported)
                    assert calls == ["/api/v1/models"], (mode, calls)
                finally:
                    if held.exists():
                        held.replace({"pin":pin, "pin-swap":pin, "profile":profile, "replace":weight}[mode])
                    if mode == "additional":
                        (folder/"second.gguf").unlink(missing_ok=True)
            mode, reported = "match", 4096
            calls.clear()
            assert terminal(check)[0] == 0 and calls == ["/api/v1/models"]
        finally:
            server.shutdown()
    print("LM Studio metadata only, consent, loaded identity, revocation and no chat passed")
