"""Create a fresh, disposable large gallery. Never open an existing profile."""

import json
import os
from pathlib import Path
import struct
import subprocess
import tempfile

root = Path(tempfile.mkdtemp(prefix="Reliquary-Gallery-")).resolve()
print(root, flush=True)
env = {
    "PATH": os.environ["PATH"],
    "HOME": str(root),
    "RELIQUARY_HOME": str(root / "profile"),
}
names = ["cedar", "dune", "luna", "estuary"]
families = "alpine birch coral drift ember forest glade harbor iris juniper kestrel lagoon meadow north opal prairie quartz ridge spruce tide umber valley wave zephyr willow aurora".split()
names.extend(
    f"{family}-{task}"
    for family in families
    for task in ("chat", "code", "vision", "instruct")
)
assert len(set(names)) == 108


def sample(name, index):
    directory = root / "Samples" / name
    directory.mkdir(parents=True)
    n = 256 * (1 + index)
    header = json.dumps(
        {
            "demo.weight": {
                "dtype": "F32",
                "shape": [index + 1, 256],
                "data_offsets": [0, n * 4],
            }
        }
    ).encode()
    header += b" " * (-len(header) % 8)
    (directory / "model.safetensors").write_bytes(
        struct.pack("<Q", len(header)) + header + struct.pack("<f", index / 1000) * n
    )
    (directory / "README.md").write_text(
        f"# {name}\nSynthetic archive for local testing. No trained weights or executable code.\n"
    )
    return str(directory)


with subprocess.Popen(
    ["target/debug/examples/gallery"],
    env=env,
    stdin=subprocess.PIPE,
    stdout=subprocess.PIPE,
    text=True,
) as worker:

    def send(op, **fields):
        print(json.dumps(dict(op=op, **fields)), file=worker.stdin, flush=True)
        while True:
            result = json.loads(worker.stdout.readline())
            if "event" not in result:
                if "error" in result:
                    raise RuntimeError(op, result["error"])
                return result["result"]

    def apply(op, **fields):
        p = send(op, **fields)
        if not p["offline"] or p["network"] or p["permanent"]:
            raise RuntimeError(op)
        return send("approve", hash=p["plan_hash"])

    travel = apply("create", folder=str(root), name="Travel")["vault_id"]
    send("list")
    subprocess.run(
        [
            "target/debug/rlq",
            "--offline",
            "--vault",
            str(root / "Travel"),
            "settings",
            "set",
            "default-vault",
            "current",
            "--yes",
        ],
        env=env,
        check=True,
        stdout=subprocess.DEVNULL,
    )
    archive = apply("create", folder=str(root), name="Archive")["vault_id"]
    apply("create", folder=str(root), name="Spare")
    assert send("list")["collection"]["id"] == travel
    sample("silver-pine", 120)
    for i, name in enumerate(names):
        output = apply("save", folder=sample(name, i))
        if name in ("dune", "estuary"):
            apply("copy", model=output["model_id"], target=archive)
        if (i + 1) % 10 == 0:
            print(i + 1, flush=True)
    library = send("list")["collection"]
    assert len(library["groups"]) == len(names)
    assert {m["name"] for m in library["models"]} == set(names)
    items = {m["name"]: m["content_id"] for m in library["models"]}
    view = library["organizer"]
    for change in [
        dict(change="favorite", content=items["alpine-chat"]),
        dict(change="favorite", content=items["cedar"]),
        dict(change="create", name="Shortlist", content=items["alpine-chat"]),
        dict(change="membership", name="Shortlist", content=items["cedar"]),
        dict(change="membership", name="Shortlist", content=items["dune"]),
    ]:
        view = send("organize", revision=view["revision"], change=change)
    assert len(view["collections"]["Shortlist"]) == 3 and len(view["favorites"]) == 2
    worker.stdin.close()
    assert worker.wait() == 0
    print("Ready", len(names), flush=True)
