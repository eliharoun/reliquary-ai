"""F36. Isolated interactive plain-mode tests, with an actual PTY."""
import json
import os
from pathlib import Path
import pty
import select
import subprocess
import tempfile
import time


def run(root, binary, selection, expected, response, known=False):
    master, slave = pty.openpty()
    env = dict(RELIQUARY_HOME=str(root/"private"), RELIQUARY_VAULT=str(root/"vault"),
               RELIQUARY_OFFLINE="1", HOME=str(root), NO_COLOR="1", TERM="dumb")
    if known:
        del env["RELIQUARY_VAULT"]
        env["RELIQUARY_HOME"] = str(root/"local")
        before = (root/"local/drives.json").read_bytes()
    with subprocess.Popen([binary, "--plain"], env=env, stdin=slave, stdout=slave,
                          stderr=slave, close_fds=True) as child:
        try:
            data = bytearray()
            end = time.monotonic()+10
            sent = False
            while time.monotonic() < end:
                if select.select([master], [], [], .1)[0]:
                    data.extend(os.read(master, 4096))
                    if not sent and b"Choose an action" in data:
                        os.write(master, selection+b"\n")
                        sent = True
                elif child.poll() is not None:
                    break
            assert child.poll() == expected, bytes(data)
            assert response in data and b"\x1b" not in data
            if known:
                assert b"Available space" in data and b"rlq check" in data
                assert data.index(b"Available space") < data.index(b"Choose an action")
                assert before == (root/"local/drives.json").read_bytes()
            else:
                assert not (root/"private").exists()
        finally:
            if child.poll() is None:
                child.kill()
            os.close(master)
            os.close(slave)


def deletion(root, binary):
    env = dict(RELIQUARY_HOME=str(root/"local"), RELIQUARY_VAULT=str(root/"vault"),
               RELIQUARY_OFFLINE="1", HOME=str(root), NO_COLOR="1", TERM="dumb")
    def invoke(*args):
        result = subprocess.run([binary,"--json",*args], env=env, check=True, capture_output=True)
        return json.loads(result.stdout)["data"]

    source=root/"original"
    source.mkdir()
    (source/"content").write_bytes(b"preserve")
    invoke("vault","create","--yes")
    model=invoke("add",source,"--yes")["model_id"]
    run(root, binary, b"9", 130, model.encode(), known=True)
    run(root, binary, b"10", 0, b"No verified runtime", known=True)
    run(root, binary, b"11\n1\nWhat fits?", 0, b"No qualified helper", known=True)
    run(root, binary, b"11\n4", 130, b"Cancelled", known=True)
    run(root, binary, b"11\n2\ndemo:latest\n1\nsentinel", 0, b"Offline mode is on", known=True)
    run(root, binary, b"5\n1", 0, b"No default vault", known=True)
    run(root, binary, b"5\n2\nn", 130, b"Change the default vault", known=True)
    run(root, binary, b"5\n7", 130, b"Cancelled", known=True)
    run(root, binary, b"5\n11\n", 130, b"Explicit approval required", known=True)
    invoke("save","--later","example/fixture","--yes")
    run(root, binary, b"5\n8\nn", 130, b"example/fixture", known=True)
    assert not invoke("settings")["source_alerts"]
    run(root, binary, b"2", 0, b"Publisher checks at save time", known=True)
    assert not (root/"local/config.toml").exists()
    for details in ([],["--details"]):
        p=subprocess.run([binary,"--plain","settings","get",*details],env=env,check=True,capture_output=True)
        assert (b'"default_vault"' in p.stdout)==bool(details)
    for alias in ("rlq","reliquary","rlq-recover"):
        p=subprocess.run([Path("target/debug")/alias,"--bad-option"],env=env,capture_output=True)
        assert p.returncode==2 and b"--help" in p.stderr and not p.stderr.startswith(b"{")
        if alias=="rlq-recover":
            assert b"rlq-recover --help" in p.stderr
    evidence=invoke("list",model)["evidence"]
    assert set(evidence)=={model}
    assert evidence[model]["matched"]==0 and evidence[model]["files"]==1
    assert evidence[model]["purpose"]=="archive"
    payload, = (root/"vault"/"models").glob("*/*/files/content")
    with payload.open("ab") as f:
        f.write(b"private")
    for args,warning in [
        (["recovery","discard-tails",model], b"export-tails"),
        (["remove",model,"--now"], b"cannot be undone"),
    ]:
        for response,code in (("",130),("yes",130),("other",130),(model,0)):
            master, slave = pty.openpty()
            with subprocess.Popen([binary,"--plain",*args,"--yes","--permanently"],
                                  env=env,stdin=slave,stdout=slave,stderr=slave) as child:
                try:
                    output=bytearray()
                    deadline=time.monotonic()+15
                    while b"Type the displayed confirmation ID" not in output:
                        assert time.monotonic()<deadline and child.poll() is None, output
                        if select.select([master],[],[],.2)[0]:
                            output.extend(os.read(master,4096))
                    assert model.encode() in output and warning in output
                    os.write(master,response.encode()+b"\n")
                    assert child.wait(timeout=15)==code
                finally:
                    if child.poll() is None:
                        child.kill()
                    os.close(master)
                    os.close(slave)
            if args[0]=="remove":
                assert len(invoke("list")["models"])==int(code!=0)
            else:
                assert payload.read_bytes()==(b"preserve" if code==0 else b"preserveprivate")
            assert (source/"content").read_bytes()==b"preserve"


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as d:
        for name in ("rlq", "reliquary"):
            binary = Path("target/debug")/name
            run(Path(d).resolve(), binary, b"9", 130, b"Cancelled")
            run(Path(d).resolve(), binary, b"6", 0, b"--dry-run")
            run(Path(d).resolve(), binary, b"8", 0, b"No candidates")
    print("Both aliases passed plain terminal help, discovery and cancellation")
    with tempfile.TemporaryDirectory() as d:
        deletion(Path(d).resolve(),Path("target/debug/rlq"))
    print("Tail discard and typed deletion refused blank, yes and wrong ID before exact confirmation")
