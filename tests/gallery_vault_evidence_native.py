"""Native read-only recovery checks with mixed vault and sealed-folder donors."""
from pathlib import Path
import shutil
import subprocess
import tempfile

from gallery_host import compile_host
from gallery_vault_evidence import environment, fixture


def exercise(root):
    sources = root / "sources"
    sources.mkdir(mode=0o700)
    vault, backup, proof, model, digest = fixture(sources)
    primary, = (vault / "models/sample").iterdir()
    copy, = (backup / "models/sample").iterdir()
    sealed = shutil.copytree(primary, sources / "sealed")

    # Each donor alone leaves three unavailable blocks. Both together
    # leave exactly two, which can be reconstructed from parity in memory.
    for folder, blocks in ((primary, (0, 1, 2, 3)), (copy, (1, 2, 3, 4)), (sealed, (0, 2, 3, 4))):
        weights = folder / "files/weights"
        data = bytearray(weights.read_bytes())
        assert len(data) == 8 * 65536
        for index in blocks:
            data[index * 65536] ^= 1
        weights.write_bytes(data)

    def snapshot():
        records = {}
        for path in [sources, *sources.rglob("*")]:
            stat = path.lstat()
            records[path] = (stat.st_ino, stat.st_mode, stat.st_mtime_ns,
                             path.read_bytes() if path.is_file() else None)
        return records

    compile_host(root, {})
    before = snapshot()
    subprocess.run([root / "preview", root, "--vault-evidence", digest, model,
                    proof, vault, backup, sealed], env=environment(root, "unused"),
                   stdin=subprocess.DEVNULL, check=True, timeout=90)
    assert not (root / "unused").exists() and snapshot() == before


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Assertions required")
    with tempfile.TemporaryDirectory(prefix="vault-evidence-native-") as tmp:
        exercise(Path(tmp).resolve())
