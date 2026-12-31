"""Native Mac chat checks with an inert signed vault and an isolated UI transcript."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

from gallery_host import compile_host
from provider_review import trial


def exercise(root):
    sample = root / "fixture"
    sample.mkdir()
    model, key = trial(sample, pair=True)
    output = root / "screens"
    output.mkdir()
    env = {**os.environ, "RELIQUARY_HOME": str(sample / "state"), "RELIQUARY_OFFLINE": "1"}
    compile_host(root, env)
    preview = [root / "preview", output]

    def snapshot():
        return {p: (p.lstat().st_ino, p.lstat().st_mtime_ns) for p in sample.rglob("*")}

    before = snapshot()
    # A matched display alone must not authorise the production worker.
    subprocess.run([*preview, "--signed-run", model, key], env=env, timeout=100, check=True)
    assert snapshot() == before

    # Read real inventory and review data. Close the worker before simulating any
    # messages. The transcript reader can only answer the exact scripted requests.
    with subprocess.Popen(["target/debug/examples/gallery"], env=env, text=True,
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as worker:
        def capture(request):
            assert request["op"] in ("list", "runcheck")
            print(json.dumps(request), file=worker.stdin, flush=True)
            return json.loads(worker.stdout.readline())["result"]

        listing = capture(dict(op="list"))
        drive = listing["collection"]["id"]
        binding = dict(drive=drive, model=model)
        selection = dict(**binding, key=key, version="v1.10.0", context=512)
        check = dict(op="runcheck", **selection)
        result = capture(check)
        worker.stdin.close()
        assert worker.wait(timeout=10) == 0
    report = result["report"]
    assert listing["offline"] and report["runtime"]["qualification"] == "unqualified"
    launch = dict(op="vaultchat", **selection, inputs=report["inputs"]["inputs_sha256"],
                  manifest=report["runtime"]["manifest_sha256"])
    script = []

    def expect(request, response, *deltas):
        script.append((request, [*deltas, dict(result=response)]))

    def ticket(number):
        return f"0193a000-1111-7000-8000-1111ccdd{number:04d}"

    def status(number, turn):
        return dict(id=ticket(number), model_id=model, vault_id=drive, turn=turn,
                    engine="llama.cpp", history=False, context=512)

    expect(dict(op="list"), listing)
    expect(check, result)
    expect(launch, False)
    expect(launch, status(0, 0))
    for i, text in enumerate(("First question", "Second question")):
        # Valid second reply under 512 KiB raw, over the history cap after JSON escaping.
        chunks = ['" ' * 22000] * 8 if i else []
        expect(dict(op="vaultturn", **binding, id=ticket(i), prompt=text), status(i+1, i+1),
               *(dict(delta=dict(id=ticket(i), text=chunk)) for chunk in chunks),
               dict(delta=dict(id=ticket(i), text="<img src=x>")),
               dict(delta=dict(id=ticket(i), text=text)))
    expect(dict(op="vaultend", **binding, id=ticket(2)), True)
    expect(check, result)
    expect(launch, status(3, 0))
    expect(dict(op="vaultturn", **binding, id=ticket(3), prompt="Rejected replay"), status(3, 1),
           dict(delta=dict(id=ticket(3), text="Uncommitted response")))
    expect(dict(op="cancel"), True)
    transcript = root / "responses.json"
    transcript.write_text(json.dumps(script))
    subprocess.run([*preview, "--vault-chat-ui", model, key, sys.executable, transcript],
                   env=env, timeout=90, check=True)
    assert snapshot() == before


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve())
