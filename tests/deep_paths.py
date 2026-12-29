"""Exercise the payload depth boundary in a disposable offline profile."""
import json
import os
from pathlib import Path
import resource
import subprocess
import tempfile

BIN = Path("target/debug/rlq").resolve()


def limit_descriptors():
    soft, hard = resource.getrlimit(resource.RLIMIT_NOFILE)
    maximum = min(256, soft) if soft != resource.RLIM_INFINITY else 256
    resource.setrlimit(resource.RLIMIT_NOFILE, (maximum, hard))


def trial(root):
    vault = root / "vault"
    source = root / "input"
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root / "state"), RELIQUARY_OFFLINE="1")

    def cli(*args):
        result = subprocess.run([BIN, "--json", "--vault", vault, *args], env=env,
                                preexec_fn=limit_descriptors, capture_output=True, timeout=45)
        assert result.returncode == 0, (args[0], result.returncode, result.stdout[:250])
        return json.loads(result.stdout)["data"]

    drive_id = cli("vault", "create", "--yes")["vault_id"]
    name = Path(*(["d"] * 63), "payload.bin")
    original = source / name
    original.parent.mkdir(parents=True, mode=0o700)
    original.write_bytes(b"fixture only")
    plan = cli("save", source, "--dry-run")
    assert plan["copy_bytes"] >= original.stat().st_size
    model = cli("save", source, "--yes")["model_id"]
    folder, = (vault / "models/input").iterdir()
    assert (folder / "files" / name).read_bytes() == original.read_bytes()
    assert cli("check", model, "--no-repair")["intact"]
    def round_trip():
        cli("vault", "trash", drive_id, "--yes")
        assert not vault.exists()
        cli("vault", "restore", drive_id, "--yes")
        assert vault.exists()

    round_trip()
    assert (folder / "files" / name).read_bytes() == original.read_bytes()
    cli("remove", model, "--yes")
    round_trip()
    assert not folder.exists() and original.read_bytes() == b"fixture only"
    cli("undo", "--yes")
    assert (folder / "files" / name).read_bytes() == b"fixture only"
    assert cli("check", model, "--no-repair")["intact"]
    cli("remove", model, "--now", "--yes", "--permanently")
    assert not folder.exists() and original.read_bytes() == b"fixture only"
    assert cli("trash", "list")["interrupted_deletions"] == []

    cli("save", source, "--yes")
    cli("vault", "trash", drive_id, "--yes")
    plan = cli("vault", "purge", drive_id, "--dry-run")
    assert any(p.endswith("/files/" + name.as_posix()) for p in plan["vault_contents"])
    trash = Path(plan["destination"])
    assert trash.is_dir()
    cli("vault", "purge", drive_id, "--yes", "--permanently", "--confirm-id", drive_id)
    assert not vault.exists() and not trash.exists()
    assert original.read_bytes() == b"fixture only"


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Run with assertions enabled")
    os.umask(0o077)
    with tempfile.TemporaryDirectory() as tmp:
        trial(Path(tmp).resolve())
