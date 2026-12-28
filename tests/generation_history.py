"""Synthetic, signed history can rank verified candidates but never authorize them."""
from base64 import b64encode
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
import json
import subprocess


def measured(runtime, proof, **changes):
    observation = {k:proof[k] for k in ("date","visible_tokens","measured_millitokens_per_second","chat_passed") if k in proof}
    return dict(runtime,generated_text=True,previous_generation=observation,**changes)


def exercise(root, vault, auto, older, check, drill, public):
    pin_file, = (root/"state").glob("*.pin")
    pin = json.loads(pin_file.read_bytes())
    key = Ed25519PrivateKey.from_private_bytes((root/"state/identity.key").read_bytes())
    state = vault/".reliquary/state"/(auto["model_id"]+".json")
    memory = int(subprocess.check_output(["/usr/sbin/sysctl","-n","hw.memsize"]))
    proof = dict(pin=pin, inputs_sha256=auto["inputs"]["inputs_sha256"],
                 template_sha256=auto["inputs"]["template_sha256"],
                 context=4096, memory_class_gib=1 << (memory.bit_length()-31),
                 backend="metal", outcome="generated_text", visible_tokens=8,
                 test="chat-v1", measured_millitokens_per_second=1200,
                 date="2025-01-02T03:04:05Z",
                 **{k:older[k] for k in ("target","version","server_sha256","signer",
                                         "manifest_sha256","source_manifest_sha256")})

    def write(row, *, domain=b"Reliquary-ai generated text v1\n", signer=key):
        raw=json.dumps(row,sort_keys=True)
        sig=b64encode(signer.sign(domain+raw.encode())).decode()
        state.write_text(json.dumps(dict(extra="preserve",generations=[dict(record=raw,signature=sig)])))

    assert not state.exists()
    write(proof)
    chosen=check()
    assert chosen["runtime"]==measured(older,proof,pinned=False)
    assert drill()==chosen
    assert check("--engine-version","v1.9.0")["runtime"]==measured(older,proof)
    held=json.loads(state.read_text())["generations"]
    for passed,label in [(None,"unrecorded"),(False,"failed"),(True,"passed")]:
        sample=dict(proof,visible_tokens=12,measured_millitokens_per_second=1005)
        if passed is not None:
            sample.update(chat_passed=passed)
        write(sample)
        assert check()["runtime"]==measured(older,sample,pinned=False)
        assert drill()["runtime"]==measured(older,sample,pinned=False)
        for args,status in [(("run","sample","--dry-run"),0),(("check","--drill"),6)]:
            result=subprocess.run(["target/debug/rlq","--vault",vault,*args,"--verify-key",public],
                capture_output=True,timeout=30,env=dict(HOME=str(root),RELIQUARY_HOME=str(root/"state"),RELIQUARY_OFFLINE="1"))
            assert result.returncode==status
            output=(result.stdout+result.stderr).decode()
            for expected in [proof["date"],"12 visible tokens","1.005 tokens/s","Previous arithmetic check "+label]:
                assert expected in output,output
    newest=auto["runtime"]
    assert "previous_generation" not in newest
    latest=dict(proof,date="2025-02-02T03:04:05Z",chat_passed=False,**{k:newest[k] for k in
        ("version","manifest_sha256","source_manifest_sha256","server_sha256")})
    write(latest)
    recent=json.loads(state.read_text())["generations"]
    state.write_text(json.dumps(dict(generations=recent+held)))
    assert check()["runtime"]==measured(newest,latest)
    write(proof)
    copied_history(root,vault,auto,older,proof,write,state,check,drill)
    dependency=vault/"engines/llama.cpp"/older["version"]/older["target"]/"payload/leaf.dylib"
    original=dependency.read_bytes()
    dependency.write_bytes(original[::-1])
    check(code=6)
    assert drill()["status"]=="runtime_verification_failed"
    dependency.write_bytes(original)
    assert check()==chosen
    assert check("--engine-version","v1.10.0")["runtime"]==dict(auto["runtime"],pinned=True)
    assert check("--context","512")["runtime"]==auto["runtime"]
    maximum=dict(proof,visible_tokens=64)
    write(maximum)
    assert check()["runtime"]==measured(older,maximum,pinned=False)
    for change in [dict(visible_tokens=7),dict(visible_tokens=65),dict(outcome="ready"),dict(memory_class_gib=0),
                   dict(backend="cpu"),dict(test="unverified"),dict(measured_millitokens_per_second=0),
                   dict(date="yesterday"),dict(date="2999-01-01T00:00:00Z"),dict(pin=dict(pin,content="a"*64))]+[
                       {field:"0"*64} for field in ("manifest_sha256","server_sha256","signer",
                       "source_manifest_sha256","template_sha256","inputs_sha256")]:
        write(dict(proof,**change))
        assert check()==auto,change
    write(proof,signer=Ed25519PrivateKey.generate())
    assert check()==auto
    write(proof,domain=b"Reliquary-ai runtime inventory v1\n")
    assert check()==auto
    state.write_text('{"generations":[],"generations":[]}')
    assert check()==auto
    state.unlink()
    print("Signed history preference, pin precedence, stale inputs and untrusted record refusal passed")

