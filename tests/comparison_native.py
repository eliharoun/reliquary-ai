"""Exercise native comparison validation and decisions without opening windows."""
from copy import deepcopy
from hashlib import sha256
import json
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

LABELS = Path("locales/en/comparison.json")
VAULT = "01930fff-aaa0-7000-8000-000000000004"
OP = "01930fff-aaa0-7000-8000-000000000005"
NOW = 1_800_000_000


def fixture(kind="consent", blind=True, judged=False):
    judge_settings = dict(temperature=0.0, seed=42, max_tokens=64)
    settings = dict(seed=42, temperature=0.25, max_tokens=100)
    plan = dict(plan_hash="d"*64, blind=blind)
    if kind == "results":
        models = []
        for slot in (1, 2):
            run = dict(response="private\n\u001b[2J\u202e!", checks=[False])
            row = dict(id="demo", runs=[run], distinct_responses=1)
            model = dict(slot=slot, tasks=[row])
            if not blind:
                run.update(first_visible_ms=2, tokens_per_second=5.25, peak_bytes=None)
                model.update(model_digest=str(slot)*64, runtime_digest="b"*64)
            models.append(model)
        task = dict(id="demo", prompt="private task", checks=[dict(valid_json=True)])
        plan.update(report=dict(name="Batch", models=models, tasks=[task], settings=settings))
        if judged:
            verdict = dict(rankings=[[1, 2]])
            if not blind:
                verdict.update(model_digest="3"*64, runtime_digest="b"*64, settings=judge_settings)
            plan["report"]["ai_judging"] = verdict
    else:
        plan.update(vault_id=VAULT, created_at=NOW, expires_at=NOW+1800)
        if kind == "judge":
            del plan["blind"]
            plan.update(purpose="ai_judging", operation_id=OP, version="v1.2.3",
                        model_digest="3"*64, runtime_digest="b"*64, batch_bytes=500,
                        batch_sha256="f"*64, task_count=2, settings=judge_settings,
                        includes_prompts=True, includes_responses=True, network=False)
        elif kind == "save":
            plan.update(destination="RELIQUARY_HOME/comparison-"+OP, ranking=[] if blind else [2,1])
        else:
            assert kind == "consent"
            plan.update(purpose="comparison", operation_id=OP, version="v1.2.3",
                        model_digests=["1"*64,"2"*64], runtime_digest="b"*64, batch_bytes=500,
                        batch_sha256="f"*64, task_count=2, repeat=3, settings=settings,
                        generations=12, max_output_tokens=1200, max_response_bytes=65536,
                        max_total_response_bytes=4194304, destination="memory", execution=True,
                        network=False, save_report=False, ai_judging=False)
    return dict(plan=plan, challenge="c"*64, labels_sha256=sha256(LABELS.read_bytes()).hexdigest())


def trials():
    for key, value, valid in [
        ("peak_bytes", 8388608, True), ("peak_bytes", 0, False),
        ("peak_bytes", -1, False), ("peak_bytes", True, False),
        ("peak_bytes", 1.5, False), ("peak_bytes", "unknown", False),
        ("first_visible_ms", False, False), ("first_visible_ms", -1, False),
        ("tokens_per_second", False, False), ("tokens_per_second", -1, False),
        ("tokens_per_second", None, False),
    ]:
        data = fixture("results", False)
        data["plan"]["report"]["models"][0]["tasks"][0]["runs"][0][key] = value
        yield "results", data, valid
    for kind in ["consent", "results", "save", "judge"]:
        for blind in [True,False]:
            yield kind, fixture(kind,blind), True
        sample = fixture(kind)
        for path, bad in [("challenge","C"*64),("plan.blind",1),("plan.plan_hash","invalid"),
                          ("plan.unexpected",True)]:
            data = deepcopy(sample)
            target = data["plan"] if "." in path else data
            target[path.split(".")[-1]] = bad
            yield kind,data,False
        for other in ["consent","results","save","judge"]:
            if other != kind:
                yield other,sample,False
        if kind != "results":
            for change in [dict(created_at=NOW+1),dict(created_at=NOW-1800,expires_at=NOW),
                           dict(expires_at=NOW+1801),dict(vault_id="bad")]:
                data = deepcopy(sample)
                data["plan"].update(change)
                yield kind,data,False
    for change in [dict(network=True), dict(purpose="comparison"), dict(includes_prompts=False),
                   dict(includes_responses=1), dict(task_count=101), dict(model_digest="123"),
                   dict(batch_bytes=6*1024*1024+1), dict(responses=[]), dict(blind=False),
                   dict(version="v01.0.0"), dict(runtime_digest="E"*64)]:
        data = fixture("judge")
        data["plan"].update(change)
        yield "judge", data, False
    for change in [dict(seed=43),dict(temperature=False),dict(temperature=0.1),dict(max_tokens=65)]:
        data = fixture("judge")
        data["plan"]["settings"].update(change)
        yield "judge", data, False
    data = fixture("judge")
    data["plan"].update(task_count=100,batch_bytes=6*1024*1024)
    yield "judge", data, True
    for blind in [True, False]:
        for marker in [False, 1, True]:
            unavailable = fixture("results", blind)
            unavailable["plan"]["judge_unavailable"] = marker
            yield "results", unavailable, marker is True
        conflict = fixture("results", blind, judged=True)
        conflict["plan"]["judge_unavailable"] = True
        yield "results", conflict, False
        data = fixture("results", blind, judged=True)
        yield "results", data, True
        for bad in [[],[[1,2],[2,1]],[[2,2]],[[1]],[[True,2]],[[1,3]],[[2,1.0]]]:
            data["plan"]["report"]["ai_judging"]["rankings"] = bad
            yield "results", data, False
        data = fixture("results", blind, judged=True)
        data["plan"]["report"]["ai_judging"]["model_digest"] = "1"*64
        yield "results", data, False
    for change in [dict(network=True),dict(execution=1),dict(save_report=True),dict(ai_judging=True),
                   dict(destination="profile"),dict(settings={}),dict(model_digests=["f"*64,"a"*64]),
                   dict(model_digests=["a"*64,"a"*64]),dict(max_output_tokens=1),
                   dict(operation_id="bad"),dict(version="v01.0.2"),dict(generations=10)]:
        data = fixture()
        data["plan"].update(change)
        yield "consent",data,False
    for change in [dict(destination="../private"),dict(ranking=[1,2]),dict(blind=False,ranking=[2,2]),
                   dict(blind=False,ranking=[True,2]),dict(blind=False,ranking=[2,1,4])]:
        data = fixture("save")
        data["plan"].update(change)
        yield "save",data,False
    data = fixture("results")
    model = data["plan"]["report"]["models"][0]
    model["model_digest"] = "a"*64
    yield "results",data,False
    data = fixture("results")
    run = data["plan"]["report"]["models"][1]["tasks"][0]["runs"][0]
    for size in (65536,65537):
        run["response"] = "x"*size
        yield "results",data,size == 65536


