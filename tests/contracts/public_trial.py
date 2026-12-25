"""Explicit private trial. Requires the owner's prior download approval."""
from pathlib import Path
import signal
import json
import shutil
import hashlib
import subprocess
import sys
import time

ROOT=Path.cwd()
CLI=ROOT/"target/release/rlq"
REPO="Qwen/Qwen3-0.6B"
REV="c1899de289a04d12100db370d81485cdf75e47ca"
SIZE=1503300328
HASH="f47f71177f32bcd101b7573ec9171e6a57f4f4d31148d38e382306f42996874b"
FILES=["model.safetensors","LICENSE","config.json","tokenizer_config.json"]


def run(base,phase):
    assert base.is_dir() and base.stat().st_mode & 0o077 == 0
    vault=base/"vault"
    env=dict(PATH="/usr/bin:/bin",HOME=str(base),RELIQUARY_HOME=str(base/"records"))
    def cli(*args,expected=0):
        r=subprocess.run([CLI,"--json","--vault",vault,*args],capture_output=True,env=env,timeout=1800)
        if not r.stdout:
            raise RuntimeError(("No output",r.returncode))
        answer=json.loads(r.stdout)
        if r.returncode != expected:
            raise RuntimeError((r.returncode,answer.get("error",{}).get("code")))
        return answer.get("data")
    args=["save",REPO,"--revision",REV,"--name","trial"]
    for f in FILES:
        args+=["--include",f]
    if not vault.exists():
        cli("vault","create","--name","Trial","--yes")
    if phase=="plan":
        plan=cli(*args,"--dry-run")
        assert plan["network"] and not plan["execution"] and not plan["disclosure"]
        assert SIZE<=plan["download_bytes"]<=SIZE+65536
        assert HASH in json.dumps(plan) and REV in json.dumps(plan)
        assert "apache-2.0" in json.dumps(plan)
        print("Plan OK",plan["download_bytes"],plan["peak_bytes"],flush=True)
        with (base/"plan.json").open("x") as dst:
            json.dump(plan,dst)
        return
    if phase=="interrupt":
        assert shutil.disk_usage(base).free >= 9 << 30
        with subprocess.Popen([CLI,"--json","--vault",vault,"--apply-plan",base/"plan.json",
                               "--yes",*args],env=env,stdout=subprocess.PIPE,stderr=subprocess.PIPE) as child:
            try:
                deadline = time.monotonic()+600
                while time.monotonic() < deadline and child.poll() is None:
                    if any(p.stat().st_size >= 512 << 20 for p in
                           (vault/".reliquary/staging").rglob("data.part")):
                        break
                    time.sleep(.025)
                else:
                    raise RuntimeError(("checkpoint not reached",child.poll()))
                start = time.monotonic()
                child.send_signal(signal.SIGINT)
                out, _ = child.communicate(timeout=2)
                elapsed = time.monotonic()-start
                assert child.returncode==130 and elapsed<2
                assert json.loads(out)["error"]["code"]=="CANCELLED"
            finally:
                if child.poll() is None:
                    child.kill()
        assert not list((vault/"models").iterdir())
        parts = [json.loads(p.read_bytes()) for p in (vault/".reliquary/staging").rglob("data.part.json")]
        committed = sum(part[-1]["end"] for part in parts if part)
        assert (512<<20) <= committed < SIZE
        cli("--apply-plan",base/"plan.json","--yes",*args,expected=4)
        before = json.loads((base/"plan.json").read_text())
        fresh = cli(*args,"--dry-run")
        assert fresh["plan_id"] != before["plan_id"]
        for k in ("input","remote","network","execution","disclosure","vault_id","download_bytes"):
            assert fresh[k] == before[k], k
        with (base/"resume.json").open("x") as dst:
            json.dump(fresh,dst)
        print("Cancelled",round(elapsed,3),"seconds, durable bytes",committed,flush=True)
        return committed
    if phase=="transfer":
        assert shutil.disk_usage(base).free>=6<<30
        start=time.monotonic()
        approved = base/"resume.json" if (base/"resume.json").exists() else base/"plan.json"
        data=cli("--apply-plan",approved,"--yes",*args)
        print("Transfer and seal",round(time.monotonic()-start,2),data["model_id"],flush=True)
        return data["reused_bytes"]
    assert phase=="verify"
    env["RELIQUARY_OFFLINE"]="1"
    folder=next((vault/"models/trial").iterdir())
    payload=folder/"files/model.safetensors"
    with payload.open("rb") as f:
        assert hashlib.file_digest(f,"sha256").hexdigest()==HASH
    assert cli("check","trial","--no-repair")["intact"]
    subprocess.run(["shasum","-a","256","-c","SHA256SUMS"],env=env,cwd=folder,check=True)
    manifest=json.loads((folder/"model.json").read_bytes())
    assert manifest["source"]["revision"]==REV
    assert manifest["licence"]["id"]=="apache-2.0"
    assert all(f["matched_publisher"] for f in manifest["files"])
    print("Offline evidence OK",HASH)


if __name__=="__main__":
    run(Path(sys.argv[1]).resolve(strict=True),sys.argv[2])
