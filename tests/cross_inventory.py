"""Cross-link disposable ELF and PE images. Only the host verifier is executed."""
from base64 import b64encode
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
from pathlib import Path
import json
import subprocess
import tempfile
from runtime_inventory import sha, fixture

host = next(line.split()[1] for line in subprocess.check_output(["rustc","-vV"], text=True).splitlines() if line.startswith("host:"))
lld = Path(subprocess.check_output(["rustc","--print","sysroot"],text=True).strip())/"lib/rustlib"/host/"bin/rust-lld"


def trial(root, windows, arm):
    arch = "aarch64" if arm else "x86_64"
    cpu = "arm64" if arm else "x64"
    platform = "windows" if windows else "linux"
    triple = arch + ("-pc-windows-msvc" if windows else "-unknown-linux-gnu")
    loader = "/lib/ld-linux-aarch64.so.1" if arm else "/lib64/ld-linux-x86-64.so.2"
    vault = root/"vault"
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root/"home"), RELIQUARY_OFFLINE="1")
    def run(*args):
        p=subprocess.run(["target/debug/rlq","--vault",vault,"--json",*args],env=env,
                         capture_output=True,timeout=20,check=True)
        return json.loads(p.stdout)["data"]
    run("vault","create","--yes")
    key = Ed25519PrivateKey.generate()
    public="ed25519:"+b64encode(key.public_key().public_bytes_raw()).decode()
    target=f"{platform}-{cpu}-cpu"
    engine=vault/"engines/llama.cpp/v1.2.3"/target
    base=engine/"payload"
    base.mkdir(parents=True)
    (base/"LICENSE").write_text("fixture")
    leaf,mid,server=("leaf.dll","middle.dll","llama-server.exe") if windows else ("leaf.so","middle.so","llama-server")
    def build(name,source,dep=None):
        obj=root/(name+".o")
        subprocess.run(["clang","--target="+triple,"-x","c","-c","-","-o",obj,
                        "-ffreestanding","-fno-stack-protector",*([] if windows else ["-fPIC"])],
                       input=source.encode(),check=True,timeout=25)
        if windows:
            command=[lld,"-flavor","link",obj,"/nodefaultlib","/out:"+name,"/implib:"+str(root/(name+".lib"))]
            command += ["/subsystem:console,10.0","/entry:start"] if name==server else ["/dll","/noentry"]
            if dep:
                command.append(root/(dep+".lib"))
        else:
            command=[lld,"-flavor","gnu",obj,"-o",name,"-rpath","$ORIGIN"]
            command += ["-pie","--dynamic-linker",loader,"-e","start"] if name==server else ["-shared","-soname",name]
            if dep:
                command.append(dep)
        subprocess.run(command,cwd=base,check=True,timeout=25)
        (base/name).chmod(0o600)
    export="__declspec(dllexport) " if windows else ""
    imp="__declspec(dllimport) " if windows else ""
    build(leaf,export+"int value(void){return 4;}")
    build(mid,imp+"int value(void);"+export+"int call(void){return value();}",leaf)
    build(server,imp+"int call(void); int start(void){return call();}",mid)
    def review(expected):
        record=json.loads(fixture()[1])
        suffix=f"win-cpu-{cpu}.zip" if windows else f"ubuntu-{cpu}.tar.gz"
        record.update(minimum_os="10.0" if windows else "22.04",target=target,
                      asset="llama-v1.2.3-bin-"+suffix)
        roles={server:"server","LICENSE":"notice"}
        record["files"]=[dict(path=p.name,role=roles.get(p.name,"library"),size=p.stat().st_size,
                              sha256=sha(p.read_bytes())) for p in sorted(base.iterdir())]
        raw=json.dumps(record,sort_keys=True).encode()
        (engine/"engine.json").write_bytes(raw)
        (engine/"engine.json.sig").write_bytes(b64encode(key.sign(b"Reliquary-ai runtime inventory v1\n"+raw)))
        before={p:p.lstat().st_mtime_ns for p in root.rglob("*")}
        item,=run("engines","list","--verify-key",public)["engine_versions"][0]["inventories"]
        assert item["static_dependencies"]==expected and not item["execution"],(target,item)
        assert before=={p:p.lstat().st_mtime_ns for p in root.rglob("*")}
    review("matched")
    (base/leaf).rename(root/"missing")
    review("unresolved")
    (root/"missing").rename(base/leaf)
    image=base/mid
    clean=image.read_bytes()
    assert leaf.encode() in clean
    image.write_bytes(clean.replace(leaf.encode(),b"../x"+leaf.encode()[4:]))
    review("unresolved")
    image.write_bytes(clean[:64])
    review("unresolved")
    machine=int.from_bytes(clean[60:64],"little")+4 if windows else 18
    image.write_bytes(clean[:machine]+bytes(2)+clean[machine+2:])
    review("unresolved")
    if windows:
        for index in (11,13,14):
            at=machine+20+112+index*8
            image.write_bytes(clean[:at]+bytes([1])+clean[at+1:])
            review("unresolved")
    else:
        image.write_bytes(clean.replace(b"$ORIGIN",b"/tmp/xx"))
        review("unresolved")
        image.write_bytes(clean[:32]+bytes([255])*8+clean[40:])
        review("unresolved")
    shadow=base/("kernel32.dll" if windows else "libc.so.6")
    image.write_bytes(clean)
    shadow.write_bytes((base/leaf).read_bytes())
    review("unresolved")
    shadow.unlink()
    image.write_bytes(clean)
    review("matched")
    from engine_cache import exercise_cache
    exercise_cache(root,vault,"v1.2.3",target,public,engine)
    print(target,"signed imports, missing transitive library, unsafe path, truncation and wrong CPU passed")


if __name__=="__main__":
    for windows in (False,True):
        for arm in (False,True):
            with tempfile.TemporaryDirectory() as temp:
                trial(Path(temp).resolve(), windows, arm)
