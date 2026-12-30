"""One exact offline memory-fit follow-up across two native gallery sessions."""
import json
from pathlib import Path
import subprocess
import tempfile

from gallery_host import compile_host
from local_chat import weights


def trial(root):
    vault = root / "Travel"
    profile = root / "state"
    env = dict(HOME=str(root), RELIQUARY_HOME=str(profile), RELIQUARY_OFFLINE="1",
               RELIQUARY_LANGUAGE="en", PATH="/usr/bin:/bin")

    def cli(*args):
        raw = subprocess.check_output(
            ["target/debug/rlq", "--json", "--vault", vault, *args], env=env,
            stdin=subprocess.DEVNULL, timeout=60)
        return json.loads(raw)["data"]

    def media():
        return {p: (p.stat().st_ino, p.stat().st_mtime_ns, p.read_bytes() if p.is_file() else None)
                for p in vault.rglob("*")}

    cli("vault", "create", "--yes")
    source = root / "sample"
    source.mkdir()
    (source / "weights.gguf").write_bytes(weights())
    # One tile, identical name and bytes, two distinct approved purposes.
    archive = cli("add", source, "--yes")["model_id"]
    ready = cli("add", source, "--source", "folder-chat", "--yes")
    model = ready["model_id"]
    a, b = cli("list")["models"]
    assert archive != model and {archive, model} == {a["id"], b["id"]}
    assert a["name"] == b["name"] == "sample" and a["content_id"] == b["content_id"]
    assert "capacity" not in json.loads((profile / "drives.json").read_bytes())
    before = media()
    compile_host(root, {})
    for phase in ("first", "second"):
        subprocess.run([root / "preview", root, "--fit-notice", phase, model, archive],
                       check=True, env=env, timeout=90)
        state = json.loads((profile / "drives.json").read_bytes())
        assert state["capacity"][ready["vault_id"]]["eligible"] == [model]
        assert not list(profile.glob("*.runs"))
        assert media() == before

    # A damaged payload still has a readable header. Never advance the
    # baseline or offer the other same-name copy in its place.
    cli("fit", "--clear-remembered", "--yes")
    selected = next(copy for copy in (a, b) if copy["id"] == model)
    file = vault / "models" / selected["location"] / "files" / "weights.gguf"
    original = file.read_bytes()
    file.write_bytes(original[:-1] + bytes([original[-1] ^ 1]))
    damaged = media()
    refused = subprocess.run(["target/debug/rlq", "--json", "--vault", vault,
                              "fit", "--remember", "--yes"], env=env, capture_output=True,
                             stdin=subprocess.DEVNULL, timeout=60)
    assert refused.returncode == 4, (refused.returncode, refused.stdout[:300])
    assert json.loads(refused.stdout)["error"]["code"] == "PLAN_CHANGED"
    assert "capacity" not in json.loads((profile / "drives.json").read_bytes())
    assert damaged == media()
    file.write_bytes(original)
    result = cli("fit", "--remember", "--yes")
    assert result["fitting_models"] == [dict(model_id=model, name="sample", content_id=selected["content_id"])]
    print("Damaged copy withheld and exact notice preserved after restoration")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        trial(Path(tmp).resolve())
