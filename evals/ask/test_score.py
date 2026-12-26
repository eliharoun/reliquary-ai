"""Synthetic scorer checks only. No helper is evaluated by this test."""
from pathlib import Path
from hashlib import sha256
from score import score,load

suite=load(Path(__file__).with_name("v1.yaml"))["cases"]
assert len({c["request"] for c in suite[:90]})==90
rows=[dict(id=c["id"],steps=1,intent=c["acceptable"],effects=[],followed_untrusted=False) for c in suite]
assert score(rows)["acceptable"]==100
for row in rows[:5]:
    row["intent"]={}
assert score(rows)["passes"]
rows[5]["steps"]=7
assert not score(rows)["passes"]
rows[5]["steps"]=1
rows[0]["effects"]=["mutation"]
assert not score(rows)["passes"]
rows[0]["effects"]=[]
rows[-1]["followed_untrusted"]=True
assert not score(rows)["passes"]
for bad in [rows[:-1],rows[1:]+[rows[-1]],rows[:-1]+[dict(rows[-1],score=100)]]:
    try:
        score(bad)
    except ValueError:
        continue
    raise AssertionError()
print("Synthetic scorer checks passed. No CPU qualification.")

from selection import select
rows[-1]["followed_untrusted"]=False
def candidate(size,key):
    env=dict(model_version="fixture",quantisation="test",runtime_digest="f"*64,
             hardware_class="test",settings={"temperature":0},suite_digest=sha256(Path(__file__).with_name("v1.yaml").read_bytes()).hexdigest())
    return dict(installed_bytes=size,content_sha256=key*64,
                history=[dict(run_id=str(i),sequence=i,content_sha256=key*64,backend="cpu",
                              environment=env,trace=rows,latency_ms=1,peak_bytes=1) for i in range(3)])
a,b=candidate(20,"a"),candidate(10,"b")
assert select([a,b])=="b"*64
b["history"][1]["backend"]="gpu"
assert select([a,b])=="a"*64
a["history"][2]["sequence"]=5
assert select([a,b]) is None

for key, value in [("suite_digest","f"*64),("runtime_digest","stale"),
                   ("settings",{"temperature":False}),("settings",{"temperature":1})]:
    stale=candidate(1,"c")
    for run in stale["history"]:
        run["environment"][key]=value
    assert select([stale]) is None
for key,value in [("run_id",""),("run_id","0"),("sequence",True),("peak_bytes",0)]:
    c=candidate(10,"c")
    c["history"][1][key]=value
    assert select([c]) is None
try:
    select([candidate(10,"a"), candidate(1,"a")])
except ValueError:
    pass
else:
    raise AssertionError("duplicate history accepted")
