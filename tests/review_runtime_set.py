"""Review signed inert release sets. No installation, extraction or execution."""
from io import BytesIO
import json
from pathlib import Path
import subprocess
import tarfile
import tempfile

from engine_add import signed_matrix
from prepare_inventory import snapshot, unique
from runtime_inventory import OTHER, sha

TOOL = Path("target/debug/examples/review_runtime_set").absolute()
MAC = "macos-arm64-metal"
STANDARD = {MAC, "windows-x64-cpu", "windows-x64-vulkan", "linux-x64-cpu", "linux-x64-vulkan"}


def evidence(path):
    manifest = path.read_bytes()
    record = json.loads(manifest)
    payload = (path.parent / record["asset"]).read_bytes()
    proof = dict(manifest_sha256=sha(manifest), asset_sha256=sha(payload),
                 asset_bytes=len(payload), publisher_digest="publisher_sha256" in record)
    if "target" in record:
        files = record["files"]
        programs = {item["role"]: item["sha256"] for item in files}
        proof.update(target=record["target"], minimum_os=record["minimum_os"],
                     server_sha256=programs.get("server"), quantizer_sha256=programs.get("quantizer"),
                     library_count=sum(item["role"] == "library" for item in files))
    return proof


def add_quantizer(manifest, sign):
    record = json.loads(manifest.read_bytes())
    asset = manifest.parent / record["asset"]
    buffer = BytesIO()
    blob = b"inert tool fixture"
    with tarfile.open(asset, "r:gz") as old, \
         tarfile.open(fileobj=buffer, mode="w:gz", format=tarfile.USTAR_FORMAT) as new:
        for item in old:
            new.addfile(item, old.extractfile(item))
        extra = tarfile.TarInfo("bin/llama-quantize")
        extra.mode = 0o755
        extra.size = len(blob)
        new.addfile(extra, BytesIO(blob))
    payload = buffer.getvalue()
    asset.write_bytes(payload)
    record.update(asset_bytes=len(payload), asset_sha256=sha(payload), publisher_sha256=sha(payload))
    record["files"].append(dict(path=extra.name, size=len(blob), role="quantizer", sha256=sha(blob)))
    sign(manifest, record)


def trial(root):
    source, public, key, sign = signed_matrix(root)
    signer = sha(key.public_key().public_bytes_raw())
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root / "unused"), RELIQUARY_OFFLINE="1")
    query = dict(release="v1.2.3", commit="a" * 40, verify_key=public, selection="extended")
    targets = {path.name for path in source.iterdir() if path.is_dir()}
    assert len(targets) == 17 and STANDARD < targets

    def invoke(request=query, *, directory=source, expected=None):
        before = snapshot(root)
        result = subprocess.run(
            [TOOL, directory], input=request if isinstance(request, bytes) else json.dumps(request).encode(),
            cwd=root, env=env, capture_output=True, timeout=30,
        )
        assert snapshot(root) == before
        assert not result.stderr
        if expected is None:
            assert result.returncode == 2 and not result.stdout
            return
        assert result.returncode == 0, request["selection"]
        report = json.loads(result.stdout, object_pairs_hook=unique)
        rows = report.pop("targets")
        assert len(rows) == len(expected)
        assert {row["target"]: row for row in rows} == {
            name: evidence(source / name / "engine.json") for name in expected
        }
        assert report == dict(release=query["release"], commit=query["commit"], signer_sha256=signer,
                              execution=False, source=evidence(source / "source.json"))
        assert report["execution"] is False

    invoke(expected=targets)
    invoke(dict(query, selection="standard"), expected=STANDARD)
    for name in sorted(targets):
        selection = dict(query, selection=name)
        if name.endswith("-cudart"):
            invoke(selection)
        else:
            invoke(selection, expected={name, name + "rt"} if name.endswith("-cuda") else {name})

    for patch in (dict(verify_key=OTHER), dict(commit="b" * 40), dict(release="v1.2.4"),
                  dict(selection="../" + MAC), dict(selection="all"), dict(unexpected="secret")):
        invoke(dict(query, **patch))
    invoke(b'{"selection":"extended",' + json.dumps(query).encode()[1:])
    invoke(list(query.values()))
    invoke(b" " * 4096 + json.dumps(query).encode())
    invoke(directory=source.name)
    alias = root / "link"
    alias.symlink_to(source, target_is_directory=True)
    invoke(directory=alias)
    alias.unlink()

    cuda = dict(query, selection="linux-arm64-cuda")
    companion = source / "linux-arm64-cudart"
    companion.rename(alias)
    invoke(cuda)
    invoke(dict(query, selection="standard"), expected=STANDARD)
    companion.symlink_to(alias, target_is_directory=True)
    invoke(cuda)
    companion.unlink()
    alias.rename(companion)

    for manifest in (source / "source.json", companion / "engine.json", source / MAC / "engine.json"):
        record = json.loads(manifest.read_bytes())
        sign(manifest, dict(record, commit="b" * 40))
        invoke()
        sign(manifest, record)
        for path in (manifest, manifest.with_suffix(".json.sig"), manifest.parent / record["asset"]):
            original = path.read_bytes()
            path.write_bytes(original[:-1] + bytes([original[-1] ^ 1]))
            invoke()
            path.write_bytes(original)
            path.rename(alias)
            invoke()
            path.symlink_to(alias)
            invoke()
            path.unlink()
            path.hardlink_to(alias)
            invoke()
            path.unlink()
            alias.rename(path)

    # Independently valid signatures cannot excuse an incorrect payload digest.
    mac = source / MAC / "engine.json"
    original = json.loads(mac.read_bytes())
    altered = json.loads(mac.read_bytes())
    altered["files"][0]["sha256"] = "f" * 64
    sign(mac, altered)
    invoke()
    sign(mac, original)
    add_quantizer(mac, sign)
    invoke(dict(query, selection=MAC), expected={MAC})
    invoke(expected=targets)


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Runtime review tests require assertions")
    with tempfile.TemporaryDirectory() as tmp:
        trial(Path(tmp).resolve())
    print("Verified read-only runtime set selection, pins, signed files and inert tool hashes")
