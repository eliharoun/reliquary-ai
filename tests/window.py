"""Real civil-minute crossing with disposable HTTPS. No system clock changes."""
from datetime import datetime, timezone, timedelta
from hashlib import sha256
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import json
import signal
import subprocess
import tempfile
import threading
import time
from https_gate import BIN, tls

chunk = 8 << 20
data = b"x"*chunk + b"tail"
digest = sha256(data).hexdigest()
calls = []
continuous = ("resume", "replaced")
disconnected = {name:threading.Event() for name in ("closing","headers",*continuous)}
def now():
    return datetime.now(timezone.utc)

class Origin(BaseHTTPRequestHandler):
    def log_message(self,*args):
        pass

    def do_HEAD(self):
        calls.append((self.path,"HEAD",now()))
        if self.path == "/gate.bin" and now() >= boundary:
            self.send_error(403)
            return
        self.send_response(200)
        self.send_header("Content-Length",str(len(data)))
        self.send_header("Content-Type","application/octet-stream")
        self.send_header("Accept-Ranges","bytes")
        changed = (self.path=="/changed.bin" and now()>=boundary) or (
            self.path=="/replaced.bin" and now()>=reopen)
        self.send_header("ETag",'"changed"' if changed else '"pin"')
        self.end_headers()

    def do_GET(self):
        assert not any(k in self.headers for k in ("Authorization","Cookie"))
        assert self.headers["If-Range"]=='"pin"'
        start,end=map(int,self.headers["Range"].removeprefix("bytes=").split("-"))
        calls.append((self.path,start,now()))
        held = self.path.removeprefix("/").removesuffix(".bin")
        wait = held in disconnected and start and now() < boundary
        if wait and held == "headers":
            return self.await_close(held)
        self.send_response(206)
        self.send_header("Content-Length",str(end-start+1))
        self.send_header("Content-Range",f"bytes {start}-{end}/{len(data)}")
        self.send_header("Content-Type","application/octet-stream")
        self.send_header("ETag",'"pin"')
        self.end_headers()
        if wait:
            return self.await_close(held)
        self.wfile.write(data[start:end+1])

    def await_close(self, name):
        self.connection.settimeout(45)
        try:
            if self.connection.recv(1):
                return
        except (ConnectionResetError, BrokenPipeError):
            pass
        except TimeoutError:
            return
        if now() >= boundary:
            disconnected[name].set()

def trial(root,port):
    global boundary, reopen
    env=dict(HOME=str(root),TZ="UTC",RLQ_FIXTURE_PORT=str(port),
             RLQ_FIXTURE_CA=(root/"ca.pem").read_text())
    def command(name,*args):
        return [BIN,"--json","--vault",root/name,*args,"--yes"]
    def private(name):
        return dict(env,RELIQUARY_HOME=str(root/(name+"-state")))
    def save(name,window):
        return command(name,"save",f"https://fixture.invalid/{name}.bin","--sha256",digest,
                       "--limit","5MB/s","--between",window)
    names=[*disconnected,"changed","gate","opening"]
    for name in names:
        subprocess.run(command(name,"vault","create"),env=private(name),check=True,capture_output=True)
    start=now()
    boundary=start.replace(second=0,microsecond=0)+timedelta(minutes=1 if start.second<46 else 2)
    time.sleep(max(0,(boundary-start).total_seconds()-32))
    closed=f"{boundary-timedelta(hours=1):%H:%M}-{boundary:%H:%M}"
    opening=f"{boundary:%H:%M}-{boundary+timedelta(hours=1):%H:%M}"
    reopen=boundary+timedelta(minutes=1)
    overnight=f"{reopen:%H:%M}-{boundary:%H:%M}"
    jobs={}
    try:
        for name in names:
            window=overnight if name in continuous else closed if name in disconnected else opening
            jobs[name]=subprocess.Popen(save(name,window),
                env=private(name),stdout=subprocess.PIPE,stderr=subprocess.PIPE)
        while now()<boundary:
            assert all(p.poll() is None for p in jobs.values()),calls
            time.sleep(.1)
        for name,event in disconnected.items():
            assert event.wait(3), (name, "stalled connection remained open outside hours", calls)
        for name,status in [("gate",10),("changed",4),("opening",0)]:
            p=jobs[name]
            out,err=p.communicate(timeout=20)
            assert p.returncode==status,(out,err,calls)
            trace=[(kind,t) for path,kind,t in calls if path==f"/{name}.bin"]
            assert any(k=="HEAD" and t<boundary for k,t in trace),trace
            assert any(k=="HEAD" and t>=boundary for k,t in trace),trace
            assert all(k=="HEAD" or (status==0 and t>=boundary) for k,t in trace),trace
        for name in ("closing","headers"):
            p=jobs[name]
            p.send_signal(signal.SIGINT)
            p.communicate(timeout=2)
            assert p.returncode==130
            assert not list((root/name/"models").iterdir())
            result=subprocess.run(save(name,opening),env=private(name),capture_output=True,timeout=25,check=True)
            assert json.loads(result.stdout)["data"]["reused_bytes"]==chunk
            assert [k for path,k,t in calls if path==f"/{name}.bin" and k!="HEAD"]==[0,chunk,chunk],calls
        for name,status in [("resume",0),("replaced",4)]:
            p=jobs[name]
            out,err=p.communicate(timeout=85)
            assert p.returncode==status,(out,err,calls)
            trace=[(k,t) for path,k,t in calls if path==f"/{name}.bin"]
            assert [k for k,t in trace if k!="HEAD" and t<boundary]==[0,chunk],trace
            assert all(k=="HEAD" or not boundary<=t<reopen for k,t in trace),trace
            after=[k for k,t in trace if t>=reopen]
            assert after and after[0]=="HEAD",trace
            assert [k for k in after if k!="HEAD"]==([chunk] if status==0 else []),trace
            if status:
                assert not list((root/name/"models").iterdir())
        print("Same-process reopening resumed only the missing tail and refused a changed source")
        print("Real UTC minute boundary passed, stalled header and body disconnects, interrupt, checkpoint reuse, refreshed denial and changed ETag")
    finally:
        for p in jobs.values():
            if p.poll() is None:
                p.kill()
                p.wait()

with tempfile.TemporaryDirectory() as tmp,ThreadingHTTPServer(("127.0.0.1",0),Origin) as server:
    root=Path(tmp).resolve()
    server.socket=tls(root).wrap_socket(server.socket,server_side=True)
    threading.Thread(target=server.serve_forever,daemon=True).start()
    try:
        trial(root,server.server_port)
    finally:
        server.shutdown()
