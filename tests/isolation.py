"""macOS qualification experiment. No public endpoints, DNS or model processes."""
import socket
import subprocess
import sys
import json
import tempfile

def probe(kind, family, profile):
    with socket.socket(family, kind) as listener:
        host = "::1" if family == socket.AF_INET6 else "127.0.0.1"
        listener.bind((host, 0))
        listener.settimeout(0.5)
        udp = kind == socket.SOCK_DGRAM
        if not udp:
            listener.listen()
        cmd = [sys.executable, "-ISB", "-c", """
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
            cmd = ["/usr/bin/sandbox-exec", "-p",
                   profile] + cmd
        result = subprocess.run(cmd,
                                input=b"control",capture_output=True,env={"LC_ALL":"C"},timeout=5)
        try:
            if udp:
                return listener.recv(16)==b"control"
            conn,_ = listener.accept()
            conn.close()
            return True
        except TimeoutError:
            result.check_returncode()
            if result.stdout==b"denied\n":
                return False
            return None

def private_ipc():
    # Allow just a disposable named IPC endpoint. Pass no extra descriptors.
    with tempfile.TemporaryDirectory(dir="/private/tmp") as tmp, socket.socket(socket.AF_UNIX) as listener:
        path=tmp+"/ipc"
        listener.bind(path)
        listener.listen()
        listener.settimeout(2)
        profile=('(version 1)(allow default)(deny network-outbound)'
                 '(allow network-outbound (remote unix-socket (literal "' + path + '")))')
        subprocess.run(["/usr/bin/sandbox-exec","-p",profile,sys.executable,"-ISB","-c",
                        "import sys,socket;s=socket.socket(socket.AF_UNIX);s.connect(sys.argv[1]);s.sendall(b'ok')",
                        path],check=True,env={},timeout=5,close_fds=True)
        conn,_=listener.accept()
        with conn:
            conn.settimeout(2)
            assert conn.recv(2)==b"ok"
        loopback(profile)

def loopback(profile):
    report={"unix_ipc": True}
    for family in (socket.AF_INET,socket.AF_INET6):
        for kind in (socket.SOCK_STREAM,socket.SOCK_DGRAM):
            control=probe(kind,family,None)
            assert control is True
            blocked=probe(kind,family,profile)
            report[family.name+"."+kind.name]="blocked" if blocked is False else "reachable" if blocked else "untested"
    print(json.dumps(report))
    assert "reachable" not in report.values()

if __name__=="__main__":
    assert sys.platform=="darwin"
    private_ipc()
