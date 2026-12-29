"""macOS qualification experiment. No public endpoints, DNS queries or model processes."""
import socket
import select
import subprocess
import sys
import sysconfig
import json
import tempfile
from pathlib import Path


def fixture_interpreter():
    # Framework launchers can exec a second binary. Start that interpreter
    # directly so the sandbox still grants exactly one program permission.
    framework = sysconfig.get_config_var("PYTHONFRAMEWORK")
    if not framework:
        return str(Path(sys.executable).resolve(strict=True))
    if framework not in ("Python", "Python3"):
        raise RuntimeError("Unknown Python framework")
    prefix = Path(sys.base_prefix).resolve(strict=True)
    binary = prefix / "Resources/Python.app/Contents/MacOS/Python"
    if binary.resolve(strict=True) != binary or not binary.is_file():
        raise RuntimeError("Expected a regular Python framework interpreter")
    return str(binary)


INTERPRETER = fixture_interpreter()


def sandbox(profile):
    if isinstance(profile, tuple):
        source, endpoint = profile
        work = Path(endpoint).parent
        # Python needs its interpreter libraries for the independent fixture.
        # Only the fixture adds this rule. Rust watcher tests use the exact profile.
        prefix = Path(sys.base_prefix).resolve(strict=True)
        source += '(allow file-read-data file-map-executable (subpath (param "TEST_LIB")))\n'
        extra = []
        framework = sysconfig.get_config_var("PYTHONFRAMEWORK")
        if framework:
            # Framework builds load the interpreter image beside lib/, not in it.
            if framework not in ("Python", "Python3"):
                raise RuntimeError("Unknown Python framework")
            image = prefix / framework
            if image.resolve(strict=True) != image or not image.is_file():
                raise RuntimeError("Expected a regular Python framework image")
            extra = ["-D", "TEST_IMAGE="+str(image)]
            source += '(allow file-read-data file-map-executable (literal (param "TEST_IMAGE")))\n'
        return ["/usr/bin/sandbox-exec", "-D", "RLQ_SOCKET="+endpoint,
                "-D", "RLQ_WORK="+str(work), "-D", "RLQ_PROGRAM="+INTERPRETER,
                "-D", "RLQ_KEY="+str(work.parent/"model"), "-D", "TEST_LIB="+str(prefix/"lib"), *extra,
                "-p", source]
    return ["/usr/bin/sandbox-exec", "-p", profile]


def probe(kind, family, profile):
    with socket.socket(family, kind) as listener:
        host = "::1" if family == socket.AF_INET6 else "127.0.0.1"
        listener.bind((host, 0))
        listener.settimeout(0.5)
        udp = kind == socket.SOCK_DGRAM
        if not udp:
            listener.listen()
        cmd = [INTERPRETER, "-ISB", "-c", """
import socket, sys
with socket.socket(socket.AF_INET6 if ":" in sys.argv[1] else socket.AF_INET,
                   socket.SOCK_DGRAM if sys.argv[3]=="udp" else socket.SOCK_STREAM) as sock:
    sock.settimeout(1)
    try:
        sock.connect((sys.argv[1],int(sys.argv[2])))
        sock.sendall(b"control")
    except PermissionError:
        print("denied")
""",host,str(listener.getsockname()[1]),"udp" if udp else "tcp"]
        if profile:
            cmd = sandbox(profile) + cmd
        result = subprocess.run(cmd,
                                input=b"control",capture_output=True,env={"LC_ALL":"C"},timeout=5)
        try:
            if udp:
                return listener.recv(16)==b"control"
            conn,_ = listener.accept()
            conn.close()
            return True
        except socket.timeout:
            result.check_returncode()
            if result.stdout==b"denied\n":
                return False
            return None

