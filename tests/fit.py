"""F21. Inert two-shard GGUF headers, private vault, no engine calls."""
import json
from pathlib import Path
import shutil
import struct
import subprocess
import tempfile


def text(s):
    return struct.pack("<Q",len(s))+s.encode()


def shard(index, limit=4096, unusual=False, parts=2, total=None):
    ints = {"llama.block_count": 2, "llama.embedding_length":4096,
            "llama.attention.head_count":32,"llama.attention.head_count_kv":8,
            "llama.context_length":limit}
    if total is not None:
        ints["split.tensors.count"]=total
    if unusual:
        ints["llama.attention.sliding_window"]=128
    data = struct.pack("<4sIQQ",b"GGUF",3,1,len(ints)+3)
    data += text("general.architecture")+struct.pack("<I",8)+text("llama")
    for key,value in ints.items():
        data += text(key)+struct.pack("<II",4,value)
    for key,value in [("split.no",index),("split.count",parts)]:
        data += text(key)+struct.pack("<IH",2,value)
    data += text("tensor"+str(index))+struct.pack("<IQIQ",1,1,0,0)
    return data + bytes(-len(data)%32+4)


def exercise(root):
    env = dict(RELIQUARY_HOME=str(root/"home"),RELIQUARY_OFFLINE="1")
    vault = root/"vault"
    src = root/"sample"
    src.mkdir()
    for index in (0,1):
        (src/f"model-0000{index+1}-of-00002.gguf").write_bytes(shard(index))
    (src/"LICENSE").write_text("inert")
    def run(binary,*args,status=0):
        cmd = Path("target/debug")/binary
        r = subprocess.run([cmd,"--json","--vault",vault,*args],env=env,capture_output=True,timeout=45)
        assert r.returncode==status, (args,r.returncode,r.stdout)
        return json.loads(r.stdout).get("data")
    run("rlq","vault","create","--yes")
    # Validate the whole provider set before any copy, even when both
    # individual files have valid lengths and different split numbers.
    second = src/"model-00002-of-00002.gguf"
    second.write_bytes(shard(1).replace(b"tensor1", b"tensor0"))
    run("rlq","add",src,"--source","lmstudio","--dry-run",status=6)
    second.write_bytes(shard(1,total=3))
    run("rlq","add",src,"--source","lmstudio","--dry-run",status=6)
    second.write_bytes(shard(1,total=2))
    run("rlq","add",src,"--source","lmstudio","--dry-run")
    second.write_bytes(shard(1))
    run("rlq","add",src,"--yes")
    def snapshot():
        return {p:p.stat().st_mtime_ns for p in root.rglob("*")}
    before=snapshot()
    for binary in ["rlq","reliquary"]:
        # Never execute a system helper during tests, even on NVIDIA hosts.
        for options in [[],["--nvidia-device","nvidia0","--device-memory","dedicated"]]:
            rejected=subprocess.run([Path("target/debug")/binary,"--vault",vault,"--json","fit",
                                     "--probe-nvidia","0"*64,*options,"--dry-run"],
                                    env=env,capture_output=True,timeout=45)
            response=json.loads(rejected.stdout)
            assert rejected.returncode==2 and response["action"]=="fit.nvidia",response
            assert response["error"]["code"]=="UNSUPPORTED",response
        run(binary,"fit","--probe-nvidia","bad","--yes",status=2)
        run(binary,"fit","--probe-nvidia","0"*64,"--device-stdin","nvidia0","--yes",status=2)
        run(binary,"fit","--nvidia-device","nvidia0","--device-memory","dedicated",status=2)
        assert snapshot()==before
        result=subprocess.run([Path("target/debug")/binary,"--vault",vault,"--json","check","--drill"],
            env={"RELIQUARY_HOME":env["RELIQUARY_HOME"]},capture_output=True,timeout=45)
        assert result.returncode==6, result
        drill=json.loads(result.stdout)["error"]["inspection"]
        assert drill["offline"] and not drill["isolation_verified"] and not drill["capability_passes"]
        assert drill["protection"]=="missing"
        assert drill["recovery_kit"]=="missing"
        coverage=drill["isolation"]
        assert coverage["application_offline"] and coverage["method"]=="none"
        assert not coverage["private_ipc"]
        assert all(coverage[k]=="untested" for k in
                   ("tcp4","tcp6","udp4","udp6","inherited","dns","resolver_socket","unrelated_ipc"))
        assert drill["outcomes"][0]["status"]=="archive_only" and str(root) not in result.stdout.decode()
        run(binary,"check","sample","--drill",status=2)
        from runtime_inventory import KEY
        signed=subprocess.run([Path("target/debug")/binary,"--vault",vault,"--json","check","--drill",
                               "--verify-key",KEY,"--engine-version","v1.0.0"],
                              env={"RELIQUARY_HOME":env["RELIQUARY_HOME"]},capture_output=True,timeout=45)
        assert signed.returncode==6 and json.loads(signed.stdout)["error"]["inspection"]==drill
        run(binary,"check","--drill","--verify-key","untrusted",status=4)
        run(binary,"check","--sources","--verify-key",KEY,status=2)
        run(binary,"check","sample","--verify-key",KEY,"--yes",status=2)
        run(binary,"check","sample","--engine-version","v1.0.0",status=2)
        proposal=run(binary,"save","--plan","250GB","--for","code,writing")
        assert proposal["uses"]==["coding","writing"] and proposal["refresh_required"]
        assert proposal["copies"][0]["repair_bytes"]>0 and not proposal["destination_verified"]
        run(binary,"save","--plan","0GB","--for","code",status=2)
        run(binary,"open",status=6)
        assert run(binary,"open","--dry-run")["estimates"]
        for client in ("codex","claude-code"):
            view=run(binary,"serve","sample","--for",client,"--port","18777","--dry-run")
            assert "127.0.0.1:18777" in json.dumps(view["routing"])
            assert view["routing"]["context_warning"] and not view["routing"]["execution"]
            run(binary,"serve","sample","--for",client,"--yes",status=6)
        shrink=run(binary,"shrink","sample","--dry-run")
        assert not shrink["eligible_precision"] and not shrink["execution"]
        run(binary,"shrink","sample","--yes",status=6)
        preview=run(binary,"run","sample","--no-history","--dry-run")
        assert preview["status"]=="archive_only" and not preview["execution"] and "inputs" not in preview
        run(binary,"run","sample","--yes",status=6)
        run(binary,"run","sample","--engine","../malicious",status=2)
        report=run(binary,"fit","--on","16GB Mac")
        assert not report["measured"] and report["hardware"]["unified"]
        row,=report["estimates"]
        assert row["chat_input"]=="archive_only"
        assert row["estimate"]["usable_graphics_bytes"]==12<<30
        assert row["estimate"]["usable_system_bytes"]==14<<30
        assert row["estimate"]["shortfall_bytes"]==0
        for profile,kind,total,usable in [
            ("RTX 4090 + 64GB laptop","laptop",16,15),
            ("RTX 4090 + 64GB","desktop",24,23),
            ("RTX 4060 Ti 16 GB + 32GB","desktop",16,15),
            ("12GB VRAM (6GB free) + 32GB","dedicated",12,5),
            ("RTX 5090 (0GB free) + 64GB","desktop",32,0),
            ("integrated + 16GB laptop","integrated",0,0)]:
            simulated=run(binary,"fit","sample","--on",profile)
            hw=simulated["hardware"]
            assert simulated["hypothetical"] and hw["table_version"]==2
            assert hw["graphics_profile"]==kind and hw["graphics_bytes"]==total<<30
            assert simulated["estimates"][0]["estimate"]["usable_graphics_bytes"]==usable<<30
        for invalid in ["RTX 4060 Ti + 32GB","RTX 4090 24GB + 64GB laptop","unknown private name"]:
            failure=subprocess.run([Path("target/debug")/binary,"--json","--vault",vault,"fit","--on",invalid],
                     env=env,capture_output=True,timeout=45)
            assert failure.returncode==2 and invalid.encode() not in failure.stdout
            error=json.loads(failure.stdout)["error"]
            assert error["code"]=="INVALID_INPUT" and "VRAM" in error["message"]
        low=run(binary,"fit","sample","--on","2GB laptop")["estimates"][0]["estimate"]
        assert low["rating"]=="too_large" and low["shortfall_bytes"]==low["minimum_bytes"]
        for host,phrases in [
            ("16GB Mac",("Archive only","Shared graphics allowance","counted once","12.00 GiB","14.00 GiB","Context cache","32.00 MiB")),
            ("2GB laptop",("Additional memory needed","1.03 GiB","smaller model")),
            ("RTX 4090 + 64GB",("Desktop","Dedicated graphics allowance","23.00 GiB")),
            ("RTX 4090 + 64GB laptop",("Laptop","15.00 GiB")),
            ("12GB VRAM (6GB free) + 32GB",("Free graphics memory","6.00 GiB","5.00 GiB")),
            ("integrated + 16GB laptop",("Integrated graphics","one pool")),
        ]:
            human=subprocess.run([Path("target/debug")/binary,"--vault",vault,"fit","sample","--on",host],
                                 capture_output=True,env=env,timeout=45)
            assert human.returncode==0 and all(t in human.stdout.decode() for t in phrases),human
        def devices(device,listing,host="dedicated + 32GB",status=0,extra=()):
            p=subprocess.run([Path("target/debug")/binary,"--json","--vault",vault,"fit",
                "--on",host,"--device-stdin",device,*extra],env=env,input=listing,capture_output=True,timeout=30)
            assert p.returncode==status,(device,p.returncode,p.stdout[:350])
            assert b"PRIVATE" not in p.stdout+p.stderr
            if not status:
                data=json.loads(p.stdout)["data"]
                assert data["hypothetical"] and not data["measured"]
                return data["hardware"],data["estimates"][0]["estimate"]
        header=b"Available devices:\n"
        first=b"  Vulkan0: PRIVATE (A) (16368 MiB, 15900 MiB free)\n"
        second=b"  CUDA0: PRIVATE (16368 MiB, 0 MiB free)\n"
        listing=header+first+second
        hw,e=devices("Vulkan0",listing)
        assert hw["graphics_bytes"]==16368<<20 and hw["graphics_free_bytes"]==15900<<20
        assert e["usable_graphics_bytes"]==(15900-1024)<<20
        assert devices("CUDA0",listing)[1]["usable_graphics_bytes"]==0
        assert devices("Vulkan0",listing,"integrated + 16GB")[1]["usable_graphics_bytes"]==0
        assert devices("nvidia1",b"0, 24576, 20000\r\n1, 8192, 4096\r\n")[1]["usable_graphics_bytes"]==3<<30
        metal=header+b"  Metal0: PRIVATE (8192 MiB, 4096 MiB free)\n"
        assert devices("Metal0",metal,"16GB Mac")[1]["usable_graphics_bytes"]==4<<30
        devices("Metal0",metal,status=2)
        devices("CUDA0",listing,"16GB Mac",status=2)
        devices("CUDA0",listing,"RTX 4090 + 32GB",status=2)
        devices("CUDA0",listing,status=2,extra=("--remember","--yes"))
        for bad in (b"",header+b"  (none)\n",header+second,listing+first,listing[:-1],
                    first,listing+b"private\n",listing+b"X"*17000,listing+b"  CUDA1: \xff\n",
                    listing.replace(b"15900",b"17000"),listing.replace(b"15900",b"+15900"),
                    listing.replace(b"CUDA0",b"CUDA00"),listing.replace(b"PRIVATE",b"\x1b")):
            devices("Vulkan0",bad,status=2)
        for bad in (b"1, 2, 1\n1, 2, 1\n",b"1, 2, 1\n2, N/A, 0\n",b"1, 2, 3\n"):
            devices("nvidia1",bad,status=2)
        assert row["estimate"]["weights_bytes"]==sum(len(shard(i)) for i in (0,1))
        assert row["estimate"]["kv_bytes"]==2*8*128*4*4096
        local=run(binary,"fit","sample","--context","512")
        assert local["estimates"][0]["estimate"]["context"]==512
        assert local["hardware"]["total_bytes"]>0
        def inventory(raw, *args, code=0, plain=False):
            proc=subprocess.run([Path("target/debug")/binary,"--plain" if plain else "--json","fit",
                                 "--list-devices-stdin",*args],env=env,input=raw,capture_output=True,timeout=20)
            assert proc.returncode==code,(proc.returncode,proc.stdout[:350])
            assert b"PRIVATE" not in proc.stdout+proc.stderr
            if not code:
                return proc.stdout if plain else json.loads(proc.stdout)["data"]["devices"]
        rows=inventory(listing)
        assert {x["id"] for x in rows}=={"Vulkan0","CUDA0"}
        assert all(x["total_bytes"]==16368<<20 for x in rows)
        assert inventory(b"2, 8192, 4096\n")==[dict(id="nvidia2",total_bytes=8192<<20,free_bytes=4096<<20)]
        assert b"Vulkan0" in inventory(listing,plain=True)
        for bad in [header,listing+second,listing+b"bad\n",b"1, 2, 3\n",b"0, 2, 2"]:
            inventory(bad,code=2)
        inventory(listing,"--remember",code=2)
        inventory(listing,"--yes",code=2)
        unified=local["hardware"]["unified"]
        selected,kind,raw=("Metal0","unified",metal) if unified else ("Vulkan0","dedicated",listing)
        def detected(memory,*extra,code=0):
            proc=subprocess.run([Path("target/debug")/binary,"--json","--vault",vault,"fit","sample",
                                "--device-stdin",selected,"--device-memory",memory,*extra],
                                env=env,input=raw,capture_output=True,timeout=20)
            assert proc.returncode==code,(proc.returncode,proc.stdout[:350])
            assert b"PRIVATE" not in proc.stdout+proc.stderr
            if not code:
                return json.loads(proc.stdout)["data"]
        mixed=detected(kind)
        assert mixed["hypothetical"] and not mixed["measured"]
        assert mixed["supplied_device"]==selected and mixed["hardware"]["total_bytes"]==local["hardware"]["total_bytes"]
        assert mixed["hardware"]["available_bytes"]<=mixed["hardware"]["total_bytes"]
        if unified:
            assert mixed["estimates"][0]["estimate"]["usable_graphics_bytes"]<=4<<30
        else:
            assert detected("integrated")["estimates"][0]["estimate"]["usable_graphics_bytes"]==0
        detected("dedicated" if unified else "unified",code=2)
        detected(kind,"--on","32GB Mac",code=2)
        detected(kind,"--remember","--yes",code=2)
        run(binary,"fit","--context","4097",status=2)
        run(binary,"fit","--on","unspecified",status=2)
    assert before==snapshot()
    # An intact secondary replica cannot override an altered primary signature.
    signature, = (vault/"models").glob("*/*/model.json.sig")
    # A second folder can carry the exact same signed ID, even when its
    # payload fails verification. Neither outcome can identify the folder.
    duplicate = signature.parent.with_name("duplicate")
    shutil.copytree(signature.parent, duplicate)
    for binary,profile in [("rlq",env),("reliquary",dict(env,RELIQUARY_HOME=str(root/"fresh")))]:
        for damaged_copy in (False,True):
            payload = duplicate/"files"/"LICENSE"
            payload.write_text("wrong" if damaged_copy else "inert")
            before = snapshot()
            result = subprocess.run([Path("target/debug")/binary,"--json","--vault",vault,
                                     "check","--drill"],env=profile,capture_output=True,timeout=45)
            error = json.loads(result.stdout)["error"]
            assert result.returncode == 6 and "inspection" not in error, (binary,error["code"])
            assert error["code"] == "DAMAGED" and snapshot() == before
    shutil.rmtree(duplicate)
    signed = signature.read_bytes()
    signature.write_bytes(b"invalid")
    before = snapshot()
    for binary, args in [("rlq", []), ("reliquary", ["sample"]), ("rlq", ["--remember","--yes"])]:
        result = subprocess.run([Path("target/debug")/binary,"--json","--vault",vault,
                                 "fit",*args],env=env,capture_output=True,timeout=45)
        report = json.loads(result.stdout)
        assert result.returncode == 6 and report["error"]["code"] == "ALTERED", (args,result.returncode)
        assert "data" not in report and snapshot() == before
    signature.write_bytes(signed)
    assert run("rlq","fit","--remember","--yes")["newly_fitting"]==[]
    plain=subprocess.run(["target/debug/reliquary","--vault",vault,"fit","--remember","--yes"],
                         env=env,capture_output=True,timeout=45)
    assert plain.returncode==0 and b"No newly fitting chat models" in plain.stdout
    other=root/"other"
    other.mkdir()
    (other/"note.txt").write_text("inert")
    run("rlq","add",other,"--yes")
    saved,=(vault/"models").glob("*/*/files/note.txt")
    saved.write_text("wrong")
    before=snapshot()
    damaged=subprocess.run(["target/debug/rlq","--vault",vault,"--json","check","--drill"],
                           env=env,capture_output=True,timeout=45)
    assert damaged.returncode==6
    rows=json.loads(damaged.stdout)["error"]["inspection"]["outcomes"]
    assert sorted(r["status"] for r in rows)==["archive_only","failed_verification"],rows
    assert before==snapshot()
    candidate=vault/"recovery"/("kit-"+"a"*64)
    candidate.mkdir()
    for expected,phrase in [("unverified",b"Recovery kit not verified"),("unreadable",b"Cannot inspect recovery kits")]:
        if expected=="unreadable":
            candidate.rename(vault/"recovery"/"kit-PRIVATE")
        before=snapshot()
        for flag in ["--json","--plain"]:
            proc=subprocess.run(["target/debug/rlq","--vault",vault,flag,"check","--drill","--verify-key",KEY],
                                env=env,capture_output=True,timeout=45)
            output=proc.stdout+proc.stderr
            assert proc.returncode==6 and b"PRIVATE" not in output and KEY.encode() not in output
            if flag=="--json":
                report=json.loads(proc.stdout)["error"]["inspection"]
                assert report["recovery_kit"]==expected
                assert [(r["model_id"],r["status"]) for r in report["outcomes"]]==[
                    (r["model_id"],r["status"]) for r in rows]
            else:
                assert phrase in output,output[:500]
            assert before==snapshot()
    print("F18 mixed drill passed without writing repairs or earning proof")
    print("F21 offline fit passed for both aliases, two shards and zero writes")


