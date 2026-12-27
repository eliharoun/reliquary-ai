"""Test the private archive build with cargo-dist. Never launch packaged files."""

from pathlib import Path
import hashlib
import io
import json
import sys
import tarfile
import tempfile
import zipfile

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "packaging"))
import native_dist as dist


def reject(fn):
    try:
        fn()
    except (ValueError, FileExistsError):
        return
    raise AssertionError("unsafe archive accepted")


def check(files, target, directory):
    output = directory / dist.archive_name(target)
    dist.assemble(files, target, output)
    if target == dist.WINDOWS:
        with zipfile.ZipFile(output) as z:
            assert sorted(z.namelist()) == sorted(files)
            for entry in z.infolist():
                assert entry.date_time == (1980, 1, 1, 0, 0, 0) and not entry.extra
                assert z.read(entry) == files[entry.filename].read_bytes()
    else:
        with tarfile.open(output) as tar:
            assert sorted(tar.getnames()) == sorted(files)
            for item in tar:
                assert item.isfile() and item.uid == item.gid == item.mtime == 0
                assert not item.uname and not item.gname and not item.pax_headers
                assert item.mode == (0o700 if item.name in dist.BINARIES else 0o600)
                assert tar.extractfile(item).read() == files[item.name].read_bytes()
    pin = dist.digest(output.read_bytes())
    reject(lambda: dist.assemble(files, target, output))
    assert dist.digest(output.read_bytes()) == pin
    print(target, pin)


def exercise(root):
    plan = dist.plan()
    dist.validate(plan, dist.TARGETS)
    first = dist.archive_name(dist.WINDOWS)
    plan["artifacts"][first]["assets"][0]["path"] = "../injected"
    reject(lambda: dist.validate(plan, dist.TARGETS))
    # A file that would match after path normalization is still a wrong member.
    for path in ("../rlq.exe", "sub/../rlq.exe", "RLQ.EXE", "rlq.exe"):
        trial = root / "bad.zip"
        with zipfile.ZipFile(trial, "w") as archive:
            archive.writestr(path, b"modified")
        reject(lambda: dist.contents(trial, dist.WINDOWS, {"rlq.exe": b"expected"}))
    target = dist.TARGETS[0]
    trial = root / "duplicate.tar.gz"
    with tarfile.open(trial, "w:gz") as archive:
        entry = tarfile.TarInfo("reliquary-ai-" + target + "/rlq")
        entry.size = 1
        for _ in range(2):
            archive.addfile(entry, io.BytesIO(b"a"))
    reject(lambda: dist.contents(trial, target, {"rlq": b"a"}))
    for target in dist.TARGETS:
        work = root / target
        work.mkdir()
        programs = dist.programs(target)
        files = {name: work / name for name in (*programs, *dist.DOCUMENTS)}
        for name, path in files.items():
            path.write_bytes(("inert packaging fixture " + name).encode())
        provenance = dict(
            kind="private-rehearsal",
            target=target,
            outputs={name: dist.digest(files[name].read_bytes()) for name in programs},
            inventory_sha256=dist.digest(files["dependencies.json"].read_bytes()),
            source_inventory_sha256=dist.digest(
                files["source-digests.json"].read_bytes()
            ),
        )
        files["provenance.json"].write_text(json.dumps(provenance))
        check(files, target, work)
        out = work / "rejected"
        reject(lambda: dist.assemble(dict(files, extra=files["LICENSE"]), target, out))
        files[programs[0]].write_bytes(b"changed")
        reject(lambda: dist.assemble(files, target, out))
        assert not out.exists()


def existing(root, archive, pin):
    raw = archive.read_bytes()
    if hashlib.sha256(raw).hexdigest() != pin:
        raise ValueError("unverified input")
    with tarfile.open(fileobj=io.BytesIO(raw), mode="r:gz") as tar:
        members = tar.getmembers()
        names = sorted((*dist.BINARIES, *dist.DOCUMENTS))
        if sorted(m.name for m in members) != names or not all(
            m.isfile() for m in members
        ):
            raise ValueError("unexpected contents")
        files = {m.name: root / m.name for m in members}
        for item in members:
            files[item.name].write_bytes(tar.extractfile(item).read())
    check(files, json.loads(files["provenance.json"].read_bytes())["target"], root)


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("tests require assertions")
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp))
        if len(sys.argv) > 1:
            archive, pin = sys.argv[1:]
            existing(Path(tmp), Path(archive), pin)