def unrelated_ipc(path,profile):
    """The single permitted Unix socket must not grant access to its sibling."""
    with socket.socket(socket.AF_UNIX) as listener:
        listener.bind(path)
        listener.listen()
        cmd=[INTERPRETER,"-ISB","-c","""
import socket,sys
with socket.socket(socket.AF_UNIX) as client:
    client.settimeout(1)
    try:
        client.connect(sys.argv[1])
        client.sendall(b"ipc")
    except PermissionError:
        print("denied")
""",path]
        subprocess.run(cmd,check=True,env={},timeout=5,close_fds=True)
        listener.settimeout(1)
        conn,_=listener.accept()
        with conn:
            conn.settimeout(1)
            assert conn.recv(3)==b"ipc"
        r=subprocess.run(sandbox(profile)+cmd,
                         check=True,capture_output=True,env={},timeout=5,close_fds=True)
        assert r.stdout==b"denied\n"
        assert not select.select([listener],[],[],0.25)[0]

def inherited(profile):
    """A preconnected disposable descriptor is explicitly inherited only for the control."""
    with socket.socket() as listener:
        listener.bind(("127.0.0.1",0))
        listener.listen()
        listener.settimeout(2)
        with socket.create_connection(listener.getsockname(),timeout=2) as client:
            conn,_=listener.accept()
            with conn:
                conn.settimeout(1)
                fd=client.fileno()
                assert fd>2
                client.set_inheritable(True)
                cmd=[INTERPRETER,"-ISB","-c","""
import os,errno,sys
try:
    os.write(int(sys.argv[1]),b"handle")
except OSError as e:
    if e.errno!=errno.EBADF:
        raise
    print("closed")
""",str(fd)]
                subprocess.run(cmd,check=True,env={},timeout=5,pass_fds=(fd,))
                assert conn.recv(6,socket.MSG_WAITALL)==b"handle"
                r=subprocess.run(sandbox(profile)+cmd,
                                 check=True,capture_output=True,env={},timeout=5,close_fds=True)
                assert r.stdout==b"closed\n"
                assert not select.select([conn],[],[],0.25)[0]

def private_ipc():
    # Allow just a disposable named IPC endpoint. Pass no extra descriptors.
    with tempfile.TemporaryDirectory(dir="/private/tmp") as tmp, socket.socket(socket.AF_UNIX) as listener:
        path=tmp+"/ipc"
        listener.bind(path)
        listener.listen()
        listener.settimeout(2)
        profile=('(version 1)(allow default)(deny network-outbound)'
                 '(allow network-outbound (remote unix-socket (literal "' + path + '")))')
        subprocess.run(["/usr/bin/sandbox-exec","-p",profile,INTERPRETER,"-ISB","-c",
                        "import sys,socket;s=socket.socket(socket.AF_UNIX);s.connect(sys.argv[1]);s.sendall(b'ok')",
                        path],check=True,env={},timeout=5,close_fds=True)
        conn,_=listener.accept()
        with conn:
            conn.settimeout(2)
            assert conn.recv(2)==b"ok"
        unrelated_ipc(tmp+"/other",profile)
        inherited(profile)
        loopback(profile)

