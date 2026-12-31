"""Review signed inert release sets. No installation, extraction or execution."""
from io import BytesIO
import json
import platform
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import zipfile
import struct

from engine_add import signed_matrix
from prepare_inventory import snapshot, unique
from runtime_inventory import OTHER, sha

TOOL = Path("target/debug/examples/review_runtime_set").absolute()
MAC = "macos-arm64-metal"
STANDARD = {MAC, "windows-x64-cpu", "windows-x64-vulkan", "linux-x64-cpu", "linux-x64-vulkan"}


def evidence(path, startup=None):
    manifest = path.read_bytes()
    record = json.loads(manifest)
    payload = (path.parent / record["asset"]).read_bytes()
    proof = dict(manifest_sha256=sha(manifest), asset_sha256=sha(payload),
                 asset_bytes=len(payload), publisher_digest="publisher_sha256" in record)
    if "target" in record:
        files = record["files"]
        programs = {item["role"]: item["sha256"] for item in files}
        cpu = startup and record["target"] in ("linux-x64-cpu", "linux-arm64-cpu")
        native = {"x86_64": "linux-x64-cpu", "aarch64": "linux-arm64-cpu"}.get(platform.machine())
        checked = cpu and sys.platform == "linux" and record["target"] == native
        proof.update(linux_server_imports=["libc.so.6"] if cpu else None,
                     native_loader_resolved=True if checked else None,
                     target=record["target"], minimum_os=record["minimum_os"],
                     server_sha256=programs.get("server"), quantizer_sha256=programs.get("quantizer"),
                     library_count=sum(item["role"] == "library" for item in files),
                     static_dependencies="matched" if startup else "unresolved",
                     server_startup_bytes=startup[0] if startup else None,
                     quantizer_startup_bytes=startup[1] if startup else None)
    return proof


def signed_archive(manifest, sign, files, roles):
    record = json.loads(manifest.read_bytes())
    asset = manifest.parent / record["asset"]
    buffer = BytesIO()
    if asset.suffix == ".zip":
        with zipfile.ZipFile(buffer, "w") as archive:
            for name, blob in files.items():
                item = zipfile.ZipInfo(name)
                item.external_attr = 0o100600 << 16
                archive.writestr(item, blob)
    else:
        with tarfile.open(fileobj=buffer, mode="w:gz", format=tarfile.USTAR_FORMAT) as new:
            for name, blob in files.items():
                item = tarfile.TarInfo(name)
                item.mode = 0o755 if roles[name] in ("server", "quantizer", "cli") else 0o644
                item.size = len(blob)
                new.addfile(item, BytesIO(blob))
    payload = buffer.getvalue()
    asset.write_bytes(payload)
    record.update(asset_bytes=len(payload), asset_sha256=sha(payload), publisher_sha256=sha(payload))
    record["files"] = [dict(path=name, size=len(blob), role=roles[name], sha256=sha(blob))
                       for name, blob in files.items()]
    sign(manifest, record)


def inert_pe(machine):
    """PE32+ with one zero-filled section and no import directory."""
    image = bytearray(1024)
    struct.pack_into("<H", image, 0, 0x5a4d)
    struct.pack_into("<I", image, 60, 64)
    struct.pack_into("<IHH12xHH", image, 64, 0x4550, machine, 1, 240, 2)
    optional = 88
    for offset, value in [(0, 0x20b), (16, 4096), (32, 4096), (36, 512),
                          (56, 8192), (60, 512), (70, 0x140), (108, 16)]:
        struct.pack_into("<I", image, optional + offset, value)
    struct.pack_into("<8xIIII12xI", image, optional + 240, 512, 4096, 512, 512, 0x60000020)
    return bytes(image)


