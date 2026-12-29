"""Run the real terminal path with two eligible inert GGUFs and a signed cache."""
import json
import os
from pathlib import Path
import pty
import subprocess
import tempfile

from provider_review import trial


def exercise(root):
    first_id, key = trial(root, pair=True)
    tasks = root / "batch.yaml"
    tasks.write_text("""name: Trial
settings: {temperature: 0.2, seed: 5, max_tokens: 10}
tasks:
  - id: example
    prompt: "private-sentinel"
    checks: [{valid_json: true}]
""")
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root / "state"), RELIQUARY_OFFLINE="1", NO_COLOR="1")
    binary = "target/debug/rlq"
    args = [binary, "--vault", root / "vault", "compare", tasks,
            "--model", "sample", "--model", "small", "--blind",
            "--runtime-key", key, "--engine-version", "v1.10.0"]

    def snapshot():
        return {p: (p.lstat().st_ino, p.lstat().st_mtime_ns) for p in root.rglob("*")}

    before = snapshot()
    preview = subprocess.run([*args, "--json", "--dry-run"], env=env, capture_output=True,
                             timeout=60, check=True)
    data = json.loads(preview.stdout)["data"]
    assert data["inventory_match"] and data["eligible_count"] == 2 and not data["execution"]
    # The model is selected by name and nominated as judge by ID. Reject
    # the alias before presenting a plan or starting even the first model.
    for suffix, expected in [([], 6), (["--judge", first_id], 2)]:
        master, slave = pty.openpty()
        try:
            result = subprocess.run([*args, *suffix], env=env, stdin=slave, stdout=slave,
                                    stderr=slave, timeout=60)
            os.set_blocking(master, False)
            text = os.read(master, 8192)
            assert result.returncode == expected, (result.returncode, text[:300])
            if not suffix:
                assert b"No prompts were sent" in text
            assert b"private-sentinel" not in text and key.encode() not in text and b"plan hash" not in text
        finally:
            os.close(slave)
            os.close(master)
    orphan = subprocess.run([binary, "--runtime-comparison-worker"], env=env,
                            input=b"", capture_output=True, timeout=10)
    assert orphan.returncode > 0 and not orphan.stdout and not orphan.stderr
    assert snapshot() == before


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve())
    print("Signed unqualified cache refused before consent. No prompts or writes.")
