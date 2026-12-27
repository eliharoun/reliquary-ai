"""Change a disposable host ID after an approved command takes the vault lock."""
import json
from pathlib import Path
import subprocess
import time


def change_host(env, source, destination, *args):
    lock = destination/".reliquary/lock"
    previous = lock.read_bytes()
    host = Path(env["RELIQUARY_HOME"])/"host.id"
    saved = host.read_bytes()
    command = ["target/debug/rlq", "--json", "--vault", source, *args, "--yes"]
    with subprocess.Popen(command, env=env, stdin=subprocess.DEVNULL,
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE) as proc:
        try:
            deadline = time.monotonic() + 45
            while lock.read_bytes() == previous and proc.poll() is None and time.monotonic() < deadline:
                time.sleep(.001)
            assert proc.poll() is None and lock.read_bytes() != previous, args
            host.write_text("018f7c60-2222-7777-9999-111111111111")
            output, _ = proc.communicate(timeout=45)
            assert proc.returncode != 0 and not json.loads(output)["ok"], args
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait()
            host.write_bytes(saved)
