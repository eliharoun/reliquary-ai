"""Stage 3 scripted rehearsal only. Every path belongs to the temporary fixture."""
import tempfile
from pathlib import Path
import subprocess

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
    for name in ("first","second"):
        run(name,"vault","create","--yes")
    run("first","save",source,"--yes")
    assert "lesson" in run("first","list")
    assert "complete check passed" in run("first","check","lesson","--no-repair")
    assert "unconfirmed" in run("first","list")
    run("first","copy",root/"second","--yes")
    run("second","check","lesson","--no-repair")
    saved,=(root/"first/models").glob("*/*/files/notes.txt")
    backup,=(root/"second/models").glob("*/*/files/notes.txt")
    saved.write_bytes(b"x"+original[1:])
    preview=run("first","check","lesson","--dry-run")
    assert saved.read_bytes()!=original and "repair" in preview.lower()
    run("first","check","lesson","--yes")
    assert saved.read_bytes()==backup.read_bytes()==original
    assert "complete check passed" in run("first","check","lesson","--no-repair")
    assert "preservation" in run("first","run","lesson","--dry-run")
    print("Offline rehearsal completed. Same device, no user or generation proof.")

with tempfile.TemporaryDirectory() as folder:
    rehearsal(Path(folder).resolve())
