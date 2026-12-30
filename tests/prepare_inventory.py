"""Prepare unsigned inventories from disposable copies of inert local archives."""
from hashlib import sha256
from io import BytesIO
import json
import os
from pathlib import Path
import stat
import subprocess
import tarfile
import tempfile
import zipfile

TOOL = Path("target/debug/examples/prepare_inventory").absolute()
FIXTURES = Path("crates/rlq-engine/src/archive/stored")


def snapshot(root):
    def entry(path):
        info = path.lstat()
        contents = None
        if stat.S_ISREG(info.st_mode):
            contents = path.read_bytes()
        elif stat.S_ISLNK(info.st_mode):
            contents = os.readlink(path)
        return (info.st_dev, info.st_ino, info.st_mode, info.st_nlink,
                info.st_mtime_ns, info.st_ctime_ns, contents)

    return {path: entry(path) for path in (root, *root.rglob("*"))}


def unique(pairs):
    obj = dict(pairs)
    assert len(obj) == len(pairs)
    return obj


def with_extra_member(payload, path):
    result = BytesIO()
    if zipfile.is_zipfile(BytesIO(payload)):
        with zipfile.ZipFile(BytesIO(payload)) as old, zipfile.ZipFile(result, "w") as new:
            for info in old.infolist():
                new.writestr(info, old.read(info))
            new.writestr(path, b"secret-sentinel")
    else:
        with tarfile.open(fileobj=BytesIO(payload), mode="r:gz") as old, \
             tarfile.open(fileobj=result, mode="w:gz", format=tarfile.USTAR_FORMAT) as new:
            for info in old:
                new.addfile(info, old.extractfile(info) if info.isfile() else None)
            extra = tarfile.TarInfo(path)
            extra.size = len(b"secret-sentinel")
            new.addfile(extra, BytesIO(b"secret-sentinel"))
    return result.getvalue()


def trial(root, fixture, archive):
    expected = json.loads((FIXTURES / fixture).read_bytes())
    expected["files"].sort(key=lambda item: item["path"])
    metadata = {k: v for k, v in expected.items() if k not in ("files", "version")}
    payload = (FIXTURES / archive).read_bytes()
    assert len(payload) == metadata["asset_bytes"]
    assert sha256(payload).hexdigest() == metadata["asset_sha256"]
    folder = root / "private-inventory-directory"
    folder.mkdir(mode=0o700)
    asset = folder / metadata["asset"]
    asset.write_bytes(payload)
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root / "unused"), RELIQUARY_OFFLINE="1")

    def invoke(record, *, directory=folder, accept=False):
        raw = record if isinstance(record, bytes) else json.dumps(record).encode()
        before = snapshot(root)
        result = subprocess.run([TOOL, directory], input=raw, cwd=root, env=env,
                                capture_output=True, timeout=15)
        assert snapshot(root) == before
        if accept:
            assert result.returncode == 0, (fixture, result.returncode)
            assert result.stdout.startswith(b"{") and result.stdout.endswith(b"}")
            assert json.loads(result.stdout, object_pairs_hook=unique) == expected
            assert result.stderr == sha256(result.stdout).hexdigest().encode() + b"\n"
            return result.stdout
        assert result.returncode == 2 and result.stdout == result.stderr == b"", fixture

    first = invoke(metadata, accept=True)
    assert invoke(metadata, accept=True) == first
    assert invoke(dict(reversed(metadata.items())), accept=True) == first
    invoke(metadata, directory=folder.name)
    alias = root / "shortcut"
    alias.symlink_to(folder, target_is_directory=True)
    invoke(metadata, directory=alias)
    alias.unlink()
    for key in ("release", "commit", "asset", "asset_sha256", "asset_bytes"):
        invoke({k: v for k, v in metadata.items() if k != key})
    if "target" in metadata:
        for key in ("target", "minimum_os"):
            invoke({k: v for k, v in metadata.items() if k != key})
    else:
        invoke(dict(metadata, commit="b" * 40))
    invoke(dict(metadata, asset_bytes=len(payload) + 1))
    invoke(dict(metadata, asset_sha256="0" * 64))
    invoke(dict(metadata, publisher_sha256="0" * 64))
    invoke(dict(metadata, extra="secret-sentinel"))
    raw = json.dumps(metadata).encode()
    for body in (b"", b"secret-sentinel", b"\xff", raw[:-1], raw + raw,
                 b'{"asset_bytes":' + str(len(payload)).encode() + b',' + raw[1:]):
        invoke(body)

    alias.hardlink_to(asset)
    invoke(metadata)
    alias.unlink()
    asset.rename(alias)
    invoke(metadata)
    asset.symlink_to(alias)
    invoke(metadata)
    asset.unlink()
    alias.rename(asset)
    asset.write_bytes(payload[:-1] + bytes([payload[-1] ^ 1]))
    invoke(metadata)
    asset.write_bytes(payload[:-1])
    invoke(metadata)
    # A matching digest for malformed bytes cannot substitute for archive validation.
    for data in (b"secret-sentinel", with_extra_member(payload, "../secret-sentinel")):
        malformed = dict(metadata, asset_bytes=len(data), asset_sha256=sha256(data).hexdigest())
        if "publisher_sha256" in metadata:
            malformed["publisher_sha256"] = malformed["asset_sha256"]
        asset.write_bytes(data)
        invoke(malformed)


