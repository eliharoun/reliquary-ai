"""Exercise Finder selection and single-chat deletion in an offline Mac fixture."""
from hashlib import sha256
from pathlib import Path
import subprocess
import tempfile

from gallery_finish import cli, environment
from gallery_host import compile_host


def exercise(root):
    cli(root, "vault", "create", "--yes")
    history = root / "local/chat-history"
    history.mkdir(mode=0o700)

    def chat(suffix):
        path = history / f"chat-019246fc-8dd0-7a40-8c0e-b878580cd08{suffix}.json"
        data = b'{"version":1,"turns":[["private-question-' + suffix.encode() + b'","private-answer"]]}'
        path.write_bytes(data)
        path.chmod(0o600)
        return path

    selected, sibling = chat("0"), chat("1")
    partial = history / "chat-019246fc-8dd0-7a40-8c0e-b878580cd079.partial"
    partial.write_bytes(b"private-interrupted")
    partial.chmod(0o600)
    digest = sha256(selected.read_bytes()).hexdigest()

    def snapshot(path):
        meta = path.lstat()
        return meta.st_ino, meta.st_mode, meta.st_mtime_ns, meta.st_ctime_ns, path.read_bytes()

    before = snapshot(sibling)
    interrupted = snapshot(partial)
    profile = root / "local/drives.json"
    registered = snapshot(profile)
    compile_host(root, {})
    result = subprocess.run([root / "preview", root, "--saved-chats", digest],
                            env=environment(root), stdin=subprocess.DEVNULL,
                            capture_output=True, timeout=90)
    for private in (b"private-question", b"private-answer", b"private-interrupted"):
        assert private not in result.stdout + result.stderr
    assert result.returncode == 0, result.returncode
    assert b"Native saved chat removal passed" in result.stdout
    assert set(history.iterdir()) == {sibling, partial}
    assert snapshot(sibling) == before and snapshot(partial) == interrupted
    assert snapshot(profile) == registered
    print("Offline Finder selection, single-chat removal and sibling preservation passed")


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Assertions required")
    with tempfile.TemporaryDirectory(prefix="saved-chats-test-") as tmp:
        exercise(Path(tmp).resolve())
