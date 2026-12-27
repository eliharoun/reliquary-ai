"""Read-only conversion preflight using inert, disposable archives."""
import json
from pathlib import Path
import struct
import subprocess
import tempfile
from fit import text

def gguf(name, tag=1, shard=None, attention=False, unusual=False):
    meta = text("general.architecture")+struct.pack("<I",8)+text("llama")
    meta += text("general.quantization_version")+struct.pack("<II",4,2)
    if shard is not None:
        for key,v in [("split.no",shard),("split.count",2)]:
            meta+=text(key)+struct.pack("<IH",2,v)
    values={}
    if attention:
        values={"llama.block_count":2,"llama.embedding_length":4096,"llama.context_length":4096,
                "llama.attention.head_count":32,"llama.attention.head_count_kv":8}
    if unusual:
        values["llama.attention.sliding_window"]=256
    for key,value in values.items():
        meta+=text(key)+struct.pack("<II",4,value)
    data=struct.pack("<4sIQQ",b"GGUF",3,1,len(values)+(2 if shard is None else 4))+meta
    data+=text(name)+struct.pack("<IQQIQ",2,32,1,tag,0)
    return data+bytes(-len(data)%32+{1:64,30:64,8:34,2:18}[tag])

def original(name):
    return text(json.dumps({name:dict(dtype="F16",shape=[2],data_offsets=[0,4])}))+bytes(4)

def trial(root):
    drive=root/"drive"
    state=root/"state"
    def run(*args,code=0):
        p=subprocess.run(["target/debug/rlq","--json","--vault",drive,*args],
            env=dict(RELIQUARY_HOME=str(state),RELIQUARY_OFFLINE="1"),capture_output=True,timeout=30)
        assert p.returncode==code,(args,p.stdout[:400])
        return json.loads(p.stdout).get("data")
    run("vault","create","--yes")
    def inspect(name,files,code=0):
        source=root/name
        source.mkdir()
        for f,b in files.items():
            (source/f).write_bytes(b)
        run("add",source,"--yes")
        def snapshot():
            return {p:p.stat().st_mtime_ns for p in root.rglob("*")}
        initial=snapshot()
        report=run("shrink",name,"--dry-run",code=code)
        assert initial==snapshot()
        if code==0:
            assert not report["execution"] and not report["quantizer_verified"]
            assert report["workspace_bytes"] is None and report["output_bytes"] is None
            assert report["budget_bytes"]==max(0,report["free_bytes"]-(2<<30))
            assert report["parent_content_id"]
        return report
    for tag in (1,30,8,2):
        r=inspect("trial"+str(tag),{"fake-Q8.gguf":gguf("a",tag),"README.md":b"card"})
        assert r["eligible_precision"]==(tag!=2)
        assert r["weight_bytes"]==r["original_bytes"]-4
        assert "target" not in r
    single=gguf("a",attention=True)
    r=inspect("budget",{"model.gguf":single,"LICENSE":b"licence","README.md":b"card"})
    assert not r["target"]["hypothetical"]
    initial={p:p.stat().st_mtime_ns for p in root.rglob("*")}
    def target(host,context,code=0):
        return run("shrink","budget","--on",host,"--context",str(context),"--dry-run",code=code)
    short=target("4GB",512)["target"]
    assert short["hypothetical"] and short["context"]==512
    assert short["kv_bytes"]==2*128*8*4*512
    assert short["memory_ceiling_bytes"]==short["weight_ceiling_bytes"]==len(single)-1
    assert short["retained_bytes"]==11
    assert short["repair_at_ceiling_bytes"]==2*65536+2*(72+5*32)
    assert (2<<30)+short["repair_at_ceiling_bytes"] < short["peak_with_reserve_bytes"]
    assert target("3GB",512)["target"]["weight_ceiling_bytes"]==0
    target("4GB",4097,2)
    target("4GB",0,2)
    target("unknown",512,2)
    human=subprocess.run(["target/debug/reliquary","--vault",drive,"shrink","budget",
        "--on","4GB","--context","512","--dry-run"],check=True,capture_output=True,
        env=dict(RELIQUARY_HOME=str(state),RELIQUARY_OFFLINE="1"))
    assert b"Weight limit after disk checks" in human.stdout and b"workspace" in human.stdout
    assert initial=={p:p.stat().st_mtime_ns for p in root.rglob("*")}
    odd={f"w-0000{i+1}-of-00002.gguf":gguf(str(i),1,i,True,i==1) for i in range(2)}
    assert "target" not in inspect("odd",odd)
    print("Target memory, context, retained evidence, repair and nonstandard attention checks passed")
    shards={f"w-0000{i+1}-of-00002.gguf":gguf(str(i),1,i) for i in range(2)}
    assert inspect("complete",shards)["eligible_precision"]
    shards["w-00002-of-00002.gguf"]=gguf("0",1,1)
    inspect("duplicate",shards,2)
    tensors={"one.safetensors":original("a"),"two.safetensors":original("b")}
    inspect("missing",tensors,2)
    idx="model.safetensors.index.json"
    tensors[idx]=json.dumps(dict(weight_map=dict(a="one.safetensors",b="two.safetensors"))).encode()
    r=inspect("safe",tensors)
    assert r["input_kind"]=="safetensors" and r["tensor_count"]==2
    assert not r["eligible_precision"] and not r["conversion_kit_verified"]
    preview=subprocess.run(["target/debug/reliquary","--vault",drive,"shrink","safe","--dry-run"],
        env=dict(RELIQUARY_HOME=str(state),RELIQUARY_OFFLINE="1"),capture_output=True,check=True)
    assert all(item in preview.stdout for item in (b"Safetensors weights checked",b"Original files kept",b"after the safety reserve"))
    tensors[idx]=json.dumps(dict(weight_map=dict(a="two.safetensors",b="one.safetensors"))).encode()
    inspect("swapped",tensors,2)
    inspect("mixed",{"one.safetensors":original("a"),"model.gguf":gguf("b")},2)
    print("Precision, exact shard maps, duplicate refusal, disk budget and no writes passed")

with tempfile.TemporaryDirectory() as tmp:
    trial(Path(tmp).resolve())