def server_ipc():
    # Use the exact embedded watcher profile. The engine listens, the
    # unsandboxed gateway initiates the one permitted Unix connection.
    source = (Path(__file__).resolve().parents[1]/"crates/rlq-engine/src/supervision/macos.sb").read_text()
    with tempfile.TemporaryDirectory(dir="/private/tmp", prefix='rlq "test" ') as tmp:
        work = Path(tmp)/"private"
        work.mkdir(mode=0o700)
        model = Path(tmp)/"model"
        model.write_bytes(b"unchanged")
        (work/"link").symlink_to(model)
        unrelated = Path(tmp)/"unrelated"
        unrelated.write_bytes(b"must stay private")
        (work/"private-link").symlink_to(unrelated)
        path = str(work/"engine.sock")
        profile = (source, path)
        child = [INTERPRETER, "-ISB", "-c", """
import socket
from pathlib import Path
assert Path("../model").read_bytes() == b"unchanged"
for name in ("../unrelated", "private-link"):
    try:
        Path(name).read_bytes()
    except PermissionError:
        continue
    raise AssertionError("unexpected read")
for name in ("../model", "../new", "link"):
    try:
        Path(name).write_bytes(b"changed")
    except PermissionError:
        continue
    raise AssertionError("unexpected write")
Path("local").write_bytes(b"allowed")
for family,address in [(socket.AF_INET,("127.0.0.1",0)),(socket.AF_INET6,("::1",0)),
                       (socket.AF_UNIX,"sibling.sock")]:
    with socket.socket(family) as listener:
        try:
            listener.bind(address)
        except PermissionError:
            continue
        raise AssertionError("unexpected bind")
with socket.socket(socket.AF_UNIX) as listener:
    listener.settimeout(3)
    listener.bind("engine.sock")
    listener.listen()
    print("ready",flush=True)
    client,_ = listener.accept()
    with client:
        client.settimeout(1)
        assert client.recv(4)==b"ping"
        client.sendall(b"pong")
"""]
        with subprocess.Popen(sandbox(profile)+child, cwd=work, env={"LC_ALL":"C"},
                              stdout=subprocess.PIPE, close_fds=True) as proc:
            try:
                assert select.select([proc.stdout], [], [], 4)[0]
                assert proc.stdout.readline()==b"ready\n"
                with socket.socket(socket.AF_UNIX) as client:
                    client.settimeout(2)
                    client.connect(path)
                    client.sendall(b"ping")
                    assert client.recv(4)==b"pong"
                assert proc.wait(timeout=5)==0
            finally:
                if proc.poll() is None:
                    proc.kill()
        assert model.read_bytes()==b"unchanged" and not (Path(tmp)/"new").exists()
        assert (work/"local").read_bytes()==b"allowed"
        unrelated_ipc(tmp+"/other",profile)
        inherited(profile)
        loopback(profile)


def loopback(profile):
    report={"role":"server" if isinstance(profile,tuple) else "client","method":"sandbox-exec","unix_ipc":True,"unrelated_ipc":"blocked",
            "inherited":"closed_by_launcher","dns":"untested","qualification":"partial"}
    for family in (socket.AF_INET,socket.AF_INET6):
        for kind in (socket.SOCK_STREAM,socket.SOCK_DGRAM):
            control=probe(kind,family,None)
            assert control is True
            blocked=probe(kind,family,profile)
            report[family.name+"."+kind.name]="blocked" if blocked is False else "reachable" if blocked else "untested"
    print(json.dumps(report))
    assert all(report[f.name+"."+k.name]=="blocked"
               for f in (socket.AF_INET,socket.AF_INET6) for k in (socket.SOCK_STREAM,socket.SOCK_DGRAM))

def resolver_api():
    """Exercise the native DNS-SD connection API without a lookup or registration."""
    profile = Path("crates/rlq-engine/src/supervision/macos.sb").read_text()
    with tempfile.TemporaryDirectory(dir="/private/tmp") as root:
        work = Path(root)/"work"
        work.mkdir(mode=0o700)
        binary = Path(root)/"probe"
        subprocess.run(["/usr/bin/clang","-Wall","-Werror","-x","c","-","-o",binary],
                       check=True,timeout=30,input=b"""
#include <dns_sd.h>
#include <stdio.h>
int main(void) {
    DNSServiceRef ref;
    DNSServiceErrorType result = DNSServiceCreateConnection(&ref);
    if (result == kDNSServiceErr_NoError) DNSServiceRefDeallocate(ref);
    printf("%d\\n", (int)result);
    return 0;
}
""")
        restricted = ["/usr/bin/sandbox-exec","-D","RLQ_SOCKET="+str(work/"engine.sock"),
                      "-D","RLQ_WORK="+str(work),"-D","RLQ_PROGRAM="+str(binary),
                      "-D","RLQ_KEY="+str(work/"unused"),"-p",profile]
        def call(prefix):
            return int(subprocess.run(prefix+[binary],env={"LC_ALL":"C"},cwd=work,
                                      check=True,capture_output=True,timeout=8).stdout)
        assert call([])==0
        result = call(restricted)
        assert call([])==0
        assert result!=0, result
        print("DNS-SD connection failed under the server profile between successful controls",result)


