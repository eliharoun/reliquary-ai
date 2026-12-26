"""Private release rehearsal archive privacy controls."""
from contextlib import contextmanager
import gzip
import os
from pathlib import Path
import tarfile
import tempfile

ROOT = Path.cwd()


def public_header(item):
    if not (item.isfile() or item.isdir()):
        raise ValueError(item.name)
    item.uid = item.gid = item.mtime = 0
    item.uname = item.gname = ""
    item.mode = 0o700 if item.isdir() or item.mode & 0o111 else 0o600
    item.pax_headers = {}
    return item


@contextmanager
def private_archive(path):
    with path.open("xb") as raw, gzip.GzipFile(filename="", fileobj=raw, mode="wb", mtime=0) as stream:
        with tarfile.open(fileobj=stream, mode="w") as archive:
            yield archive


def check_header(item):
    assert item.uid == item.gid == item.mtime == 0 and not item.uname and not item.gname
    assert item.mode in (0o600, 0o700)
    assert set(item.pax_headers) <= {"path"}


def check_bytes(data):
    for host_path in (ROOT, Path.home(), Path(tempfile.gettempdir()).resolve()):
        if host_path != Path(host_path.anchor) and host_path not in (Path("/tmp"),Path("/private/tmp")):
            assert os.fsencode(host_path) + b"/" not in data, "embedded local path"


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        for mode, expect in [(0o644, 0o600), (0o755, 0o700)]:
            source = root / "sample"
            source.write_bytes(b"test fixture")
            source.chmod(mode)
            outputs = []
            for stamp in (1000000, 2000000):
                os.utime(source, (stamp, stamp))
                dest = root / f"{mode}-{stamp}.tar.gz"
                with private_archive(dest) as archive:
                    archive.add(source, arcname="sample", filter=public_header)
                outputs.append(dest.read_bytes())
                with tarfile.open(dest) as archive:
                    item, = archive
                    check_header(item)
                    assert item.mode == expect
                    check_bytes(archive.extractfile(item).read())
            assert outputs[0] == outputs[1]
        link = tarfile.TarInfo("unexpected")
        link.type = tarfile.SYMTYPE
        try:
            public_header(link)
        except ValueError:
            pass
        else:
            raise AssertionError("accepted link")
        try:
            check_bytes(os.fsencode(ROOT / "private-file"))
        except AssertionError:
            pass
        else:
            raise AssertionError("accepted local path")
    print("Portable tar headers, permissions, link refusal and path redaction checks passed")
