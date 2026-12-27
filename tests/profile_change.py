"""Change a disposable host ID after an approved command takes the vault lock."""
import json
from pathlib import Path
import subprocess
import time


def change_host(env, source, destination, *args, binary="target/debug/rlq"):
    lock = destination/".reliquary/lock"
    def marker():
        try:
            return lock.read_bytes()
        except FileNotFoundError:
            return b""
    previous = marker()
    host = Path(env["RELIQUARY_HOME"])/"host.id"
    saved = host.read_bytes()
    command = [binary, "--json", "--vault", source, *args, "--yes"]
    with subprocess.Popen(command, env=env, stdin=subprocess.DEVNULL,
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE) as proc:
        try:
            deadline = time.monotonic() + 45
            while marker() in (b"", previous) and proc.poll() is None and time.monotonic() < deadline:
                time.sleep(.001)
            assert proc.poll() is None and marker() not in (b"", previous), args
            host.write_text("018f7c60-2222-7777-9999-111111111111")
            output, _ = proc.communicate(timeout=45)
            assert proc.returncode != 0 and not json.loads(output)["ok"], args
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait()
            host.write_bytes(saved)
