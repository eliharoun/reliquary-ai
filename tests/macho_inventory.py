"""Compile only. Do not launch, import or dynamically load these fixtures."""
from base64 import b64encode
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
import json
import subprocess
import tempfile
from pathlib import Path
from runtime_inventory import fixture, sha


def exercise(root):
    vault = root / "vault"
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root/"state"), RELIQUARY_OFFLINE="1")
    def cli(*args):
        p = subprocess.run(["target/debug/rlq","--vault",vault,"--json",*args],
                           env=env,capture_output=True,timeout=15,check=True)
        return json.loads(p.stdout)["data"]
    cli("vault","create","--yes")
    private = Ed25519PrivateKey.generate()
    key = "ed25519:" + b64encode(private.public_key().public_bytes_raw()).decode()
    target = vault/"engines/llama.cpp/v1.2.3/macos-arm64-metal"
    base = target/"payload"
    base.mkdir(parents=True)
    (base/"LICENSE").write_text("fixture")
    def build(name, source, *args):
        subprocess.run(["/usr/bin/clang","-target","arm64-apple-macos13.3","-x","c","-",
                        *(["-x","none"] if name!="leaf.dylib" else []),*args,"-o",name],input=source.encode(),cwd=base,
                       check=True,timeout=40)
        (base/name).chmod(0o600)
    build("leaf.dylib","int value(void){return 1;}","-dynamiclib","-Wl,-install_name,@loader_path/leaf.dylib")
    build("mid.dylib","int value(void); int call(void){return value();}","-dynamiclib",
          "leaf.dylib","-Wl,-install_name,@rpath/mid.dylib")
    build("llama-server","int call(void); int main(void){return call();}",
          "mid.dylib","-Wl,-rpath,@executable_path")
    def review(expected, minimum="13.3"):
        record=json.loads(fixture()[1])
        record["minimum_os"]=minimum
        roles={"llama-server":"server","LICENSE":"notice"}
        record["files"]=[dict(path=p.name,role=roles.get(p.name,"library"),
                            size=p.stat().st_size,sha256=sha(p.read_bytes())) for p in sorted(base.iterdir())]
        raw=json.dumps(record,sort_keys=True).encode()
        (target/"engine.json").write_bytes(raw)
        (target/"engine.json.sig").write_bytes(b64encode(private.sign(b"Reliquary-ai runtime inventory v1\n"+raw)))
        before={p:p.lstat().st_mtime_ns for p in root.rglob("*")}
        item,=cli("engines","list","--verify-key",key)["engine_versions"][0]["inventories"]
        assert not item["execution"] and item["static_dependencies"]==expected, item
        assert before=={p:p.lstat().st_mtime_ns for p in root.rglob("*")}
    review("matched")
    review("unresolved","12.0")
    leaf=base/"leaf.dylib"
    leaf.rename(root/"missing")
    review("unresolved")
    (root/"missing").rename(leaf)
    mid=base/"mid.dylib"
    clean=mid.read_bytes()
    for name in [b"/tmp/outside",b"@loader_path/../evil"]:
        old=b"@loader_path/leaf.dylib"
        assert old in clean
        mid.write_bytes(clean.replace(old,name.ljust(len(old),b"\0")))
        review("unresolved")
    for at, field in [(4,0x01000007),(12,2),(16,4097),(20,1<<25),(36,0),(36,0xfffffffc)]:
        mid.write_bytes(clean[:at]+field.to_bytes(4,"little")+clean[at+4:])
        review("unresolved")
    mid.write_bytes(clean)
    review("matched")
    from engine_cache import exercise_cache
    exercise_cache(root,vault,"v1.2.3","macos-arm64-metal",key,target)
    print("Signed macOS executable, transitive dependencies, missing library, path and version refusal passed")


if __name__=="__main__":
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve())