def worker():
    from contextlib import ExitStack
    binary = str(Path("target/debug/rlq").resolve(strict=True))
    profile = Path("crates/rlq-engine/src/supervision/macos.sb").read_text()
    with tempfile.TemporaryDirectory(dir="/private/tmp") as work, ExitStack() as stack:
        controls = []
        request = bytearray()
        for family,host in [(socket.AF_INET,"127.0.0.1"), (socket.AF_INET6,"::1")]:
            for kind in [socket.SOCK_STREAM,socket.SOCK_DGRAM]:
                listener = stack.enter_context(socket.socket(family,kind))
                listener.bind((host,0))
                if kind==socket.SOCK_STREAM:
                    listener.listen()
                port = listener.getsockname()[1]
                assert port >= 49152
                controls.append(listener)
                request.extend(port.to_bytes(2,"big"))
        other = stack.enter_context(socket.socket(socket.AF_UNIX))
        other.bind(work+"/other.sock")
        other.listen()
        controls.append(other)
        restricted = ["/usr/bin/sandbox-exec", "-D", "RLQ_SOCKET="+work+"/engine.sock",
                      "-D", "RLQ_WORK="+work, "-D", "RLQ_PROGRAM="+binary,
                      "-D", "RLQ_KEY="+work+"/unused", "-p", profile]
        for prefix,data,expected in [(restricted,request,73),([],request,1),
                                     (restricted,request[:-1],1),(restricted,request+b"x",1),
                                     (restricted,bytes(8),1)]:
            result = subprocess.run(prefix+[binary,"--runtime-network-probe"],env={"LC_ALL":"C"},
                                    cwd=work, input=data, capture_output=True,timeout=4)
            assert result.returncode==expected and not result.stdout and not result.stderr, result
            assert not select.select(controls,[],[],0.05)[0]
        # Connect and close without issuing any resolver request. A profile
        # allowing this system socket must fail even if the sibling is denied.
        resolver="/private/var/run/mDNSResponder"
        with socket.socket(socket.AF_UNIX) as control:
            control.settimeout(1)
            control.connect(resolver)
        exposed = restricted[:-1]+[profile+'\n(allow network-outbound (remote unix-socket (literal "'+resolver+'")))']
        result = subprocess.run(exposed+[binary,"--runtime-network-probe"],env={"LC_ALL":"C"},
                                cwd=work,input=request,capture_output=True,timeout=4)
        assert result.returncode==1 and not result.stderr, result
        # Reproduce an accidental inherited channel without changing the profile.
        with ExitStack() as pair:
            inherited_fd, peer = map(pair.enter_context, socket.socketpair())
            peer.sendall(b"control")
            assert inherited_fd.recv(7)==b"control"
            import fcntl
            import os
            high = fcntl.fcntl(inherited_fd.fileno(),fcntl.F_DUPFD,200)
            pair.callback(os.close,high)
            assert high < 256
            for fd in (inherited_fd.fileno(),high):
                result = subprocess.run(restricted+[binary,"--runtime-network-probe"],env={"LC_ALL":"C"},
                                        cwd=work,input=request,capture_output=True,timeout=4,
                                        pass_fds=(fd,))
                assert result.returncode==1 and not result.stderr, result
        # A listener reachable under a deliberately relaxed test profile
        # must invalidate the entire result, even with all four IP paths blocked.
        relaxed = restricted[:-1]+[profile+'\n(allow network-outbound (remote unix-socket (literal "'+work+'/other.sock")))']
        result = subprocess.run(relaxed+[binary,"--runtime-network-probe"],env={"LC_ALL":"C"},
                                cwd=work,input=request,capture_output=True,timeout=4)
        assert result.returncode==1 and not result.stderr, result
        assert select.select(controls,[],[],0.5)[0]==[other]
        assert list(Path(work).iterdir())==[Path(work)/"other.sock"]
    print("Private CLI worker verified six denials and refused inherited sockets, unrestricted and malformed requests")


if __name__=="__main__":
    assert sys.platform=="darwin"
    private_ipc()
    server_ipc()
    resolver_api()
    worker()
