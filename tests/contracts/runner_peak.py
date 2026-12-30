"""Unprivileged, lifetime resident high-water mark for one fresh Mac runner."""
from contextlib import contextmanager
import os
from pathlib import Path
import select
import subprocess
import sys
import tempfile


def build(root):
    binary = root / "runner-peak"
    subprocess.run(["swiftc", "-warnings-as-errors", "tests/RunnerPeak.swift", "-o", binary],
                   check=True, timeout=90)
    return binary


def sample(observer):
    if not select.select([observer.stdout], [], [], 10)[0]:
        raise TimeoutError("Mac task observation timed out")
    line = observer.stdout.readline(96)
    if not line.endswith(b"\n"):
        raise RuntimeError("Missing Mac task observation")
    current, peak, seconds, micros = map(int, line.split())
    if not 0 < current <= peak < 1 << 64:
        raise RuntimeError("Invalid Mac task observation")
    if not 0 < seconds < 1 << 64 or not 0 <= micros < 1_000_000:
        raise RuntimeError("Invalid runner creation time")
    return current, peak, seconds, micros


@contextmanager
def observe(binary, pid):
    if type(pid) is not int or pid <= 1:
        raise ValueError("Expected a live runner")
    with subprocess.Popen([binary, str(pid)], env={}, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, bufsize=0) as observer:
        try:
            initial = sample(observer)

            def finish():
                observer.stdin.write(b"\n")
                observer.stdin.close()
                final = sample(observer)
                if observer.wait(timeout=5) != 0 or observer.stdout.read(1) or final[1] < initial[1] or final[2:] != initial[2:]:
                    raise RuntimeError("Incomplete runner peak observation")
                return final

            yield initial, finish
        finally:
            if observer.poll() is None:
                observer.kill()
                observer.wait(timeout=5)


def exercise():
    if not __debug__ or sys.platform != "darwin":
        raise RuntimeError("Requires macOS with assertions enabled")
    import mmap
    with tempfile.TemporaryDirectory() as tmp:
        binary = build(Path(tmp))
        with observe(binary, os.getpid()) as (before, finish):
            with mmap.mmap(-1, 64 << 20) as pages:
                for offset in range(0, len(pages), mmap.PAGESIZE):
                    pages[offset] = 1
            after = finish()
            assert after[1] >= max(before[0], after[0]) + (60 << 20)
        with subprocess.Popen(["/bin/cat"], stdin=subprocess.PIPE, stdout=subprocess.DEVNULL) as child:
            try:
                with observe(binary, child.pid) as (_, finish):
                    child.stdin.close()
                    assert child.wait(timeout=5) == 0
                    try:
                        finish()
                    except RuntimeError as error:
                        assert str(error) == "Missing Mac task observation"
                    else:
                        raise AssertionError("Accepted an exited runner")
            finally:
                if child.poll() is None:
                    child.kill()
        print("Held Mac task captured a released 64 MiB spike and rejected an exited child")


if __name__ == "__main__":
    exercise()
