"""Opt-in trial of two fresh chats with one pinned SmolLM2 import on Apple silicon."""
import json
from pathlib import Path
import subprocess
import sys
import tempfile

from contracts.live_ollama import fingerprint, import_copy, isolated_server, own, verify
from contracts.switch_gallery import SwitchingGallery
from gallery_host import compile_host
from live_pair import FILE, PIN, second


def exercise(root, model, *, filename=FILE, pin=PIN):
    if not __debug__:
        raise RuntimeError("Run without Python optimization")
    vault = root / "vault"
    source, = vault.glob("models/*/*/files/" + filename)
    before = source.stat()
    assert fingerprint(source) == pin
    compile_host(root, {})
    with tempfile.TemporaryDirectory(dir=root) as tmp, isolated_server(Path(tmp) / "ollama") as (models, server):
        item = import_copy(root, vault, models, model, source, server, by_id=True)
        gallery = SwitchingGallery(root, vault, models, server, own)

        def snapshot():
            return {path: (s.st_ino, s.st_size, s.st_mode, s.st_mtime_ns)
                    for base in (gallery.state, vault, models) for path in base.rglob("*")
                    for s in [path.lstat()]}

        stored = snapshot()
        check = subprocess.run(["target/debug/rlq", "--json", "--vault", vault, "add", models,
                                "--discover", "--source", "ollama", "--for-model", model],
                               env=dict(HOME=str(root), RELIQUARY_HOME=str(gallery.state), RELIQUARY_OFFLINE="1"),
                               stdin=subprocess.DEVNULL, capture_output=True, check=True, timeout=60)
        assert json.loads(check.stdout)["data"] == dict(possible_copies_for=model, partial=False,
            unavailable=[], candidates=[dict(source="ollama", folder=str(models), item=item, verified=False)])
        assert snapshot() == stored
        print("Offline CLI suggestion identified the exact imported manifest without changing files", flush=True)
        assert gallery._inventory("/api/ps") == []
        own(server)
        subprocess.run([root / "preview", root, "--ollama-public", models, model],
                       env=dict(HOME=str(root), RELIQUARY_HOME=str(gallery.state)),
                       stdin=subprocess.DEVNULL, check=True, timeout=420)
        assert gallery._inventory("/api/ps") == [] and snapshot() == stored
    assert source.stat() == before and fingerprint(source) == pin
    assert not list((root / "state").glob("session-*"))
    print("Model answered in two separate native chats and unloaded without history")


if __name__ == "__main__":
    if not __debug__ or sys.argv[1:] != ["--download-and-run"]:
        raise SystemExit("Requires --download-and-run and enabled assertions")
    verify()
    with tempfile.TemporaryDirectory(dir="/private/tmp") as folder:
        root = Path(folder)
        subprocess.run(["target/debug/rlq", "--json", "--vault", root / "vault", "vault", "create", "--yes"],
                       env=dict(HOME=str(root), RELIQUARY_HOME=str(root / "state")),
                       stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, check=True, timeout=60)
        exercise(root, second(root))
