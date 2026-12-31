"""Opt-in trial of two fresh chats with one pinned SmolLM2 import on Apple silicon."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

from contracts.live_ollama import fingerprint, import_copy, isolated_server, own, verify
from contracts.switch_gallery import SwitchingGallery
from gallery_host import compile_host
from live_pair import FILE, PIN, second
from live_qwen import import_in_window


def exercise(root, model, *, filename=FILE, pin=PIN, native_import=None):
    if not __debug__:
        raise RuntimeError("Run without Python optimization")
    vault = root / "vault"
    source, = vault.glob("models/*/*/files/" + filename)
    before = source.stat()
    assert fingerprint(source) == pin
    compile_host(root, {})
    with tempfile.TemporaryDirectory(dir=root) as tmp, isolated_server(Path(tmp) / "ollama") as (models, server):
        if native_import:
            item = import_in_window(root, vault, models, model, source, server, trial=native_import, pin=pin)
        else:
            item = import_copy(root, vault, models, model, source, server, by_id=True)
        gallery = SwitchingGallery(root, vault, models, server, own)

        def snapshot():
            return {path: (s.st_ino, s.st_size, s.st_mode, s.st_mtime_ns)
                    for base in (gallery.state, vault, models) for path in base.rglob("*")
                    for s in [path.lstat()]}

        estimate_id = None
        if native_import == "qwen35" and os.environ.get("RLQ_GALLERY_CACHED_ASK") == "1":
            from gallery_cached_ask import create_pending
            estimate_id = create_pending(root / "estimate-fixture", gallery.state, vault)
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
        if native_import == "qwen35":
            from contracts.qwen_gallery import exercise as qwen_surfaces
            qwen_surfaces(root, vault, models, model, item, server, own, inventory=True, estimate_id=estimate_id)
        else:
            subprocess.run([root / "preview", root, "--ollama-public", models, model],
                           env=dict(HOME=str(root), RELIQUARY_HOME=str(gallery.state)),
                           stdin=subprocess.DEVNULL, check=True, timeout=420)
        assert gallery._inventory("/api/ps") == [] and snapshot() == stored
    assert source.stat() == before and fingerprint(source) == pin
    assert not list((root / "state").glob("session-*"))
    print("Model answered in two separate native chats and unloaded without history")


if __name__ == "__main__":
    if not __debug__ or sys.argv[1:] not in (["--download-and-run"], ["--save-and-chat"]):
        raise SystemExit("Requires --download-and-run or --save-and-chat and enabled assertions")
    verify()
    with tempfile.TemporaryDirectory(dir="/private/tmp") as folder:
        root = Path(folder)
        if sys.argv[1:] == ["--save-and-chat"]:
            if os.environ.get("RELIQUARY_OFFLINE") == "1":
                raise SystemExit("Online review requires offline mode off.")
            import live_pair
            import live_starters
            live_starters.prepare(root)
            model = live_starters.starter(root, live_pair, 144821399, True)
            exercise(root, model, native_import="smollm")
        else:
            subprocess.run(["target/debug/rlq", "--json", "--vault", root / "vault", "vault", "create", "--yes"],
                           env=dict(HOME=str(root), RELIQUARY_HOME=str(root / "state")),
                           stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, check=True, timeout=60)
            exercise(root, second(root))
