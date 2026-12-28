"""F13. Whole-vault approval and incremental copy through both CLI names."""
from pathlib import Path
import json
import subprocess
import tempfile
from profile_change import change_host


def run(root):
    source = root/"source"
    destination = root/"backup"
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root/"state"), RELIQUARY_OFFLINE="1")

    def cli(vault, *args, status=0, binary="rlq", human=False):
        command = [Path("target/debug")/binary, "--plain" if human else "--json", "--vault", vault, *args]
        result = subprocess.run(command, env=env, capture_output=True, timeout=30,
                                stdin=subprocess.DEVNULL)
        assert result.returncode == status, (command, result.returncode, result.stdout, result.stderr)
        if human:
            return result.stdout.decode()
        obj = json.loads(result.stdout)
        return obj["data"] if status == 0 else obj["error"]

    for vault in (source, destination):
        cli(vault, "vault", "create", "--yes")
    for name in ("one", "two"):
        origin = root/name
        origin.mkdir()
        (origin/"content").write_text(name)
        cli(source,"add",origin,"--yes")
    goals=["settings","set","copies","one"]
    cli(source,*goals,"0","--yes",status=2)
    cli(source,*goals,"high","--yes",status=2)
    cli(source,"settings","set","priority","one","3","--yes",status=2)
    cli(source,*goals,"3","--yes")
    assert list(cli(source,"settings","get")["goals"].values())==[3]
    assert "Independent copy goal" in cli(source,"list",human=True)
    cli(source,"undo","--yes")
    assert not cli(source,"settings","get")["goals"]
    cli(source,"settings","set","priority","one","high","--yes")
    target=["save","--plan","250GB","--for","code,writing","--to",destination]
    before={p:p.lstat().st_mtime_ns for p in root.rglob("*")}
    proposal=cli(source,*target)
    volume=proposal["volume"]
    assert volume["shared_backing_detected"]
    assert not volume["independence_confirmed"]
    assert volume["same_volume"] and not proposal["destination_verified"]
    assert volume["available_bytes"]>0 and volume["allocation_unit"]>0
    assert volume["budget_bytes"]==max(0,min(250000000000,volume["available_bytes"])-(2<<30))
    assert proposal["new_peak_bytes"]+volume["proposed_bytes"]<=volume["budget_bytes"]
    for r in proposal["recommendations"]:
        assert r["peak_bytes"]>=4*r["data_bytes"]+(64<<20)+262144*len(r["files"])
    assert volume["proposed_bytes"]==0 and all(not c["proposed"] for c in proposal["copies"])
    assert all(c["target_mode"]=="create" and c["allocated_bytes"]>c["data_bytes"]+c["repair_bytes"]
               and c["allocated_bytes"]%volume["allocation_unit"]==0 for c in proposal["copies"])
    assert "same volume" in cli(source,*target,human=True).lower()
    cli(source,*target[:-1],source,status=2)
    assert before=={p:p.lstat().st_mtime_ns for p in root.rglob("*")}
    copy = ["copy", destination]
    assert cli(source,*copy,status=4)["code"] == "NEEDS_APPROVAL"
    plan = cli(source,*copy,"--dry-run")
    assert all(e["backup"]["shared_backing_detected"] for e in plan["batch"])
    assert sorted(e["peak_bytes"] for e in plan["batch"]) == sorted(
        c["peak_bytes"] for c in proposal["copies"])
    assert plan["peak_bytes"] == sum(e["peak_bytes"] for e in plan["batch"])
    assert plan["copy_bytes"] == 6 and len(plan["batch"]) == 2
    assert {e["model"]["name"] for e in plan["batch"]} == {"one","two"}
    assert not list((destination/"models").iterdir())
    preview = cli(source,*copy,"--dry-run",binary="reliquary",human=True)
    for e in plan["batch"]:
        assert e["model"]["id"] in preview
    stored = root/"approval"
    stored.write_text(json.dumps(plan))
    apply = ["--apply-plan",stored,"--yes",*copy]
    cli(source,*apply,"--model","one",status=4)
    cli(source,*apply,binary="reliquary")
    assert cli(source,*apply,status=4)["code"] == "PLAN_USED"
    refresh = cli(source,*copy,"--dry-run")
    assert refresh["copy_bytes"] == 0
    assert [e["backup"]["mode"] for e in refresh["batch"]] == ["verified","verified"]
    before={p:p.lstat().st_mtime_ns for p in root.rglob("*")}
    verified=cli(source,*target,binary="reliquary")
    assert len(verified["copies"])==2
    assert all(c["target_mode"]=="verified" and c["peak_bytes"]==0 and not c["proposed"]
               for c in verified["copies"])
    assert all(c["volume_loss"]=="shared_volume" for c in verified["copies"])
    assert not verified["destination_verified"] and not verified["volume"]["independence_confirmed"]
    assert verified["extra_device_bytes"]==proposal["extra_device_bytes"]>2<<30
    assert "either disk alone" not in cli(source,*target,human=True)
    assert before=={p:p.lstat().st_mtime_ns for p in root.rglob("*")}
    origin=root/"large"
    origin.mkdir()
    payload=b"a"*(1<<20)
    (origin/"sample").write_bytes(payload)
    change_host(env, source, source, "add", origin)
    assert not list((source/"models").rglob("sample"))
    cli(source,"add",origin,"--yes")
    single=[*copy,"--model","large"]
    models=destination/"models"
    change_host(env, source, destination, *single)
    assert not list(models.rglob("sample")), "published after a host change"
    cli(source,*single,"--yes")
    target,=models.rglob("sample")
    damaged=b"X"+payload[1:]
    target.write_bytes(damaged)
    change_host(env, source, destination, *single)
    assert target.read_bytes()==damaged, "repaired after a host change"
    cli(source,*copy,"--yes")
    assert target.read_bytes()==payload
    print("Both CLI names, whole-vault approval, selection mismatch, replay and verified skips OK")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        run(Path(tmp).resolve())
