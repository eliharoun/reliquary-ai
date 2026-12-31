"""Real offline memory estimate and shorter-context handoff in a disposable Mac gallery."""
from pathlib import Path
import subprocess
import tempfile

from gallery_finish import cli, environment
from gallery_host import compile_host
from provider_review import gguf


def exercise(root):
    cli(root, "vault", "create", "--yes")
    source = root / "sample"
    source.mkdir()
    # Only inert header metadata grows the estimate. The file stays tiny.
    ram = int(subprocess.check_output(["/usr/sbin/sysctl", "-n", "hw.memsize"]))
    layers = ram // (32 << 20) + 1
    (source / "model.gguf").write_bytes(gguf(layers=layers, limit=8192))
    model = cli(root, "add", source, "--source", "folder-chat", "--yes")["model_id"]
    compile_host(root, {})

    def snapshot():
        return {p: (p.lstat().st_ino, p.lstat().st_mtime_ns)
                for name in ("vault", "local", "sample") for p in (root / name).rglob("*")}

    before = snapshot()
    for engine in ("ollama", "lmstudio"):
        subprocess.run([root / "preview", root, "--short-context", model, engine],
                       env=environment(root), stdin=subprocess.DEVNULL, timeout=90, check=True)
        assert snapshot() == before


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Assertions required")
    with tempfile.TemporaryDirectory(prefix="short-context-test-") as tmp:
        exercise(Path(tmp).resolve())
