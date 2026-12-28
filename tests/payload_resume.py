"""Opt-in Unix process-death trial for local saves and managed copies."""
from hashlib import sha256
import json
from pathlib import Path
import signal
import subprocess
import tempfile
import time


def exercise(root):
    first, second, source = (root / name for name in ("first", "second", "input"))
    third = root/"restored"
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root/"profile"), RELIQUARY_OFFLINE="1")
    source.mkdir()
    file = source/"weights.part"
    digest = sha256()
    with file.open("xb") as stream:
        for i in range(64):
            chunk = bytes([i + 1]) * (1 << 20)
            stream.write(chunk)
            digest.update(chunk)
    size = file.stat().st_size

    def command(alias, vault, *args):
        return [Path("target/debug")/alias, "--json", "--vault", vault, *args]

    def run(cmd):
        proc = subprocess.run(cmd, capture_output=True, env=env, timeout=180,
                              stdin=subprocess.DEVNULL)
        assert proc.returncode == 0, (proc.returncode, proc.stdout[:400], proc.stderr[:400])
        return json.loads(proc.stdout)["data"]

    for vault in (first, second, third):
        run(command("rlq", vault, "vault", "create", "--yes"))

    for destination, args in [
        (first, ["save", source]),
        (second, ["copy", second, "--model", "input"]),
        (third, ["check", "input", "--from", second, "--restore-to", third]),
    ]:
        if destination == third:
            # 1,024 data blocks, 52 recovery blocks. Require a donor.
            damaged, = (first/"models").rglob("weights.part")
            with damaged.open("r+b") as stream:
                stream.write(bytes(54 * 65536))
            prior = sha256(damaged.read_bytes()).digest()
        stage = destination/".reliquary/staging"
        initial = run(command("rlq", first, *args, "--dry-run"))
        with subprocess.Popen(command("rlq", first, *args, "--yes"), env=env,
                              stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                              stderr=subprocess.PIPE) as proc:
            try:
                deadline = time.monotonic() + 120
                while proc.poll() is None and time.monotonic() < deadline:
                    partial = next(stage.glob("*/files/weights.part"), None)
                    if partial and 0 < partial.stat().st_size < size:
                        proc.kill()
                        break
                    time.sleep(.001)
                assert proc.wait(timeout=5) == -signal.SIGKILL
            finally:
                if proc.poll() is None:
                    proc.kill()
                    proc.wait()
        content = sha256(partial.read_bytes()).digest()
        stamp = partial.stat()
        assert 0 < stamp.st_size < size
        assert not list((destination/"models").rglob("model.json"))
        jobs = run(command("rlq", destination, "list"))["unfinished"]
        assert jobs == run(command("reliquary", destination, "list"))["unfinished"]
        assert any(job["operation_id"] == partial.parent.parent.name for job in jobs)
        retry = run(command("rlq", first, *args, "--dry-run"))
        assert retry["peak_bytes"] < initial["peak_bytes"], (retry["peak_bytes"], initial["peak_bytes"])
        gaps = 54 * 65536 if destination == third else 0
        assert retry["copy_bytes"] == size - stamp.st_size + gaps, retry["copy_bytes"]
        if destination == first:
            assert retry["peak_bytes"] >= initial["peak_bytes"] - stamp.st_size
        if destination == second:
            batch = run(command("rlq", first, "copy", second, "--dry-run"))
            assert batch["copy_bytes"] == retry["copy_bytes"]
            assert batch["peak_bytes"] == retry["peak_bytes"]
            planning = ["save", "--plan", "3GB", "--for", "coding"]
            named = run(command("rlq", first, *planning, "--to", second))
            fresh = run(command("rlq", first, *planning))
            assert named["copies"][0]["peak_bytes"] == retry["peak_bytes"]
            assert fresh["copies"][0]["peak_bytes"] >= initial["peak_bytes"]
        # Verification reads may update access time. Require exact file
        # identity, permissions, nanosecond change times and content.
        observed = partial.stat()
        assert observed.st_atime_ns >= stamp.st_atime_ns
        for attr in ("st_dev", "st_ino", "st_size", "st_mode", "st_nlink", "st_uid",
                     "st_gid", "st_ctime_ns", "st_mtime_ns"):
            assert getattr(observed, attr) == getattr(stamp, attr), attr
        assert sha256(partial.read_bytes()).digest() == content
        plan = root/"approval"
        plan.write_text(json.dumps(retry))
        held = root/("held-" + destination.name)
        partial.rename(held)
        partial.write_bytes(held.read_bytes())
        partial.chmod(0o600)
        stale = subprocess.run(command("rlq", first, "--apply-plan", plan, "--yes", *args),
                               capture_output=True, env=env, timeout=180, stdin=subprocess.DEVNULL)
        assert stale.returncode == 4 and not json.loads(stale.stdout)["ok"]
        assert partial.read_bytes() == held.read_bytes()
        assert not list((destination/"models").rglob("model.json"))
        partial.unlink()
        held.rename(partial)
        if destination == third:
            with partial.open("rb") as stream:
                assert stream.read(54 * 65536) == bytes(54 * 65536)
        report = run(command("reliquary", first, *args, "--yes"))
        if destination == third:
            assert report["donor_bytes"] >= 2 * 65536
            assert report["reconstructed_blocks"] == 52
            assert sha256(damaged.read_bytes()).digest() == prior
            donor, = (second/"models").rglob("weights.part")
            assert sha256(donor.read_bytes()).digest() == digest.digest()
        saved, = (destination/"models").rglob("weights.part")
        assert saved.stat().st_ino == stamp.st_ino
        assert saved.stat().st_size == size
        assert sha256(saved.read_bytes()).digest() == digest.digest()
        assert run(command("rlq", destination, "check", "input", "--no-repair"))["intact"]
        assert not run(command("rlq", destination, "list"))["unfinished"]
        print(args[0], "resumed after process death at staged length", stamp.st_size)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve())