def clear_remembered(root):
    home = root / "state"
    first, second = root / "first", root / "second"
    env = dict(RELIQUARY_HOME=str(home), RELIQUARY_OFFLINE="1")
    clear = ("fit", "--clear-remembered")

    def cli(*args, vault=first, binary="rlq", code=0):
        command = [Path("target/debug") / binary, "--json", "--vault", vault, *args]
        p = subprocess.run(command, env=env, stdin=subprocess.DEVNULL, capture_output=True, timeout=45)
        assert p.returncode == code, (args, p.returncode, p.stdout[:400])
        return json.loads(p.stdout)

    def capacity():
        return json.loads((home / "drives.json").read_bytes()).get("capacity", {})

    def stamps(folder):
        return {p: p.stat().st_mtime_ns for p in folder.rglob("*")}

    ids = [cli("vault", "create", "--yes", vault=v)["data"]["vault_id"] for v in (first, second)]
    media = [stamps(v) for v in (first, second)]
    assert cli(*clear, "--yes", code=3)["error"]["code"] == "NOT_FOUND"
    for vault in (first, second):
        cli("fit", "--remember", "--yes", vault=vault)
    saved = capacity()
    assert set(saved) == set(ids)
    before = stamps(root)
    for conflict in [
        ["sample"], ["--context", "512"], ["--on", "32GB Mac"], ["--remember"],
        ["--device-stdin", "Metal0", "--device-memory", "unified"],
        ["--list-devices-stdin"], ["--probe-nvidia", "0" * 64],
        ["--probe-nvidia", "0" * 64, "--nvidia-device", "nvidia0", "--device-memory", "dedicated"],
    ]:
        cli(*clear, *conflict, code=2)
    assert cli(*clear, code=4)["error"]["code"] == "NEEDS_APPROVAL"
    preview = cli(*clear, "--dry-run")
    assert preview["action"] == "fit.clear"
    plan = preview["data"]
    assert plan["input"] == {"action": "clear_fit"} and plan["vault_id"] == ids[0]
    assert plan["destination"] == "RELIQUARY_HOME/drives.json"
    assert not plan["network"] and not plan["execution"] and not plan["permanent"]
    assert saved[ids[0]]["fingerprint"] not in json.dumps(preview)
    plain = subprocess.run(["target/debug/reliquary", "--vault", first, *clear, "--dry-run"],
                           env=env, capture_output=True, timeout=45, check=True)
    assert b"Clear remembered capacity for this vault" in plain.stdout
    assert before == stamps(root)
    # Replacing the selected vault with a byte-identical copy must invalidate
    # either kind of local settings review, even with the same signed ID.
    originals = root / "original"
    clone = root / "clone"
    stale = []
    for option in ("--remember", "--clear-remembered"):
        path = root / option
        path.write_text(json.dumps(cli("fit", option, "--dry-run")["data"]))
        stale.append(path)
    first.rename(originals)
    try:
        shutil.copytree(originals, first)
        before = stamps(root)
        for path in stale:
            error = cli("--apply-plan", path, "--yes", code=4)["error"]
            assert error["code"] == "PLAN_CHANGED", error
        assert before == stamps(root) and capacity() == saved
    finally:
        if first.exists():
            first.rename(clone)
        originals.rename(first)
    path = root / "preview"
    path.write_text(json.dumps(plan))
    apply = ("--apply-plan", path, "--yes")
    assert cli(*apply, binary="reliquary")["action"] == "fit.clear"
    assert capacity() == {ids[1]: saved[ids[1]]}
    cli(*apply, code=4)
    cli(*clear, "--dry-run", code=3)
    cli("fit", "--remember", "--yes")
    cli(*apply, code=4)
    assert set(capacity()) == set(ids)
    cli(*clear, "--yes")
    cli(*clear, "--yes", vault=second)
    assert not capacity() and media == [stamps(v) for v in (first, second)]
    print("F21 approved local fit clearing, vault isolation and replay refusal passed")


