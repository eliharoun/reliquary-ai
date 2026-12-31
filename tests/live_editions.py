"""Only --save-smolvlm approves the pinned pair. Metadata checks cancel every plan."""
import json
import os
from pathlib import Path
from hashlib import file_digest, sha1
import subprocess
import sys
import tempfile


def exercise(root):
    binary = Path("target/debug/examples/gallery")
    if b"RLQ_FIXTURE_PORT" in binary.read_bytes():
        raise RuntimeError("Use the ordinary HTTPS gallery")
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root / "state"))
    with subprocess.Popen([binary], env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          text=True) as worker:
        def send(op, **fields):
            print(json.dumps(dict(op=op, **fields)), file=worker.stdin, flush=True)
            while True:
                reply = json.loads(worker.stdout.readline())
                if "event" not in reply:
                    assert "result" in reply, (op, reply.get("error"))
                    return reply["result"]

        create = send("create", folder=str(root), name="Trial")
        assert not create["network"] and not create["execution"] and create["input"]["action"] == "create"
        send("approve", hash=create["plan_hash"])
        vault = send("list")["collection"]
        for alias in ["qwen", "qwen-coder", "qwen3.5", "smolvlm"]:
            info = send("familyinfo", alias=alias)
            plans = {}
            for variant in ["both"] + (["images"] if alias == "smolvlm" else []):
                plans[variant] = send("reviewfamily", drive=vault["id"], alias=alias, variant=variant)
                send("cancel")
            subprocess.run(["node", "--input-type=module", "-e", """
              import { readFileSync } from 'node:fs'
              import { editionChoices, editionPins, starterModels } from './desktop/sources.mjs'
              import { familyReviewMatches } from './desktop/library.mjs'
              const {alias,info,drive,plans} = JSON.parse(readFileSync(0,'utf8'))
              const card = starterModels().find(c => editionPins(c)?.alias === alias)
              const options = editionChoices(card,info)
              for (const [variant,p] of Object.entries(plans)) {
                const family = options?.find(o => o.variant === variant)
                if (!familyReviewMatches(p,drive,family)) throw Error(alias+' '+variant+' mismatch')
                console.log(alias, variant, p.download_bytes, 'bytes reviewed and cancelled')
              }
            """], input=json.dumps(dict(alias=alias,info=info,plans=plans,
                       drive=dict(id=vault["id"],path=str(root / "Trial")))), text=True, check=True, timeout=30)
        assert send("list")["collection"]["models"] == []
        worker.stdin.close()
        assert worker.wait(timeout=10) == 0


# Independently recorded metadata for the two reviewed revisions. The Git
# object IDs include the blob header. Large weights use raw SHA-256.
SMOLVLM = [
    {
        "README.md": (268, "22533d123a9d10334b32f0a63a9da4f5af438460"),
        "SmolVLM-500M-Instruct-Q8_0.gguf": (436806912, "9d4612de6a42214499e301494a3ecc2be0abdd9de44e663bda63f1152fad1bf4"),
    },
    {
        "README.md": (9918, "add86ea016316649eff3ec3707f81e03c166abd1"),
        "added_tokens.json": (4739, "71dc811700b6aa9274d3697ee7d4fb2d5375e766"),
        "chat_template.json": (516, "510ce0da08797a605b226604f558662fbba02b7c"),
        "config.json": (7339, "d2a7bdf9e204095994fa15a3160a28e4c1fbd505"),
        "generation_config.json": (136, "14051e31eab5938a09976bf8c3e4769491f53a80"),
        "merges.txt": (466391, "69503b13f727ba3812b6803e97442a6de05ef5eb"),
        "model.safetensors": (1015025832, "d05b567eeaf534e83d375551f068ed57b5f52d37c657197f644af5ef9db091a2"),
        "preprocessor_config.json": (486, "893236748032d4bf033823d6a4a0d62b78b6bc0e"),
        "processor_config.json": (68, "b3b1deadd0e6e18c2070fdb0c29074892ea58ffe"),
        "special_tokens_map.json": (1069, "647565708c361dc42350b5c7b79c46a4ff153b18"),
        "tokenizer.json": (3548256, "a4005d1cf3170a31600a5c96f95768166cbc2b28"),
        "tokenizer_config.json": (28336, "232c583dd25339ca8d9b30ca71e6703e69ab26ae"),
        "vocab.json": (800662, "0ad5ecc2035b7031b88afb544ee95e2d49baa484"),
    },
]


def verify_files(folder, expected):
    assert {p.name for p in folder.iterdir()} == set(expected)
    for name, (size, digest) in expected.items():
        path = folder / name
        assert not path.is_symlink() and path.is_file() and path.stat().st_size == size
        with path.open("rb") as f:
            if len(digest) == 64:
                actual = file_digest(f, "sha256")
            else:
                actual = sha1(f"blob {size}\0".encode("ascii"), usedforsecurity=False)
                actual.update(f.read())
        assert actual.hexdigest() == digest


def save_smolvlm(root):
    from gallery_helper_live import offline
    from live_starters import prepare

    if sys.platform != "darwin" or b"RLQ_FIXTURE_PORT" in Path("target/debug/examples/gallery").read_bytes():
        raise SystemExit("Requires the ordinary HTTPS Mac gallery")
    drive = prepare(root)
    vault = root / "vault"
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root / "state"))
    window = subprocess.run([root / "preview", root, "--smolvlm-editions", drive],
                            env=env, stdin=subprocess.DEVNULL, capture_output=True, timeout=2000)
    if window.returncode:
        raise RuntimeError(f"Native SmolVLM transfer failed ({window.returncode})")
    rows = offline(vault, env, "list")["models"]
    assert len(rows) == len({row["id"] for row in rows}) == 2
    total = 0
    for row in rows:
        check = offline(vault, env, "check", row["id"], "--no-repair")
        assert check["vault_id"] == drive and check["intact"] and check["integrity_matches"]
        assert check["model"]["confirmed"] and check["model"]["id"] == row["id"]
        total += check["model"]["total_bytes"]
    assert total == 1456700928
    for files in SMOLVLM:
        weight, = [name for name, (_, digest) in files.items() if len(digest) == 64]
        saved, = (vault / "models").glob("*/*/files/" + weight)
        verify_files(saved.parent, files)
    print("SmolVLM paired native save and separate offline checks passed")


if __name__ == "__main__":
    if not __debug__ or sys.argv[1:] not in (["--public-metadata"], ["--save-smolvlm"]):
        raise SystemExit("Requires --public-metadata or --save-smolvlm and assertions")
    if os.environ.get("RELIQUARY_OFFLINE") == "1":
        raise SystemExit("Public metadata checks require offline mode off")
    with tempfile.TemporaryDirectory() as tmp:
        trial = save_smolvlm if sys.argv[1] == "--save-smolvlm" else exercise
        trial(Path(tmp).resolve())
