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
    build("llama-server","int storage[2048]; int call(void); int main(void){return storage[0]+call();}",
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
    # Bind each malformed image to a fresh signed inventory. A checksum
    # failure must never substitute for rejection by the layout inspector.
    def check_layout(file):
        raw=file.read_bytes()
        def number(at,width=4):
            return int.from_bytes(raw[at:at+width],"little")
        commands={}
        at=32
        for _ in range(number(16)):
            kind=number(at)
            key=raw[at+8:at+24].rstrip(b"\0") if kind==0x19 else kind
            commands[key]=at
            at+=number(at+4)
        text=commands[b"__TEXT"]
        code=text+72
        link=commands[b"__LINKEDIT"]
        sig=commands[0x1d]
        symbols=commands[2]
        dynamic=commands[0xb]
        starts=commands[0x26]
        cases=[
            (24,4,number(24)|0x20000),   # executable stack
            (text+56,4,7), (text+60,4,7),
            (text+32,8,(1<<64)-1), (text+48,8,len(raw)+1),
            (text+68,4,1), (code+16,4,0), (code+48,4,0),
            (code+40,8,len(raw)), (code+52,4,64),
            (link+24,8,number(text+24,8)), (link+40,8,0),
            (link+56,4,5), (link+60,4,5),
            (symbols+8,4,0),(symbols+12,4,0xffffffff),
            (symbols+16,4,number(sig+8)), (dynamic+28,4,0xffffffff),
            (dynamic+60,4,0xffffffff), (starts+8,4,number(symbols+8)),
            (sig+8,4,0), (sig+12,4,0), (sig+12,4,len(raw)),
        ]
        if file.name=="llama-server":
            entry=commands[0x80000028]+8
            cases.extend([(24,4,number(24)&~0x200000),(entry,8,0),
                          (entry,8,number(entry,8)+1),
                          (entry,8,number(code+48)+number(code+40,8)),
                          (entry,8,number(link+40,8))])
        for offset,width,value in cases:
            assert number(offset,width)!=value
            file.write_bytes(raw[:offset]+value.to_bytes(width,"little")+raw[offset+width:])
            try:
                review("unresolved")
            except AssertionError as error:
                raise AssertionError((file.name,offset,width,value)) from error
        file.write_bytes(raw)
        review("matched")
    check_layout(base/"llama-server")
    check_layout(base/"mid.dylib")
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