def matrix(root):
    """A separate ephemeral signer approves only disposable synthetic fixtures."""
    from base64 import b64encode
    from engine_add import signed_matrix

    source, public, key, _ = signed_matrix(root)
    paths = [source / "source.json", *sorted(source.glob("*/engine.json"))]
    assert len(paths) == 18
    for path in paths:
        expected = json.loads(path.read_bytes())
        expected["files"].sort(key=lambda item: item["path"])
        review = {k: v for k, v in expected.items() if k not in ("files", "version")}
        prepared = subprocess.run([TOOL, path.parent], input=json.dumps(review).encode(),
                                  capture_output=True, timeout=15, check=True)
        raw = prepared.stdout
        assert json.loads(raw, object_pairs_hook=unique) == expected
        assert prepared.stderr == sha256(raw).hexdigest().encode() + b"\n"
        path.write_bytes(raw)
        path.with_suffix(".json.sig").write_bytes(
            b64encode(key.sign(b"Reliquary-ai runtime inventory v1\n" + raw)))
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root / "profile"), RELIQUARY_OFFLINE="1")
    def cli(*args):
        result = subprocess.run(["target/debug/rlq", "--vault", root / "vault", "--json", *args],
                                env=env, capture_output=True, timeout=120, check=True)
        return json.loads(result.stdout)["data"]
    cli("vault", "create", "--yes")
    cli("engines", "add", "v1.2.3", "--from", source, "--verify-key", public, "--all", "--yes")
    item, = cli("engines", "list", "--verify-key", public)["engine_versions"]
    assert not item["verified"] and len(item["inventories"]) == 17
    assert all(i["recovery_verified"] and not i["execution"] for i in item["inventories"])
    print("Independent disposable signatures and offline storage verified for all 17 targets")


if __name__ == "__main__":
    import argparse
    parser = argparse.ArgumentParser()
    parser.add_argument("--matrix", action="store_true")
    options = parser.parse_args()
    if not __debug__:
        raise RuntimeError("Inventory checks require assertions")
    for fixture, archive in (("stage/tar.json", "stage/tar.bin"),
                             ("stage/zip.json", "stage/zip.bin"),
                             ("source/source.json", "source/source.tar.gz")):
        with tempfile.TemporaryDirectory() as tmp:
            trial(Path(tmp).resolve(), fixture, archive)
    print("Unsigned runtime and source inventories matched all three fixtures without writes")
    if options.matrix:
        with tempfile.TemporaryDirectory() as tmp:
            matrix(Path(tmp).resolve())
