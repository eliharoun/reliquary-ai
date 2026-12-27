"""Stage 3 scripted rehearsal only. Every path belongs to the temporary fixture."""
import hashlib
import os
import pty
import select
import time
import tempfile
from pathlib import Path
import subprocess

def menu(root, env, answers, expected):
    master, slave = pty.openpty()
    try:
        with subprocess.Popen(["target/debug/rlq", "--plain", "--vault", root/"first"],
                              env=env, stdin=slave, stdout=slave, stderr=slave) as child:
            output = bytearray()
            deadline = time.monotonic()+30
            try:
                for prompt, reply in answers:
                    while prompt not in output:
                        assert time.monotonic()<deadline and child.poll() is None, output
                        if select.select([master], [], [], .2)[0]:
                            output.extend(os.read(master,4096))
                    if reply is not None:
                        os.write(master, os.fsencode(reply)+b"\n")
                assert child.wait(timeout=15)==expected,output
                assert b"\x1b" not in output
                return output
            finally:
                if child.poll() is None:
                    child.kill()
    finally:
        os.close(master)
        os.close(slave)


def snapshot(*folders):
    return {p: (p.stat().st_mtime_ns, hashlib.sha256(p.read_bytes()).digest())
            for folder in folders for p in folder.rglob("*") if p.is_file()}


def rehearsal(root):
    env=dict(RELIQUARY_HOME=str(root/"private"),RELIQUARY_OFFLINE="1",NO_COLOR="1")
    def run(drive,*args,status=0):
        p=subprocess.run(["target/debug/rlq","--plain","--vault",root/drive,*args],
                         capture_output=True,text=True,env=env,timeout=60)
        assert p.returncode==status,(args,p.returncode,p.stdout,p.stderr)
        text=p.stdout+p.stderr
        assert "\x1b" not in text
        return text
    source=root/"lesson"
    source.mkdir()
    original=b"harmless sample"
    (source/"notes.txt").write_bytes(original)
    for name in ("first","second","spare"):
        run(name,"vault","create","--yes")
    run("first","save",source,"--yes")
    assert "lesson" in run("first","list")
    assert "complete check passed" in run("first","check","lesson","--no-repair")
    assert "unconfirmed" in run("first","list")
    run("first","copy",root/"second","--yes")
    run("second","check","lesson","--no-repair")
    verify = [(b"Choose an action","13"),(b"exact model name","lesson"),
              (b"Choose the registered backup","1")]
    before=snapshot(root)
    shown=menu(root,env,verify+[(b"Backup  Full check passed",None)],0)
    assert b"same volume" in shown and shown.count(b"Full check passed")==2,shown
    several=verify[:2]+[(b"Choose the registered backup","3")]
    numbers=b"Enter backup numbers"
    shown=menu(root,env,several+[(numbers,"2, 1"),(b"Independent copies confirmed  1",None)],6)
    assert b"Copy missing" in shown and b"Vaults with verified files  2" in shown,shown
    for reply,status in [("",130),("1,1",2),("0",2),("1,3",2),("1,",2),("+1",2)]:
        menu(root,env,several+[(numbers,reply)],status)
    menu(root,env,verify[:2]+[(b"Choose the registered backup","4")],130)
    assert snapshot(root)==before
    saved,=(root/"first/models").glob("*/*/files/notes.txt")
    backup,=(root/"second/models").glob("*/*/files/notes.txt")
    saved.write_bytes(b"x"+original[1:])
    before=snapshot(root)
    shown=menu(root,env,verify+[(b"Backup  Full check passed",None)],6)
    assert b"Source  Files damaged or incomplete" in shown, shown
    assert snapshot(root)==before
    preview=run("first","check","lesson","--dry-run")
    assert saved.read_bytes()!=original and "repair" in preview.lower()
    steps = [(b"Choose an action","12"), (b"exact model name","lesson"),
             (b"backup vault",root/"second"), (b"spare vault",root/"spare")]
    before = snapshot(root)
    menu(root,env,steps[:1]+[(b"exact model name","")],130)
    menu(root,env,steps[:2]+[(b"backup vault","")],130)
    menu(root,env,steps[:3]+[(b"spare vault","")],130)
    for answer in ["","n"]:
        shown = menu(root,env,steps+[(b"Explicit approval required",answer)],130)
        for message in (b"Recover a new copy",b"same volume",b"Source vault",
                        b"Backup vault",b"Destination",os.fsencode(root/"spare")):
            assert message in shown,shown
    assert snapshot(root)==before
    sources = snapshot(root/"first"/"models",root/"second"/"models")
    menu(root,env,steps+[(b"Explicit approval required","y")],0)
    restored,=(root/"spare/models").glob("*/*/files/notes.txt")
    assert hashlib.sha256(restored.read_bytes()).digest()==hashlib.sha256(original).digest()
    assert snapshot(root/"first"/"models",root/"second"/"models")==sources
    assert "complete check passed" in run("spare","check","lesson","--no-repair")
    before = snapshot(root)
    menu(root,env,steps+[(b"already contains",None)],130)
    assert snapshot(root)==before
    run("first","check","lesson","--yes")
    assert saved.read_bytes()==backup.read_bytes()==original
    assert "complete check passed" in run("first","check","lesson","--no-repair")
    assert "preservation" in run("first","run","lesson","--dry-run")
    before=snapshot(root)
    shown=menu(root,env,several+[(numbers,"1,2"),(b"Independent copies confirmed  1",None)],0)
    assert b"Vaults with verified files  3" in shown,shown
    assert snapshot(root)==before
    print("Offline rehearsal completed. Same device, no user or generation proof.")

with tempfile.TemporaryDirectory() as folder:
    rehearsal(Path(folder).resolve())
