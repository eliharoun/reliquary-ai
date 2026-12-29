"""Select connected registered vaults with real terminal input."""
import json
import os
from pathlib import Path
import pty
import select
import subprocess
import tempfile
import time

def check(root):
    env=dict(RELIQUARY_HOME=str(root/"home"),RELIQUARY_OFFLINE="1",NO_COLOR="1",TERM="dumb",HOME=str(root))
    first=root/"one"
    second=root/"two"
    sample=root/"sample"
    sample.mkdir()
    # macOS temporary roots begin with /private. The list after selection
    # includes drive paths, so use a distinct marker for file contents.
    payload = b"private-vault-payload-" + os.urandom(16).hex().encode()
    (sample/"note").write_bytes(payload)
    def run(*args,code=0):
        p=subprocess.run(["target/debug/rlq","--json",*args],env=env,capture_output=True,timeout=15)
        assert p.returncode==code,(args,p.stdout[:320])
        return json.loads(p.stdout)
    a=run("vault","create",first,"--name","Travel","--yes")["data"]["vault_id"]
    b=run("vault","create",second,"--name","Archive","--yes")["data"]["vault_id"]
    run("--vault",first,"add",sample,"--yes")
    ambiguous=run("list",code=4)["error"]
    assert sorted(ambiguous["vault_ids"])==sorted([a,b])
    def snapshot():
        return {p:p.stat().st_mtime_ns for p in root.rglob("*")}
    before=snapshot()
    def interactive(binary,args,choices,code,swap=False):
        m,s=pty.openpty()
        with subprocess.Popen([Path("target/debug")/binary,"--plain",*args],env=env,
                stdin=s,stdout=s,stderr=s) as proc:
            data=bytearray()
            try:
                end=time.monotonic()+12
                sent=0
                while time.monotonic()<end:
                    if select.select([m],[],[],.1)[0]:
                        data.extend(os.read(m,8192))
                        if data.count(b"Choose a connected vault")+data.count(b"Choose an action")>sent and sent<len(choices):
                            if sent==0:
                                assert b"Choose a connected vault" in data
                                assert b"Travel" in data and b"Archive" in data and b"GB" in data
                                assert a.encode() in data and b.encode() in data
                                assert os.fsencode(root) not in data
                                if swap:
                                    first.rename(root/"gone")
                                    second.rename(first)
                            os.write(m,choices[sent].encode()+b"\n")
                            sent+=1
                        if b"Enter the full physical folder path" in data:
                            raise AssertionError("unexpected manual path prompt")
                    elif proc.poll() is not None:
                        break
                assert proc.poll()==code and sent==len(choices),bytes(data)
                assert b"\x1b" not in data and payload not in data
                return data
            finally:
                if proc.poll() is None:
                    proc.kill()
                os.close(m)
                os.close(s)
    selected=str(sorted([a,b]).index(a)+1)
    for binary in ["rlq","reliquary"]:
        assert b"sample" in interactive(binary,["list"],[selected],0)
        assert b"sample" in interactive(binary,[],[selected,"2"],0)
        assert b"Cancelled" in interactive(binary,["list"],["3"],130)
    assert snapshot()==before
    interactive("rlq",["list"],[selected],6,True)
    print("Connected choices, both aliases, explicit cancellation, script refusal and swapped path passed")

with tempfile.TemporaryDirectory() as tmp:
    check(Path(tmp).resolve())