def inert_elf(machine, interpreter):
    """Headers and import table only. No instructions, no host toolchain."""
    length = 150000  # Span multiple archive callbacks.
    header = struct.pack("<16sHHIQQQIHHHHHH", b"\x7fELF\x02\x01\x01", 3, machine,
                         1, 512, 64, 0, 0, 64, 56, 4, 0, 0, 0)

    def segment(kind, flags, offset, size, align):
        return struct.pack("<II6Q", kind, flags, offset, offset, 0, size, size, align)

    names = b"\0libc.so.6\0"
    table = b"".join(struct.pack("<QQ", *pair) for pair in
                     [(5, length - len(names)), (10, len(names)), (1, 1), (0, 0)])
    headers = (header + segment(1, 5, 0, length, 4096)
               + segment(3, 4, 288, len(interpreter), 1)
               + segment(2, 4, 320, len(table), 8)
               + segment(0x6474E551, 6, 0, 0, 16))
    assert len(headers) == 288
    return ((headers + interpreter).ljust(320, b"\0") + table).ljust(length - len(names), b"\0") + names


def trial(root):
    source, public, key, sign = signed_matrix(root)
    signer = sha(key.public_key().public_bytes_raw())
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root / "unused"), RELIQUARY_OFFLINE="1")
    query = dict(release="v1.2.3", commit="a" * 40, verify_key=public, selection="extended")
    targets = {path.name for path in source.iterdir() if path.is_dir()}
    assert len(targets) == 17 and STANDARD < targets

    def invoke(request=query, *, directory=source, expected=None, startup=None, sized_target=MAC):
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
            name: evidence(source / name / "engine.json", startup if name == sized_target else None)
            for name in expected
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
    signed_archive(mac, sign, {"llama-server": b"inert", "llama-quantize": b"inert tool fixture",
                               "LICENSE": b"fixture"},
                   {"llama-server": "server", "llama-quantize": "quantizer", "LICENSE": "notice"})
    invoke(dict(query, selection=MAC), expected={MAC})
    invoke(expected=targets)

    for target, machine in [("windows-x64-cpu", 0x8664), ("windows-arm64-cpu", 0xaa64)]:
        manifest = source / target / "engine.json"
        roles = {"llama-server.exe": "server", "LICENSE": "notice"}
        image = inert_pe(machine)
        files = {"llama-server.exe": image, "LICENSE": b"fixture"}
        signed_archive(manifest, sign, files, roles)
        invoke(dict(query, selection=target), expected={target}, startup=(len(image), None),
               sized_target=target)
        files["llama-server.exe"] = image[:-1]
        signed_archive(manifest, sign, files, roles)
        invoke(dict(query, selection=target), expected={target})

    for target, machine, interpreter in [
        ("linux-x64-cpu", 62, b"/lib64/ld-linux-x86-64.so.2\0"),
        ("linux-arm64-cpu", 183, b"/lib/ld-linux-aarch64.so.1\0"),
    ]:
        manifest = source / target / "engine.json"
        roles = {"llama-server": "server", "LICENSE": "notice"}
        image = inert_elf(machine, interpreter)
        files = {"llama-server": image, "LICENSE": b"fixture"}
        signed_archive(manifest, sign, files, roles)
        invoke(dict(query, selection=target), expected={target}, startup=(len(image), None),
               sized_target=target)
        # Signed truncation loses the last byte of the mapped string table.
        files["llama-server"] = image[:-1]
        signed_archive(manifest, sign, files, roles)
        invoke(dict(query, selection=target), expected={target})

    if sys.platform == "darwin":
        from runtime_selection import signed_tools

        # Compile the existing inert fixtures only. Never call their installer.
        _, target, (files, roles) = signed_tools(root, None, public, key.sign)
        assert target == MAC
        server = sum(len(files[name]) for name in ("llama-server", "middle.dylib", "leaf.dylib"))
        tool = sum(len(files[name]) for name in ("llama-quantize", "tool.dylib", "leaf.dylib"))
        signed_archive(mac, sign, files, roles)
        invoke(expected=targets, startup=(server, tool))
        signed_archive(mac, sign, {k: v for k, v in files.items() if k != "llama-quantize"}, roles)
        invoke(dict(query, selection=MAC), expected={MAC}, startup=(server, None))
        # All signed members still match. A missing transitive import prevents sizing.
        signed_archive(mac, sign, {k: v for k, v in files.items() if k != "leaf.dylib"}, roles)
        invoke(dict(query, selection=MAC), expected={MAC})


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Runtime review tests require assertions")
    with tempfile.TemporaryDirectory() as tmp:
        trial(Path(tmp).resolve())
    print("Verified read-only runtime set selection, pins, signed files and inert tool hashes")
