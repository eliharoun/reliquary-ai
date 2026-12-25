"""F36. CLI output only. Does not simulate a screen reader."""
import json
from pathlib import Path
import subprocess
import tempfile

def command(name,language,*args):
    return subprocess.run([Path("target/debug")/name,*args],capture_output=True,timeout=20,
        env={"RELIQUARY_HOME":str(root/"private"),"RELIQUARY_OFFLINE":"1",
             "COLUMNS":"80","NO_COLOR":"1","RELIQUARY_LANGUAGE":language})

with tempfile.TemporaryDirectory() as tmp:
    root=Path(tmp).resolve()
    for binary in ("rlq","reliquary"):
        raw=command(binary,"en","--help").stdout
        assert raw and max(map(len,raw.decode().splitlines()))<=80
        assert raw==command(binary,"../../../untrusted","--help").stdout
        sample=command(binary,"en-XA","--help").stdout.decode()
        assert "⟦" in sample and "\x1b" not in sample
        for language in ("en-XA","en"):
            result=command(binary,language,"--json","--bad-option")
            err=json.loads(result.stdout)
            assert result.returncode==2 and not err["ok"]
            if language=="en-XA":
                code=err["error"]["code"]
            else:
                assert code==err["error"]["code"]
        assert not list(root.iterdir())
    print("English compact width, fallback, pseudo-language and error ID stability passed")
