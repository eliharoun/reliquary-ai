"""Private release rehearsal archive privacy controls."""
from contextlib import contextmanager
import gzip
import os
from pathlib import Path
import tarfile
import tempfile

ROOT = Path.cwd()


@contextmanager
def rehearsal_workspace(parent):
    """Keep build files private and retain results only after all checks finish."""
    if parent.is_symlink() or not parent.is_dir():
        raise ValueError(parent)
    with tempfile.TemporaryDirectory(prefix=".building-",dir=parent) as tmp:
        scratch = Path(tmp)
        evidence = scratch/"evidence"
        evidence.mkdir(mode=0o700)
        yield scratch, evidence
        if evidence.is_symlink() or not evidence.is_dir():
            raise ValueError(evidence)
        destination = Path(tempfile.mkdtemp(prefix="rehearsal-",dir=parent))/"verified"
        evidence.rename(destination)
        print("Private rehearsal output",destination.relative_to(parent),flush=True)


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
        for fail in (True, False):
            try:
                with rehearsal_workspace(root) as (scratch, evidence):
                    (scratch/"build").mkdir()
                    (scratch/"build"/"temporary").write_bytes(b"intermediate")
                    (evidence/"fixture").write_bytes(b"retained")
                    if fail:
                        raise InterruptedError
            except InterruptedError:
                assert fail
            assert not scratch.exists()
            if fail:
                assert not list(root.iterdir())
            else:
                saved, = root.glob("rehearsal-*/verified")
                assert (saved/"fixture").read_bytes()==b"retained"
                assert not (saved/"build").exists()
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
