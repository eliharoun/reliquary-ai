"""Read-only conversion preflight using inert, disposable archives."""
import json
import os
from hashlib import sha256
from pathlib import Path
import struct
import subprocess
import tempfile
from fit import text
from imatrix import matrix

def gguf(name, tag=1, shard=None, attention=False, unusual=False, shape=(32,1), token=None,aux=None,total=None,version=2,context=4096):
    meta = text("general.architecture")+struct.pack("<I",8)+text("llama")
    meta += text("general.quantization_version")+struct.pack("<II",4,version)
    if shard is not None:
        for key,v in [("split.no",shard),("split.count",2)]:
            meta+=text(key)+struct.pack("<IH",2,v)
    values={}
    if attention:
        values={"llama.block_count":2,"llama.embedding_length":4096,"llama.context_length":context,
                "llama.attention.head_count":32,"llama.attention.head_count_kv":8}
    if unusual:
        values["llama.attention.sliding_window"]=256
    for key,value in values.items():
        meta+=text(key)+struct.pack("<II",4,value)
    if token:
        meta+=text("tokenizer.ggml.tokens")+struct.pack("<IIQ",9,8,1)+text(token)
    if total is not None:
        meta+=text("split.tensors.count")+struct.pack("<Ii",5,total)
    pairs=len(values)+(2 if shard is None else 4)+int(token is not None)+int(total is not None)
    data=struct.pack("<4sIQQ",b"GGUF",3,1+int(aux is not None),pairs)+meta
    data+=text(name)+struct.pack("<IQQIQ",2,*shape,tag,0)
    size=(84*shape[0]*shape[1]//256 if tag==10 else {1:64,30:64,8:34,2:18}[tag]*shape[0]*shape[1]//32)
    if aux is not None:
        size+=-size%32
        data+=text("aux")+struct.pack("<IQIQ",1,1,0,size)
    return data+bytes(-len(data)%32+size)+(struct.pack("<f",aux) if aux is not None else b"")

def calibrated_candidate(sample, chunks, *, name="example"):
    """Add the five typed fields emitted for a single target-size output."""
    descriptor = sample.index(text(name))
    header = bytearray(sample[:descriptor])
    pairs, = struct.unpack_from("<Q", header, 16)
    struct.pack_into("<Q", header, 16, pairs + 5)
    # Target-size chooses individual tensor encodings while reporting F16.
    header += text("general.file_type") + struct.pack("<II", 4, 1)
    for key, value in (("file", "imatrix.gguf"), ("dataset", "x")):
        header += text("quantize.imatrix." + key) + struct.pack("<I", 8) + text(value)
    for key, value in (("entries_count", 1), ("chunks_count", chunks)):
        header += text("quantize.imatrix." + key) + struct.pack("<II", 4, value)
    end = descriptor + len(text(name)) + struct.calcsize("<IQQIQ")
    header += sample[descriptor:end]
    return bytes(header) + bytes(-len(header) % 32) + sample[end + (-end % 32):]


def merged(names, token, alignment=32):
    # A real single-file candidate for the complete set of 32-wide F16
    # shards. Keep one copy of shared metadata and no split keys.
    sample=gguf("placeholder",attention=True,token=token)
    header=bytearray(sample[:sample.index(text("placeholder"))])
    struct.pack_into("<Q",header,8,len(names))
    if alignment!=32:
        pairs,=struct.unpack_from("<Q",header,16)
        struct.pack_into("<Q",header,16,pairs+1)
        header+=text("general.alignment")+struct.pack("<II",4,alignment)
    body=bytearray()
    for name in names:
        body+=bytes(-len(body)%alignment)
        header+=text(name)+struct.pack("<IQQIQ",2,32,1,2,len(body))
        body+=bytes(18)
    return bytes(header)+bytes(-len(header)%alignment)+body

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
    drive_id=run("vault","create","--yes")["vault_id"]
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
    for version in (1,3):
        unsupported=inspect(f"unknown{version}",{"q8.gguf":gguf("a",8,attention=True,version=version)})
        assert not unsupported["eligible_precision"] and "target" not in unsupported
    def tokens(a,b):
        return {f"w-{i+1:05}-of-00002.gguf":gguf(str(i),1,i,True,token=t)
                for i,t in enumerate((a,b))}
    for name,second in [("same","chat"),("primary",None)]:
        floor=inspect(name,tokens("chat",second))["target"]["minimum_layout_bytes"]
        assert floor==min(len(merged(["0","1"],"chat",a)) for a in (8,32))
    inspect("different",tokens("chat","CHAT"),2)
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
    minimum=len(gguf("a",2,attention=True))
    assert short["minimum_layout_bytes"]==minimum < short["weight_ceiling_bytes"]
    assert short["retained_bytes"]==11
    assert short["repair_at_ceiling_bytes"]==2*65536+2*(72+5*32)
    assert (2<<30)+short["repair_at_ceiling_bytes"] < short["peak_with_reserve_bytes"]
    tight=target("3GB",512)["target"]
    assert tight["weight_ceiling_bytes"]==0 and tight["minimum_layout_bytes"]==minimum
    target("4GB",4097,2)
    target("4GB",0,2)
    target("unknown",512,2)
    human=subprocess.run(["target/debug/reliquary","--vault",drive,"shrink","budget",
        "--on","4GB","--context","512","--dry-run"],check=True,capture_output=True,
        env=dict(RELIQUARY_HOME=str(state),RELIQUARY_OFFLINE="1"))
    assert b"Weight limit after disk checks" in human.stdout and b"workspace" in human.stdout
    assert b"Minimum possible GGUF size" in human.stdout and f"{minimum} B".encode() in human.stdout
    assert initial=={p:p.stat().st_mtime_ns for p in root.rglob("*")}
    parent_bytes=gguf("weights",attention=True,shape=(64,1),token="one")
    evidence={"LICENSE":b"licence","README.md":b"card","notice.txt":b"notice"}
    inspect("parent",{"weights.gguf":parent_bytes,**evidence,"ignored.txt":b"unrelated"})
    calibration = root/"private-matrix"
    calibration.mkdir()
    imatrix = calibration/"imatrix.gguf"
    opts = ["shrink","parent","--check-imatrix",calibration,"--on","4GB","--context","512"]
    def check_matrix(data,code=2):
        imatrix.write_bytes(data)
        snapshot={p:p.stat().st_mtime_ns for p in root.rglob("*")}
        result=run(*opts,"--dry-run",code=code)
        assert snapshot=={p:p.stat().st_mtime_ns for p in root.rglob("*")}
        return result
    good = matrix()
    checked = check_matrix(good,0)
    digest = sha256(good).hexdigest()
    model_digest = sha256(parent_bytes).hexdigest()
    pair = ["--model-sha256",model_digest,"--imatrix-sha256",digest]
    assert model_digest != checked["parent_content_id"]
    private = matrix(dataset="x")
    assert b"secret-corpus" not in private
    assert checked["importance_matrix"] == dict(sha256=digest, bytes=len(good), entries=1,
        private_sha256=sha256(private).hexdigest(), private_bytes=len(private),
        matched_tensors=1, chunk_count=1, chunk_size=8, model_sha256=model_digest, hashes_matched=False)
    assert checked["matrix_check_available"] and not checked["execution"] and not checked["quantizer_verified"]
    assert checked["output_bytes"] is None and checked["target"]["context"] == 512
    assert "secret-corpus" not in json.dumps(checked) and str(calibration) not in json.dumps(checked)
    snapshot={p:p.stat().st_mtime_ns for p in root.rglob("*")}
    compared = run(*opts,*pair,"--dry-run")
    assert compared["importance_matrix"] == dict(checked["importance_matrix"],hashes_matched=True)
    upper = run(*opts,"--model-sha256",model_digest.upper(),"--imatrix-sha256",digest.upper(),"--dry-run")
    assert upper["importance_matrix"] == compared["importance_matrix"]
    assert not compared["execution"] and not compared["quantizer_verified"]
    run("shrink","parent","--dry-run",*pair,code=2)
    run(*opts,*pair,code=2)
    for incomplete in (pair[:2], pair[2:]):
        run(*opts,*incomplete,"--dry-run",code=2)
    for model_hash,matrix_hash,code in [(model_digest[:-1],digest,2),(model_digest,"g"*64,2),
            (model_digest,sha256(private).hexdigest(),4),
            (checked["parent_content_id"],digest,4),(model_digest,"0"*64,4),(digest,model_digest,4)]:
        run(*opts,"--model-sha256",model_hash,"--imatrix-sha256",matrix_hash,"--dry-run",code=code)
    for hashes in ([],pair):
        human=subprocess.run(["target/debug/reliquary","--plain","--vault",drive,*opts,*hashes,"--dry-run"],
            env=dict(RELIQUARY_HOME=str(state),RELIQUARY_OFFLINE="1"),capture_output=True,check=True,timeout=30)
        assert digest.encode() in human.stdout and model_digest.encode() in human.stdout
        assert sha256(private).hexdigest().encode() in human.stdout and b"no copy saved" in human.stdout
        assert b"Matched tensors" in human.stdout and b"secret-corpus" not in human.stdout
        assert b"No model was run or saved" in human.stdout
        assert (b"Both supplied hashes match" in human.stdout) == bool(hashes)
        assert (b"No hashes were supplied" in human.stdout) == (not hashes)
    assert snapshot=={p:p.stat().st_mtime_ns for p in root.rglob("*")}
    if os.environ.get("RLQ_GALLERY_OUTPUT") == "1":
        from gallery_output import gallery
        request = dict(op="shrinkmatrix", model=checked["model_id"], drive=drive_id,
                       folder=str(calibration), on="4GB", context=512)
        with gallery(root, request) as (send, _):
            result = send()
            assert result["importance_matrix"] == checked["importance_matrix"]
            assert result["parent_content_id"] == checked["parent_content_id"]
            assert not result["execution"] and "secret-corpus" not in json.dumps(result)
            expected = dict(model_sha256=model_digest,imatrix_sha256=digest)
            assert send(**expected)["importance_matrix"] == compared["importance_matrix"]
            assert send(**{k:v.upper() for k,v in expected.items()})["importance_matrix"] == compared["importance_matrix"]
            for field in expected:
                send("INVALID_INPUT", **{field:expected[field]})
                send("INVALID_INPUT", **{**expected,field:None})
                send("INVALID_INPUT", **{**expected,field:"g"*64})
                send("PLAN_CHANGED", **{**expected,field:"0"*64})
            assert send()["importance_matrix"]["hashes_matched"] is False
            imatrix.write_bytes(matrix(value=2))
            send("PLAN_CHANGED", **expected)
            imatrix.write_bytes(matrix("wrong"))
            send("UNSUPPORTED")
            imatrix.write_bytes(good)
    run(*opts,code=2)
    for denied in (drive,state):
        run("shrink","parent","--dry-run","--check-imatrix",denied,code=2)
    for conflict in (["--check-output",calibration],["--check-derived","parent"],
                     ["--convert-kit","v1.0.0"],["--quantizer","v1.0.0"],
                     ["--target","aarch64-apple-darwin"],["--verify-key","invalid"],["--yes"]):
        run(*opts,"--dry-run",*conflict,code=2)
    for invalid in (matrix("other"),matrix(width=32),matrix(value=-1),matrix(value=float("nan")),
                    matrix(count=0),matrix(count=0.5),matrix(count=float("inf")),matrix(chunks=0),
                    matrix(size=0),good[:-32],good[:-1]+b"x",good.replace(b".counts",b".absent")):
        check_matrix(invalid)
    managed=root/"unregistered"
    (managed/".reliquary").mkdir(parents=True)
    (managed/"nested").mkdir()
    (managed/"nested"/"imatrix.gguf").write_bytes(good)
    run("shrink","parent","--dry-run","--check-imatrix",managed/"nested",code=2)
    (calibration/"extra").write_bytes(b"unrelated")
    check_matrix(good)
    (calibration/"extra").unlink()
    print("Read-only importance matrix checks, metadata privacy and malformed input refusals passed")
    output=root/"candidate"
    output.mkdir()
    def compare(data,code=0,host="4GB",parent="parent"):
        (output/"model.gguf").write_bytes(data)
        snapshot={p:p.stat().st_mtime_ns for p in root.rglob("*")}
        result=run("shrink",parent,"--check-output",output,"--on",host,"--context","512","--dry-run",code=code)
        assert snapshot=={p:p.stat().st_mtime_ns for p in root.rglob("*")}
        return result
    smaller=gguf("weights",2,attention=True,shape=(64,1),token="one")
    review=compare(smaller)
    assert review["parent_content_id"] == checked["parent_content_id"]
    assert not review["execution"] and not review["quantizer_verified"]
    assert review["output_bytes"]==len(smaller)
    assert review["target"]["minimum_layout_bytes"]==len(smaller)<=review["target"]["weight_ceiling_bytes"]
    candidate=review["candidate"]
    assert not candidate["estimate"]["qualified"] and not candidate["measured"]
    assert candidate["sha256"]==sha256(smaller).hexdigest()
    def content(files):
        sums="".join(f"{sha256(data).hexdigest()}  files/{path}\n" for path,data in sorted(files.items()))
        return sha256(sums.encode()).hexdigest()
    projected=content({"model.gguf":smaller,**evidence})
    assert candidate["projected_content_id"]==projected!=review["parent_content_id"]
    assert review["target"]["retained_bytes"]==sum(map(len,evidence.values()))
    if os.environ.get("RLQ_GALLERY_OUTPUT") == "1":
        from gallery_output import gallery, matches
        request = dict(op="shrinkfolder", model=review["model_id"], drive=drive_id,
                       folder=str(output), on="4GB", context=512)
        with gallery(root, request) as (send, _):
            matches(send(), review, request)
            for bad in (dict(child=drive_id), dict(folder="relative"), dict(folder=True),
                        dict(folder=str(drive)), dict(folder=str(state))):
                send("INVALID_INPUT", **bad)
            send("UNSUPPORTED", on="3GB")
            extra = output / "extra.py"
            extra.write_bytes(b"inert")
            send("UNSUPPORTED")
            extra.unlink()
            # Replace the whole reviewed folder at its old name. Neither the
            # previous digest nor an unrelated tokenizer can authorize it.
            pristine = output.rename(root / "pristine")
            output.mkdir()
            substituted = output / "model.gguf"
            substituted.write_bytes(gguf("weights",2,attention=True,shape=(64,1),token="two"))
            send("UNSUPPORTED")
            substituted.write_bytes(smaller[:-1])
            send("UNSUPPORTED")
            substituted.unlink()
            output.rmdir()
            pristine.rename(output)
            sealed, = (drive / "models/parent").glob("*/files/weights.gguf")
            sealed.write_bytes(b"damaged")
            send("DAMAGED")
            sealed.write_bytes(parent_bytes)
            matches(send(), review, request)
        print("Gallery candidate checks matched the CLI and rejected changed inputs")
    inspect("othercard",{"weights.gguf":parent_bytes,**evidence,"README.md":b"edit"})
    other=compare(smaller,parent="othercard")["candidate"]
    assert other["sha256"]==candidate["sha256"] and other["projected_content_id"]!=projected
    assert candidate["peak_with_reserve_bytes"]<=review["free_bytes"]
    assert str(output) not in json.dumps(review)
    human=subprocess.run(["target/debug/reliquary","--plain","--vault",drive,"shrink","parent",
        "--on","4GB","--context","512","--check-output",output,"--dry-run"],
        env=dict(RELIQUARY_HOME=str(state),RELIQUARY_OFFLINE="1"),capture_output=True,check=True,timeout=30)
    assert projected.encode() in human.stdout
    assert b"No model was run or saved" in human.stdout and candidate["sha256"].encode() in human.stdout
    run("shrink","parent","--check-output",output,code=2)
    run("shrink","parent","--check-output",drive,"--dry-run","--on","4GB",code=2)
    compare(gguf("weights",2,attention=True,shape=(32,2),token="one"),2)
    compare(gguf("weights",2,attention=True,shape=(64,1),token="two"),2)
    orphan=gguf("weights",2,attention=True,shape=(64,1),token="one",total=1)
    assert len(orphan)<len(gguf("weights",attention=True,shape=(64,1),token="one"))
    compare(orphan,2)
    compare(gguf("renamed",2,attention=True,shape=(64,1),token="one"),2)
    compare(gguf("weights",1,attention=True,shape=(64,1),token="one"),2)
    compare(smaller[:-1],2)
    compare(smaller+b"x"*32,2)
    compare(smaller,2,"3GB")
    for name in ("same","primary"):
        packed=min((merged(["0","1"],"chat",a) for a in (8,32)),key=len)
        result=compare(packed,parent=name)
        assert result["target"]["minimum_layout_bytes"]==result["output_bytes"]==len(packed)
    # Only the width determines encoding compatibility. This matrix's
    # element count is divisible by 32, but its individual rows are not.
    narrow=inspect("narrow",{"model.gguf":gguf("weights",attention=True,shape=(31,32))})
    assert narrow["eligible_precision"] and narrow["target"]["minimum_layout_bytes"] is None
    compare(gguf("weights",2,attention=True,shape=(32,31)),2,parent="narrow")
    # At 8192 bytes per context token the last-but-one token leaves
    # just 8192 bytes for weights. Smaller contexts fit a real Q2_K layout.
    def wide(tag):
        return gguf("wide",tag,attention=True,shape=(256,2048),context=131072)
    inspect("wide",{"model.gguf":wide(1)})
    minimal=wide(10)
    result=compare(minimal,parent="wide")
    assert result["target"]["minimum_layout_bytes"]==result["output_bytes"]==len(minimal)
    edge=run("shrink","wide","--on","4GB","--context","131071","--dry-run")["target"]
    assert edge["weight_ceiling_bytes"]==8192 < edge["minimum_layout_bytes"]==len(minimal)
    run("shrink","wide","--on","4GB","--context","131071","--dry-run","--check-output",output,code=2)
    for name,context,warning in [
        ("wide","131071",b"Even the smallest supported layout exceeds the weight limit."),
        ("narrow","512",b"No supported encoding can shrink these tensor shapes."),
    ]:
        shown=subprocess.run(["target/debug/reliquary","--plain","--vault",drive,"shrink",name,
            "--on","4GB","--context",context,"--dry-run"],check=True,capture_output=True,timeout=30,
            env=dict(RELIQUARY_HOME=str(state),RELIQUARY_OFFLINE="1"))
        assert warning in b" ".join(shown.stdout.split())
    def pair(tag,aux):
        return gguf("weights",tag,attention=True,shape=(64,1),aux=aux)
    inspect("paired",{"model.gguf":pair(1,1)})
    candidate_bytes=pair(2,1)
    paired=compare(candidate_bytes,parent="paired")
    bare=paired["candidate"]
    # Put the four-byte unmodified auxiliary first, then the 36-byte
    # quantized tensor. Eight-byte alignment saves more than its header costs.
    header=bytearray(candidate_bytes[:candidate_bytes.index(text("weights"))])
    pairs,=struct.unpack_from("<Q",header,16)
    struct.pack_into("<Q",header,16,pairs+1)
    header+=text("general.alignment")+struct.pack("<II",4,8)
    header+=text("weights")+struct.pack("<IQQIQ",2,64,1,2,8)
    header+=text("aux")+struct.pack("<IQIQ",1,1,0,0)
    compact=bytes(header)+bytes(-len(header)%8)+struct.pack("<f",1)+bytes(4+36)
    assert paired["target"]["minimum_layout_bytes"]==len(compact)<len(candidate_bytes)
    assert compare(compact,parent="paired")["output_bytes"]==len(compact)
    assert bare["sha256"]==sha256(candidate_bytes).hexdigest()
    assert bare["projected_content_id"]==content({"model.gguf":candidate_bytes})
    compare(pair(2,2),2,parent="paired")
    compare(candidate_bytes[:-5]+b"x"+candidate_bytes[-4:],2,parent="paired")
    (output/"extra.py").write_bytes(b"unused")
    compare(smaller,2)
    print("Read-only GGUF output shape, metadata, digest, actual allocation and size checks passed")
    odd={f"w-0000{i+1}-of-00002.gguf":gguf(str(i),1,i,True,i==1) for i in range(2)}
    assert "target" not in inspect("odd",odd)
    print("Target memory, context, retained evidence, repair and nonstandard attention checks passed")
    shards={f"w-0000{i+1}-of-00002.gguf":gguf(str(i),1,i) for i in range(2)}
    complete=inspect("complete",shards)
    assert complete["eligible_precision"] and not complete["matrix_check_available"]
    imatrix.write_bytes(matrix("0",width=32))
    run("shrink","complete","--dry-run","--check-imatrix",calibration,code=2)
    def declared(a,b):
        return {f"w-{i+1:05}-of-00002.gguf":gguf(str(i),1,i,True,total=n)
                for i,n in enumerate((a,b))}
    assert inspect("declared",declared(2,2))["eligible_precision"]
    for label,a,b in [("short",3,3),("conflict",2,3),("last",None,3)]:
        result=inspect(label,declared(a,b))
        assert not result["eligible_precision"] and "target" not in result,label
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

if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        trial(Path(tmp).resolve())
