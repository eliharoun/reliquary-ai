"""Inert vault, synthetic Ollama HTTP server and real terminal. No inference."""
from hashlib import sha256
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import http.client
import re
import json
import os
import pty
import select
import subprocess
import threading
import time


def exercise(root, vault, run, report, data, binary):
    store = root/"models"
    store.mkdir(mode=0o700)
    (store/"blobs").mkdir(mode=0o700)
    slug = "reliquary/"+report["model_id"]
    tag = slug+":latest"
    item = "manifests/registry.ollama.ai/"+slug+"/latest"
    manifest = store/item
    manifest.parent.mkdir(parents=True)

    def layer(payload, kind):
        digest = sha256(payload).hexdigest()
        (store/"blobs"/("sha256-"+digest)).write_bytes(payload)
        return dict(mediaType=kind, size=len(payload), digest="sha256:"+digest)

    manifest.write_bytes(json.dumps(dict(schemaVersion=2, config=layer(b"{}", "config"),
        layers=[layer(data, "application/vnd.ollama.image.model")])).encode())
    digest = sha256(manifest.read_bytes()).hexdigest()
    args = ["run", "sample", "--engine", "ollama", "--provider-folder", store, "--provider-item", item]
    assert run(*args, "--dry-run")["provider"]["weight_match"]
    requests, chats = [], []
    pin, = (root/"state").glob("*-"+report["model_id"]+".pin")
    revoked = root/"revoked"
    signature, = (vault/"models/sample").glob("*/repair/model.json.sig.copy")

    class Server(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def reply(self, data, mime="application/json"):
            assert "Authorization" not in self.headers and "X-Api-Key" not in self.headers
            self.send_response(200)
            self.send_header("Content-Type", mime)
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data[:17])
            self.wfile.flush()
            self.wfile.write(data[17:])

        def do_GET(self):
            requests.append(self.path)
            row = dict(name=tag, model=tag, digest=digest, context_length=4096, size=len(data))
            if self.path == "/api/tags" and mode == "remote-tag":
                row["remote_model"] = "untrusted"
            if self.path == "/api/ps":
                if mode == "public-store" and requests.count("/api/ps")==2:
                    store.chmod(0o755)
                if mode == "revoke" and requests.count("/api/ps")==2:
                    pin.rename(revoked)
                if mode == "seal" and requests.count("/api/ps")==2:
                    signature.rename(revoked)
                if mode == "rewrite" and requests.count("/api/ps")==2:
                    manifest.write_bytes(manifest.read_bytes())
                if mode == "remote":
                    row["remote_host"] = "untrusted"
                if mode == "changed":
                    row["digest"] = "a"*64
                if mode == "context":
                    row["context_length"] = 128
            assert self.path in ("/api/ps", "/api/version", "/api/tags")
            doc = dict(version="0.35.1") if self.path == "/api/version" else dict(models=[row])
            if mode == "error-" + self.path.removeprefix("/api/"):
                doc["error"] = "unavailable"
            self.reply(json.dumps(doc).encode())

        def do_POST(self):
            assert self.path == "/api/chat"
            body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            chats.append(body)
            if mode in ("stream-public", "stream-interrupted"):
                store.chmod(0o755)
            if mode == "stream-moved":
                store.rename(revoked)
            msg = dict(role="assistant", content="visible\x1b!", thinking="hidden-sentinel")
            if mode == "tool":
                msg["tool_calls"] = [{}]
            part = json.dumps(dict(model=tag, message=msg, done=False)).encode()+b"\n"
            if mode in ("inline", "implicit"):
                segments = (["<thi", "nk>hidden-sentinel</think>", "visible"] if mode == "inline"
                            else ["hidden-sentinel", "</TH", "INK>visible"])
                part = b"".join(json.dumps(dict(model=tag, message=dict(role="assistant", content=text),
                                                 done=False)).encode()+b"\n" for text in segments)
            final = dict(model=tag, message=dict(role="assistant", content=""), done=True, done_reason="stop")
            if mode == "length":
                final["done_reason"] = "length"
            elif mode == "conflict":
                final["finish_reason"] = "length"
            elif mode == "message-error":
                final["message"]["error"] = "hidden-sentinel"
            end = json.dumps(final).encode()+b"\n"
            wire = {"partial": part, "stream-interrupted": part, "trailing": part+end+part, "fragment": part+end[:-1],
                    "duplicate": b'{"done":false,"done":true}\n'+end,
                    "large": b"x"*((1<<20)+1)+b"\n"}.get(mode, part+end)
            self.reply(wire, "application/x-ndjson")

    with ThreadingHTTPServer(("127.0.0.1", 0), Server) as server:
        assert server.server_port >= 49152
        address = "127.0.0.1:"+str(server.server_port)
        env = dict(HOME=str(root), RELIQUARY_HOME=str(root/"state"), TERM="dumb",
                   RLQ_FIXTURE_OLLAMA=str(server.server_port))
        threading.Thread(target=server.serve_forever, daemon=True).start()

        def session(lines, ok=False, *flags):
            master, slave = pty.openpty()
            with subprocess.Popen([binary, "--vault", vault, *args, *flags], env=env,
                                  stdin=slave, stdout=slave, stderr=slave) as child:
                try:
                    os.write(master, (lines+"\n").encode())
                    out = bytearray()
                    deadline = time.monotonic()+25
                    while time.monotonic() < deadline:
                        if select.select([master], [], [], .1)[0]:
                            out.extend(os.read(master, 4096))
                        elif child.poll() is not None:
                            break
                    assert child.poll() is not None and (child.returncode == 0) == ok, mode
                    assert b"hidden-sentinel" not in out and b"\x1b" not in out
                    if not ok:
                        assert b"visible" not in out
                    return out
                finally:
                    if child.poll() is None:
                        child.kill()
                    os.close(master)
                    os.close(slave)

        def browser(enabled):
            master, slave = pty.openpty()
            cmd = [binary, "--vault", vault, *args, "--browser"]
            if not enabled:
                cmd.append("--no-history")
            with subprocess.Popen(cmd, env=env, stdin=slave, stdout=slave, stderr=slave) as child:
                try:
                    os.write(master, (address+"\n").encode())
                    buf = bytearray()
                    deadline = time.monotonic()+25
                    link = None
                    while time.monotonic()<deadline and child.poll() is None:
                        if select.select([master], [], [], .1)[0]:
                            buf.extend(os.read(master, 4096))
                            link = re.search(rb"http://127[.]0[.]0[.]1:([0-9]+)/#([a-f0-9]{64})",buf)
                            if link:
                                break
                    assert link
                    port = int(link.group(1))
                    headers = {"Content-Type":"application/json", "Origin":f"http://127.0.0.1:{port}"}

                    def post(route, data, expected):
                        conn = http.client.HTTPConnection("127.0.0.1",port,timeout=12)
                        try:
                            conn.request("POST","/chat/"+route,json.dumps(data),headers)
                            res = conn.getresponse()
                            body = res.read()
                            assert res.status == expected
                            return res, body
                        finally:
                            conn.close()

                    login, _ = post("session", dict(ticket=link.group(2).decode()), 204)
                    assert (login.getheader("x-rlq-history")=="review") == enabled
                    headers["Cookie"] = login.getheader("set-cookie").split(";")[0]
                    post("close",{},403)
                    headers["X-Rlq-Page"]=login.getheader("x-rlq-page")
                    assert re.fullmatch("[0-9a-f]{64}",headers["X-Rlq-Page"])
                    if mode in ("stream-public", "stream-moved", "stream-interrupted"):
                        before = len(chats)
                        at_start = len(requests)
                        try:
                            _, reply = post("reply",dict(prompt="secret-prompt"),503)
                            assert not reply and len(chats) == before + 1
                            # Only the preflight may contact the provider.
                            assert requests[at_start:] == ["/api/version", "/api/tags", "/api/ps"], mode
                        finally:
                            if revoked.exists():
                                revoked.rename(store)
                            store.chmod(0o700)
                        _, reply = post("reply",dict(prompt="secret-prompt"),503)
                        assert not reply and len(chats) == before + 1
                        assert len(requests) == at_start + 3
                        post("close",{},204)
                        assert child.wait(timeout=12)==0
                        return
                    if mode in ("inline", "implicit", "conflict"):
                        _, reply = post("reply",dict(prompt="secret-prompt", turns=[]),503)
                        assert not reply
                        post("close",{},204)
                        assert child.wait(timeout=12)==0
                        return
                    if mode == "revoke-browser":
                        before = len(chats)
                        pin.rename(revoked)
                        try:
                            post("reply",dict(prompt="secret-prompt", turns=[]),503)
                        finally:
                            revoked.rename(pin)
                        post("reply",dict(prompt="secret-prompt", turns=[]),503)
                        assert len(chats) == before
                        post("close",{},204)
                        assert child.wait(timeout=12)==0
                        return
                    turns = []
                    for prompt in ("browser-first","browser-second"):
                        _, reply = post("reply",dict(prompt=prompt, turns=turns),200)
                        assert reply.decode() == "visible�!"
                        turns.append([prompt,reply.decode()])
                    assert len(chats[-1]["messages"]) == 3
                    if enabled:
                        os.write(master,b"y\n")
                    post("save",dict(turns=turns),204 if enabled else 403)
                    post("close",{},204)
                    assert child.wait(timeout=12)==0
                finally:
                    if child.poll() is None:
                        child.kill()
                    os.close(master)
                    os.close(slave)

        try:
            mode = "refuse"
            session("no")
            session(address, False, "--offline")
            assert not requests
            for mode in ("remote", "changed", "context", "remote-tag", "rewrite",
                         "error-version", "error-tags", "error-ps"):
                requests.clear()
                session(address+"\nsecret-prompt\n/quit")
                assert not chats and requests
            mode = "public-store"
            requests.clear()
            try:
                session(address+"\nsecret-prompt\n/quit")
                assert store.stat().st_mode & 0o077 and not chats
            finally:
                store.chmod(0o700)
            for mode, target in (("revoke",pin), ("seal",signature)):
                requests.clear()
                try:
                    session(address+"\nsecret-prompt\n/quit")
                    assert revoked.exists() and not chats, mode
                finally:
                    if revoked.exists():
                        revoked.rename(target)
            mode = "revoke-browser"
            browser(False)
            for mode in ("stream-moved", "stream-public", "stream-interrupted"):
                browser(False)
            print("Store movement or permission loss during replies stopped metadata checks and further turns.")
            print("Removed pin and seal prevented prompt delivery. Restoring trust required a new browser session.")
            for mode in ("tool", "partial", "trailing", "fragment", "duplicate", "large", "inline", "implicit",
                         "length", "conflict", "message-error"):
                count = len(chats)
                session(address+"\nsecret-prompt\n/quit")
                assert len(chats) == count+1
                if mode in ("inline", "implicit", "conflict"):
                    browser(False)
            mode = "valid"
            run("settings", "set", "history", "on", "--yes")
            out = session(address+"\nsecret-prompt\nsecond\n/new\nthird\n/save\n/quit", True, "--no-history")
            assert out.count("visible�!".encode()) == 3 and b"Chat closed" in out
            assert not (root/"state/chat-history").exists()
            assert chats[-3] == dict(model=tag, stream=True, options=dict(num_ctx=4096),
                                     messages=[dict(role="user", content="secret-prompt")])
            assert chats[-2]["messages"][1] == dict(role="assistant", content="visible�!")
            assert len(chats[-1]["messages"]) == 1
            session(address+"\nsave-me\n/save\ny\n/quit", True)
            saved, = (root/"state/chat-history").glob("*.json")
            assert json.loads(saved.read_bytes())["turns"] == [["save-me", "visible�!"]]
            browser(False)
            assert len(list(saved.parent.glob("*.json"))) == 1
            browser(True)
            other, = set(saved.parent.glob("*.json"))-{saved}
            assert json.loads(other.read_bytes())["turns"] == [
                ["browser-first","visible�!"],["browser-second","visible�!"]]
            print("Private browser handoff, context, approved local save, override and shutdown passed")
            for path in root.rglob("*"):
                if path.is_file():
                    assert b"secret-prompt" not in path.read_bytes()
        finally:
            server.shutdown()
    print("Synthetic Ollama terminal checks passed")
