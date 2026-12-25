"""F36. Isolated interactive plain-mode tests, with an actual PTY."""
import os
from pathlib import Path
import pty
import select
import subprocess
import tempfile
import time


def run(root, binary, selection, expected, response):
    master, slave = pty.openpty()
    env = dict(RELIQUARY_HOME=str(root/"private"), RELIQUARY_VAULT=str(root/"vault"),
               RELIQUARY_OFFLINE="1", HOME=str(root), NO_COLOR="1", TERM="dumb")
    with subprocess.Popen([binary, "--plain"], env=env, stdin=slave, stdout=slave,
                          stderr=slave, close_fds=True) as child:
        try:
            data = bytearray()
            end = time.monotonic()+10
            sent = False
            while time.monotonic() < end:
                if select.select([master], [], [], .1)[0]:
                    data.extend(os.read(master, 4096))
                    if not sent and b"Choose an action" in data:
                        os.write(master, selection+b"\n")
                        sent = True
                elif child.poll() is not None:
                    break
            assert child.poll() == expected, bytes(data)
            assert response in data and b"\x1b" not in data
            assert not (root/"private").exists()
        finally:
            if child.poll() is None:
                child.kill()
            os.close(master)
            os.close(slave)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as d:
        for name in ("rlq", "reliquary"):
            binary = Path("target/debug")/name
            run(Path(d).resolve(), binary, b"9", 130, b"Cancelled")
            run(Path(d).resolve(), binary, b"6", 0, b"--dry-run")
            run(Path(d).resolve(), binary, b"8", 0, b"No candidates")
    print("Both aliases passed plain terminal help, discovery and cancellation")
