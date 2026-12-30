"""Read-only verification with an independently signed, inert runtime fixture."""
from pathlib import Path
import hashlib
import subprocess
import tempfile
import json

KEY = "ed25519:U7eWV1dMVcE3EEV/fTI8CD9KMnAF8dPUdEVTqt0j/Hg="
OTHER = "ed25519:TOby8WOCKZZyxQrqLwxh5JV9n0SlqXNnjPiHtCBiajE="
SIG = b"hRqhgp85XKKx6iSYPi6xT+OrSfDJdovOGIONssqC4pdEnN4wc6T71VrBY9ivCMvyYgsKgv/z42lShlD4iIKnCA=="

def sha(data):
    return hashlib.sha256(data).hexdigest()

def fixture():
    files = {"bin/llama-server": ("server",b"inert fixture"),
             "lib/libggml.dylib": ("library",b"inert library"),
             "LICENSE": ("notice",b"fixture notice")}
    record = dict(version=1,release="v1.2.3",target="macos-arm64-metal",commit="a"*40,
                  minimum_os="13.3",asset="llama-v1.2.3-bin-macos-arm64.tar.gz",
                  asset_bytes=123,asset_sha256="b"*64,
                  files=[dict(path=name,role=role,size=len(data),sha256=sha(data))
                         for name,(role,data) in files.items()])
    return files,json.dumps(record,sort_keys=True).encode()

def exercise(root):
    vault=root/"vault"
    env=dict(HOME=str(root),RELIQUARY_HOME=str(root/"state"),RELIQUARY_OFFLINE="1")
    def run(binary,*args,status=0):
        r=subprocess.run([Path("target/debug")/binary,"--vault",vault,"--json",*args],
                         env=env,capture_output=True,timeout=30)
        assert r.returncode==status,(args,r.returncode,r.stdout[:500],r.stderr[:250])
        assert str(root).encode() not in r.stdout and KEY.encode() not in r.stdout
        reply = json.loads(r.stdout)
        if status == 4 and args[:3] == ("engines", "list", "--verify-key"):
            assert reply["error"]["code"] == "IDENTITY_UNCONFIRMED"
        return reply.get("data")
    run("rlq","vault","create","--yes")
    files,raw=fixture()
    target=vault/"engines"/"llama.cpp"/"v1.2.3"/"macos-arm64-metal"
    payload=target/"payload"
    for name,(_,data) in files.items():
        path=payload/name
        path.parent.mkdir(parents=True,exist_ok=True)
        path.write_bytes(data)
    record=target/"engine.json"
    record.write_bytes(raw)
    signature=target/"engine.json.sig"
    signature.write_bytes(SIG)
    def stamps():
        return {p:p.lstat().st_mtime_ns for p in root.rglob("*")}
    args=["engines","list","--verify-key"]
    for binary in ("rlq","reliquary"):
        def check(status=0,key=KEY):
            before=stamps()
            result=run(binary,*args,key,status=status)
            assert before==stamps()
            return result
        unchecked=run(binary,"engines","list")["engine_versions"][0]
        assert not unchecked["verified"] and not unchecked.get("inventories")
        assert not unchecked["source_present"] and unchecked["source"] is None
        incomplete=target.parent/"repair"
        incomplete.mkdir(mode=0o700)
        item=run(binary,"engines","list")["engine_versions"][0]
        assert item["source_present"] and item["directories"]==["macos-arm64-metal"]
        check(4)  # Source inventory and detached signature are absent.
        source_record = target.parent / "source.json"
        source_record.write_bytes(b"{}")
        check(4)  # No detached source signature.
        source_record.unlink()
        incomplete.rmdir()
        for missing in (record, signature):
            saved = missing.read_bytes()
            missing.unlink()
            check(4)
            missing.write_bytes(saved)
        item,=check()["engine_versions"][0]["inventories"]
        assert item["manifest_sha256"]==sha(raw) and item["files"]==3
        assert item["static_dependencies"]=="unresolved"
        assert not item["publisher_digest"] and not item["execution"]
        assert item["recovery_verified"] is False
        assert "release_comparison" not in item
        partial=target/"repair"
        partial.mkdir(mode=0o700)
        check(6)
        partial.rmdir()
        assert item["cache_present"] is False and item["cache_peak_bytes"] > len(raw)
        before=stamps()
        run(binary,"engines","cache","v1.2.3","macos-arm64-metal","--verify-key",KEY,"--yes",status=2)
        assert before==stamps()
        key=item["cache_key"]
        assert len(key)==64 and set(key)<=set("0123456789abcdef")
        cache=root/"state"/("engine-cache-"+key)
        cache.mkdir(mode=0o700)
        for src in sorted(target.rglob("*")):
            dst=cache/src.relative_to(target)
            if src.is_dir():
                dst.mkdir(mode=0o700)
            else:
                dst.write_bytes(src.read_bytes())
                dst.chmod(0o600)
        cached,=check()["engine_versions"][0]["inventories"]
        assert cached["cache_present"] and cached["cache_peak_bytes"]==0 and not cached["execution"]
        lib=cache/"payload/lib/libggml.dylib"
        lib.chmod(0o644)
        check(6)
        lib.chmod(0o600)
        lib.write_bytes(b"wrong library")
        check(6)
        lib.write_bytes(b"inert library")
        injected=cache/"injected.dylib"
        injected.write_bytes(b"unlisted")
        check(6)
        injected.unlink()
        (cache/"engine.json.sig").write_bytes(SIG[::-1])
        check(4)
        (cache/"engine.json.sig").write_bytes(SIG)
        cache.chmod(0o755)
        check(6)
        cache.chmod(0o700)
        check()
        cache.rename(root/("detached-"+binary))
        cache.symlink_to(root/("detached-"+binary))
        check(6)
        cache.unlink()
        human=subprocess.run([Path("target/debug")/binary,"--vault",vault,*args,KEY],
                             env=env,capture_output=True,timeout=30)
        assert human.returncode==0 and b"no publisher checksum" in human.stdout
        assert b"have not been verified for execution" in human.stdout
        assert b"Estimated space for a private cache copy" in human.stdout
        check(4,OTHER)
        signature.write_bytes(SIG[::-1])
        check(4)
        signature.write_bytes(SIG)
        exe=payload/"bin/llama-server"
        exe.write_bytes(b"changed bytes")
        check(6)
        record.write_bytes(raw.replace(sha(b"inert fixture").encode(),sha(exe.read_bytes()).encode()))
        check(4)
        record.write_bytes(raw)
        exe.write_bytes(files["bin/llama-server"][1])
        dep=payload/"lib/libggml.dylib"
        dep.unlink()
        check(6)
        dep.symlink_to(exe)
        check(6)
        dep.unlink()
        dep.write_bytes(files["lib/libggml.dylib"][1])
        alias=root/"alias"
        alias.hardlink_to(dep)
        check(6)
        alias.unlink()
        extra=payload/"lib/extra.dylib"
        extra.write_bytes(b"extra")
        check(6)
        extra.unlink()
        switched=target.with_name("linux-x64-cpu")
        target.rename(switched)
        check(6)
        switched.rename(target)
        check()
    print("Offline engine inventory, untrusted key, tampering, dependency closure and target binding passed")

if __name__=="__main__":
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve())
