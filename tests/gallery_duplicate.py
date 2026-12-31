"""Readiness and damage checks for two copies in an isolated offline Mac gallery."""
from pathlib import Path
import subprocess
import tempfile

from gallery_finish import cli, environment
from gallery_host import compile_host
from local_chat import weights
from runtime_inventory import KEY


def exercise(root):
    cli(root, "vault", "create", "--yes")
    source = root / "sample"
    source.mkdir()
    data = weights()
    (source / "weights.gguf").write_bytes(data)
    # Different purposes allow two copies of exactly the same inert GGUF.
    changed = cli(root, "add", source, "--yes")["model_id"]
    recent = cli(root, "add", source, "--source", "folder-chat", "--yes")["model_id"]
    originals = cli(root, "list")["models"]
    assert len(originals) == 2 and changed != recent
    assert len({m["content_id"] for m in originals}) == 1
    files = {m["id"]: root / "vault/models" / m["location"] / "files/weights.gguf"
             for m in originals}
    assert not files[changed].samefile(files[recent])

    def snapshot():
        return {p: (p.lstat().st_ino, p.lstat().st_mtime_ns, p.read_bytes() if p.is_file() else None)
                for folder in ("vault", "local", "sample") for p in (root / folder).rglob("*")}

    compile_host(root, {})
    # Both are intact when the preservation-only copy requests a chat check.
    before = snapshot()
    subprocess.run([root / "preview", root, "--archive-copy", changed, recent, KEY],
                   env=environment(root), stdin=subprocess.DEVNULL, check=True, timeout=90)
    assert snapshot() == before

    files[changed].write_bytes(data[:-1])
    assert files[recent].read_bytes() == data
    group, = cli(root, "list")["protection"]
    assert [(m["model_id"], m["status"]) for m in group["current_models"]] == [
        (changed, "changed"), (recent, "recent")]
    before = snapshot()
    subprocess.run([root / "preview", root, "--duplicate-copy", changed, recent],
                   env=environment(root), stdin=subprocess.DEVNULL, check=True, timeout=90)
    assert snapshot() == before


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Assertions required")
    with tempfile.TemporaryDirectory(prefix="duplicate-copy-test-") as tmp:
        exercise(Path(tmp).resolve())
