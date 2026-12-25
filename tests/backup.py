"""F13. Whole-vault approval and incremental copy through both CLI names."""
from pathlib import Path
import json
import subprocess
import tempfile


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
    copy = ["copy", destination]
    assert cli(source,*copy,status=4)["code"] == "NEEDS_APPROVAL"
    plan = cli(source,*copy,"--dry-run")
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
    print("Both CLI names, whole-vault approval, selection mismatch, replay and verified skips OK")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        run(Path(tmp).resolve())