def mixed(root):
    env=dict(RELIQUARY_HOME=str(root/"state"),RELIQUARY_OFFLINE="1")
    vault=root/"vault"
    def invoke(*args,status=0,human=False):
        command=["target/debug/rlq","--vault",vault,"--plain" if human else "--json",*args]
        p=subprocess.run(command,capture_output=True,env=env,timeout=45)
        assert p.returncode==status,(args,p.returncode,p.stdout[:500])
        if human:
            return p.stdout.decode()
        return json.loads(p.stdout)["error" if status else "data"]
    invoke("vault","create","--yes")
    folder=root/"mixed"
    folder.mkdir()
    for name,limit in [("short",2048),("long",8192)]:
        for i in (0,1):
            (folder/f"{name}-0000{i+1}-of-00002.gguf").write_bytes(shard(i,limit,name=="long" and i==1))
    (folder/"mmproj.gguf").write_bytes(shard(0,parts=1))
    invoke("add",folder,"--yes")
    before={p:p.stat().st_mtime_ns for p in root.rglob("*")}
    def rows(*args):
        return {r["variant"].split("-")[0]:r for r in invoke("fit",*args)["estimates"]}
    variants=rows()
    assert variants["long"]["estimate"]["qualified"],variants["long"]
    assert variants["long"]["estimate"]["kv_bytes"] is None
    assert variants["short"]["estimate"]["kv_bytes"]==2*8*128*4*2048
    for r in variants.values():
        assert r["weight_files"]==2 and r["auxiliary_files"]==1
        assert r["estimate"]["auxiliary_bytes"]==len(shard(0,parts=1))
    for selection in [[],["mixed"]]:
        report=rows(*selection,"--context","4096")
        assert report["short"]["estimate"] is None
        assert report["short"]["context_exceeded"]=={"requested":4096,"maximum":2048}
        assert report["long"]["estimate"]["context"]==4096
        assert "context_exceeded" not in report["long"]
    for budget, too_large in [("16GB Mac",False), ("2GB laptop",True)]:
        message=invoke("fit","mixed","--context","4096","--on",budget,human=True)
        assert "2048" in message and "4096" in message
        assert message.count("The context cache size is unknown") == 1
        assert "Expected to fit" not in message
        assert ("Too large for this memory budget" in message) == too_large
    known=invoke("fit","mixed","--context","2048","--on","16GB Mac",human=True)
    assert known.count("Expected to fit") == 1
    error=invoke("fit","mixed","--context","8193",status=2)
    assert error["maximum"]==8192 and error["requested"]==8193
    assert before=={p:p.stat().st_mtime_ns for p in root.rglob("*")}
    print("F21 mixed contexts, secondary attention flags and projector accounting passed")


if __name__=="__main__":
    with tempfile.TemporaryDirectory() as tmp:
        clear_remembered(Path(tmp).resolve())
    with tempfile.TemporaryDirectory() as tmp:
        mixed(Path(tmp).resolve())
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve())
