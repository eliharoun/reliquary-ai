"""First use through an offline plain terminal with a disposable catalogue."""
import json
import os
from pathlib import Path
import pty
import select
import subprocess
import tempfile
import time


def exercise(binary, responses, code, created, switch=False):
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp).resolve()
        vault = root / "Travel"
        home = root / "settings"
        sample = root / "sample"
        sample.mkdir()
        (sample / "data").write_bytes(b"example")
        env = dict(HOME=str(root), RELIQUARY_HOME=str(home), RELIQUARY_OFFLINE="1",
                   NO_COLOR="1", TERM="dumb")
        master, slave = pty.openpty()
        try:
            with subprocess.Popen([binary, "--plain"], env=env, stdin=slave,
                                  stdout=slave, stderr=slave) as child:
                try:
                    output = bytearray()
                    end = time.monotonic() + 15
                    def wait_for(prompt, start=0):
                        while prompt not in output[start:]:
                            assert time.monotonic() < end and child.poll() is None, output
                            if select.select([master], [], [], .2)[0]:
                                output.extend(os.read(master, 8192))
                    wait_for(b"Enter the full physical folder path")
                    assert b"Local storage" in output and b" GB" in output, output
                    assert b"Suggested USB volume" in output or b"No suitable USB volume" in output, output
                    assert b"largest listed volume" not in output
                    assert not vault.exists() and not home.exists()
                    start = 0
                    for prompt, response in responses:
                        wait_for(prompt, start)
                        start = len(output)
                        if prompt == b"Save a model now":
                            assert vault.exists() and home.exists()
                            if switch:
                                vault.rename(root / "original")
                                vault.mkdir()
                        os.write(master, response.replace("VAULT", str(vault)).replace(
                            "SAMPLE", str(sample)).encode() + b"\n")
                    assert child.wait(timeout=10) == code, output
                    if switch:
                        assert not list(vault.iterdir())
                        vault.rmdir()
                        (root / "original").rename(vault)
                    assert b"\x1b" not in output
                finally:
                    if child.poll() is None:
                        child.kill()
        finally:
            os.close(master)
            os.close(slave)
        assert vault.exists() == home.exists() == created
        if created:
            result = subprocess.run([binary, "--json", "list"], env=env,
                                    capture_output=True, check=True)
            assert json.loads(result.stdout)["data"]["models"] == []


for name in ("rlq", "reliquary"):
    executable = Path("target/debug") / name
    path = [(b"Enter the full physical folder path", "VAULT")]
    create = path + [(b"Apply this plan", "y")]
    exercise(executable, [(b"Enter the full physical folder path", "")], 130, False)
    exercise(executable, path + [(b"Apply this plan", "n")], 130, False)
    exercise(executable, create + [(b"Save a model now", "1")], 0, True)
    exercise(executable, create + [(b"Save a model now", "2"),
                                   (b"Enter the full physical folder path", "SAMPLE"),
                                   (b"Apply this plan", "n")], 130, True)
    exercise(executable, create + [(b"Save a model now", "2"),
                                   (b"Enter the full physical folder path", "SAMPLE")], 6, True, True)
print("First use, cancellation, separate import refusal and both aliases passed")