HARNESS = r'''
import Foundation
let labels = try Data(contentsOf: URL(fileURLWithPath:CommandLine.arguments[1]))
let now:Int64 = 1800000000
var total = 0
while let row = readLine() {
  let parts = row.split(separator:" ",maxSplits:2)
  let mode = ComparisonConsent.Mode(rawValue:"--comparison-" + parts[0])!
  let input = Data(parts[2].utf8)
  let result = ComparisonConsent.validate(input,mode:mode,now:now)
  precondition((result != nil) == (parts[1] == "yes"),"trial \(total)")
  total += 1
  guard let review = result else { continue }
  let words = review.labels(labels)!
  precondition(review.labels(labels + Data([32])) == nil)
  let details = review.details(words)!
  precondition(!details.contains("\u{1b}") && !details.contains("\u{202e}"))
  precondition(review.fresh(now+1799) && !review.fresh(now-1) && !review.fresh(now+1800))
  let hash = String(repeating:"d",count:64)
  let approve = { review.approval(typed:$0,record:false,now:now) }
  precondition(approve(hash+" ") == nil && approve(hash.uppercased()) == nil)
  precondition(review.approval(typed:hash,record:true,now:now) == nil)
  precondition(review.approval(typed:hash,record:false,now:now+1800) == nil)
  func check(_ data:Data?, _ effect:String, _ value:Any) {
    let line = data!
    precondition(line.last == 10 && line.count < 512)
    let got = try! JSONSerialization.jsonObject(with:line) as! NSDictionary
    let expected:NSDictionary = ["challenge":String(repeating:"c",count:64),"plan_hash":hash,effect:value]
    precondition(got == expected)
  }
  if mode == .results {
    precondition(details.contains(words["peak_scope"]!) != review.blind)
    precondition(approve(hash) == nil && details.contains("private task") && details.contains("\\u202e"))
    if parts[2].contains("ai_judging") {
      precondition(details.contains(words["suggestion"]!) && details.contains(words["advisory"]!))
      precondition(details.contains("[1,2]") && details.contains(words["model_digest"]!) != review.blind)
    } else { precondition(!details.contains(words["suggestion"]!)) }
    if parts[2].contains("judge_unavailable") {
      precondition(details.contains(words["judge_unavailable"]!))
      precondition(details.contains(words["rank_available"]!) == review.blind)
    }
    check(review.decision(nil,now:now),"ranking",[Int]())
    if review.blind {
      check(review.decision("2 1",now:now),"ranking",[2,1])
    } else { precondition(review.decision("2 1",now:now) == nil) }
    for bad in ["","1","2 2","1 0"," 2 1","2 01","2 1\n","1 +2"] {
      precondition(review.decision(bad,now:now) == nil)
    }
    precondition(review.decision(nil,now:now+1800) == nil)
  } else {
    precondition(!details.contains("private task") && details.contains("01930fff-aaa0"))
    precondition(review.decision(nil,now:now) == nil)
    if mode == .judge {
      precondition(words["title"] == words["judge_title"] && words["approve"] == words["judge_approve"])
      precondition(details.contains(words["model_digest"]!) && details.contains(words["judge_scope"]!))
      check(approve(hash),"judge",true)
    } else { check(approve(hash),mode == .save ? "save":"execute",true) }
  }
}
print(total)
'''


def main():
    lines = []
    for kind, data, valid in trials():
        raw = json.dumps(data, separators=(",", ":"))
        lines.append(f"{kind} {'yes' if valid else 'no'} {raw}")
        if valid:
            lines.append(f'{kind} no {{"challenge":"extra",{raw[1:]}')
    with TemporaryDirectory() as folder:
        main = Path(folder)/"main.swift"
        main.write_text(HARNESS)
        binary = main.with_suffix("")
        subprocess.run(["swiftc","-module-cache-path","target/swift-cache",main,
                        "desktop/Comparison.swift","-o",binary],check=True,timeout=120)
        result = subprocess.check_output([binary,LABELS],input="\n".join(lines).encode(),timeout=30)
        assert int(result) == len(lines)
    print(f"Native comparison checks passed {len(lines)} trials")


if __name__ == "__main__":
    main()
