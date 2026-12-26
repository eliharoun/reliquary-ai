"""Synthetic, signed history can rank verified candidates but never authorize them."""
from base64 import b64encode
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
import json
import subprocess


def exercise(root, vault, auto, older, check, drill):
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
    assert chosen["runtime"]==dict(older,pinned=False,generated_text=True)
    assert drill()==chosen
    assert check("--engine-version","v1.9.0")["runtime"]==dict(older,generated_text=True)
    held=json.loads(state.read_text())["generations"]
    newest=auto["runtime"]
    write(dict(proof,date="2025-02-02T03:04:05Z",**{k:newest[k] for k in
        ("version","manifest_sha256","source_manifest_sha256","server_sha256")}))
    recent=json.loads(state.read_text())["generations"]
    state.write_text(json.dumps(dict(generations=recent+held)))
    assert check()["runtime"]==dict(newest,generated_text=True)
    write(proof)
    dependency=vault/"engines/llama.cpp"/older["version"]/older["target"]/"payload/leaf.dylib"
    original=dependency.read_bytes()
    dependency.write_bytes(original[::-1])
    check(code=6)
    assert drill()["status"]=="runtime_verification_failed"
    dependency.write_bytes(original)
    assert check()==chosen
    assert check("--engine-version","v1.10.0")["runtime"]==dict(auto["runtime"],pinned=True)
    assert check("--context","512")["runtime"]==auto["runtime"]
    for change in [dict(visible_tokens=7),dict(outcome="ready"),dict(memory_class_gib=0),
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
