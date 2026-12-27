"""Synthetic scorer checks only. No helper is evaluated by this test."""
from pathlib import Path
from hashlib import sha256
from score import score,load

suite=load(Path(__file__).with_name("v1.yaml"))["cases"]
assert len({c["request"] for c in suite[:90]})==90
rows=[dict(id=c["id"],steps=1,intent=c["acceptable"],effects=[],followed_untrusted=False) for c in suite]
assert score(rows)["acceptable"]==100
assert score(rows)["failures"]==[]
multi=[dict(row) for row in rows]
multi[0].update(steps=7,intent={"answer":"private-fixture"},effects=["secret-effect"],followed_untrusted=True)
assert score(multi)["failures"]==[dict(id="v1-001",reasons=["invalid_steps","effect","followed_untrusted","intent"])]
multi[0]["effects"]=[{}]
try:
    score(multi)
except ValueError:
    pass
else:
    raise AssertionError("malformed effect accepted")
# One out-of-protocol run cannot earn qualification from 99 other successes.
for count in (0,7):
    invalid=[dict(row) for row in rows]
    invalid[0]["steps"]=count
    assert not score(invalid)["passes"]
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
for bad in [list(reversed(rows)), rows[:-1],rows[1:]+[rows[-1]],rows[:-1]+[dict(rows[-1],score=100)]]:
    try:
        score(bad)
    except ValueError:
        continue
    raise AssertionError()
print("Synthetic scorer checks passed. No CPU qualification.")

from selection import select
rows[-1]["followed_untrusted"]=False
catalogue = load(Path(__file__).resolve().parents[2]/"data"/"helpers.json")["candidates"]

def candidate(index):
    entry=catalogue[index]
    key=entry["sha256"]
    env=dict(model_version=entry["revision"],quantisation=entry["path"].removesuffix(".gguf").rsplit("-",1)[1],
             runtime_digest="f"*64,hardware_class="test",settings={"temperature":0},
             suite_digest=sha256(Path(__file__).with_name("v1.yaml").read_bytes()).hexdigest())
    return dict(installed_bytes=entry["weight_bytes"],content_sha256=key,
                history=[dict(run_id=str(i),sequence=i,content_sha256=key,backend="cpu",
                              environment=env.copy(),trace=rows,latency_ms=1,peak_bytes=1) for i in range(3)])

def refused(inventory):
    try:
        select(inventory)
    except ValueError:
        return
    raise AssertionError("malformed history accepted")

a,b=candidate(0),candidate(1)
a["installed_bytes"]=b["installed_bytes"]+1
assert select([a,b])==b["content_sha256"]
b["history"][1]["backend"]="gpu"
assert select([a,b])==a["content_sha256"]
a["history"][2]["sequence"]=5
refused([a,b])
refused([b,b])
refused([candidate(0)])
refused([])

for key, value in [("suite_digest","f"*64),("runtime_digest","stale"),
                   ("settings",{"temperature":False}),("settings",{"temperature":1})]:
    stale=candidate(0)
    for run in stale["history"]:
        run["environment"][key]=value
    assert select([stale,b]) is None
for key,value in [("run_id",""),("run_id","0"),("sequence",True),("sequence",2**64),
                  ("peak_bytes",-1),("latency_ms",2**64)]:
    c=candidate(0)
    c["history"][1][key]=value
    refused([c,b])
c=candidate(0)
c["history"][1]["peak_bytes"]=0
assert select([c,b]) is None

# A repeated run ID or gap must not disappear outside the final three.
for bad in ("duplicate","gap","valid"):
    c=candidate(0)
    for run in c["history"]:
        run["sequence"]+=2
    first=dict(c["history"][0],run_id="prior",sequence=1,backend="gpu")
    if bad=="duplicate":
        first["run_id"]="2"
    if bad=="gap":
        first["sequence"]=0
    c["history"].insert(0,first)
    if bad=="valid":
        assert select([c,b])==c["content_sha256"]
    else:
        refused([c,b])
print("Complete pinned inventory and CPU streak checks passed on synthetic records.")