def copied_history(root,vault,auto,older,proof,write,state,check,drill):
    backup=root/"generation-backup"
    env=dict(HOME=str(root),RELIQUARY_HOME=str(root/"state"),RELIQUARY_OFFLINE="1")
    def cli(where,*args,code=0):
        r=subprocess.run(["target/debug/rlq","--json","--vault",where,*args],
                         capture_output=True,env=env,timeout=45)
        assert r.returncode==code,(r.returncode,r.stdout[:350],r.stderr[:150])
        return json.loads(r.stdout).get("data")

    cli(backup,"vault","create","--yes")
    args=["copy",backup,"--model","sample"]
    saved=json.loads(state.read_bytes())["generations"]
    write(dict(proof,transcript="private"))
    private=json.loads(state.read_bytes())["generations"]
    def projected():
        report=cli(vault,"save","--plan","3GB","--for","coding")
        row,=report["copies"]
        assert "transcript" not in json.dumps(report)
        return row["peak_bytes"]
    without=projected()
    state.write_text(json.dumps(dict(extra="private",generations=private+saved)))
    plan=cli(vault,*args,"--dry-run")
    summary=plan["backup"]["generation_copy"]
    assert summary["count"]==1 and summary["bytes"]>0
    with_history=projected()
    named=cli(vault,"save","--plan","3GB","--for","coding","--to",backup)
    row,=named["copies"]
    assert row["peak_bytes"]==plan["peak_bytes"]>=with_history
    assert summary["bytes"]<=with_history-without<=2*summary["bytes"]
    assert cli(vault,"copy",backup,"--dry-run")["batch"][0]["backup"]["generation_copy"]==summary
    path=root/"copy-approval.json"
    path.write_text(json.dumps(plan))
    write(dict(proof,visible_tokens=9))
    cli(vault,"--apply-plan",path,"--yes",*args,code=4)
    assert not list((backup/"models").iterdir())
    state.write_text(json.dumps(dict(extra="private",generations=private+saved)))
    cli(vault,*args,"--yes")
    dest=backup/".reliquary/state"/state.name
    assert json.loads(dest.read_bytes())==dict(generations=saved)
    from hashlib import sha256
    assert sha256(dest.read_bytes()).hexdigest()==summary["sha256"]
    assert len(dest.read_bytes())==summary["bytes"]
    assert plan["copy_bytes"]==auto["inputs"]["weight_bytes"]+summary["bytes"]
    assert cli(vault,*args,"--dry-run")["copy_bytes"]==0
    preserved=root/"existing-state"
    cli(preserved,"vault","create","--yes")
    existing=preserved/".reliquary/state"/state.name
    existing.write_bytes(b'{"future_field":true}')
    assert "generation_copy" not in cli(vault,"copy",preserved,"--dry-run")["batch"][0]["backup"]
    cli(vault,"copy",preserved,"--yes")
    assert existing.read_bytes()==b'{"future_field":true}'
    import shutil
    shutil.copytree(vault/"engines",backup/"engines")
    assert check(where=backup)["runtime"]==measured(older,proof,pinned=False)
    assert drill(where=backup)==check(where=backup)
    write(dict(proof,pin=dict(proof["pin"],record="0"*64)))
    dest.write_bytes(state.read_bytes())
    assert not drill(where=backup)["runtime"]["generated_text"]
    assert not check(where=backup)["runtime"]["generated_text"]
    dest.write_text(json.dumps(dict(generations=saved)))
    acceptance=dest.with_suffix(".acceptance.json")
    original=acceptance.read_bytes()
    acceptance.write_bytes(b"{}")
    assert not check(where=backup)["runtime"]["generated_text"]
    acceptance.unlink()
    assert not check(where=backup)["runtime"]["generated_text"]
    acceptance.write_bytes(original)
    write(proof)
    print("Approved model copy bound signed evidence, excluded private state and required destination acceptance")
