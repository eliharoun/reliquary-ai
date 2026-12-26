"""Rank already authenticated CPU qualification histories. No launch authority."""
from score import score

def select(candidates):
    eligible=[]
    for candidate in candidates:
        size=candidate["installed_bytes"]
        key=candidate["content_sha256"]
        if type(size)!=int or size<=0 or len(key)!=64 or not all(c in "0123456789abcdef" for c in key):
            raise ValueError("invalid inventory")
        runs=candidate["history"][-3:]
        if len(runs)!=3:
            continue
        if len({r["run_id"] for r in runs})!=3:
            continue
        if any(type(r["sequence"])!=int or r["sequence"]!=runs[0]["sequence"]+i for i,r in enumerate(runs)):
            continue
        if any(r["backend"]!="cpu" or r["content_sha256"]!=key or
               r["environment"]!=runs[0]["environment"] or not score(r["trace"])["passes"]
               for r in runs):
            continue
        env=runs[0]["environment"]
        if not all(env.get(k) for k in ("model_version","quantisation","runtime_digest","hardware_class","settings","suite_digest")):
            continue
        if not all(all(type(r[k])==int and r[k]>0 for k in ("latency_ms","peak_bytes")) for r in runs):
            continue
        eligible.append((size,key))
    return min(eligible)[1] if eligible else None
