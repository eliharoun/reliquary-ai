"""Private musl build checks. Never execute input files during ELF inspection."""
import argparse
import hashlib
import os
from pathlib import Path
import stat
import struct
import tempfile

from portable_archive import check_bytes

MACHINES = {"x86_64": 62, "aarch64": 183}
BINS = ("rlq", "reliquary", "rlq-recover")
HEADER = struct.Struct("<16sHHIQQQIHHHHHH")
PROGRAM = struct.Struct("<II6Q")
DYNAMIC = struct.Struct("<QQ")
STACK = 0x6474E551
LIMIT = 128 * 1024 * 1024


def negative_tests():
    def reject(action):
        try:
            action()
        except ValueError:
            return
        raise AssertionError("invalid binary accepted")

    for arch, machine in MACHINES.items():
        ident = b"\x7fELF\x02\x01\x01"
        header = HEADER.pack(ident, 3, machine, 1, 232, 64, 0, 0, 64, 56, 3, 0, 0, 0)
        data = bytearray(header + PROGRAM.pack(1, 5, 0, 0, 0, 272, 272, 4096)
                         + PROGRAM.pack(STACK, 6, 0, 0, 0, 0, 0, 16)
                         + PROGRAM.pack(2, 4, 240, 240, 0, 32, 32, 8)
                         + bytes(8) + DYNAMIC.pack(7, 0) + DYNAMIC.pack(0, 0))
        inspect(data, arch)
        reject(lambda: inspect(data[:271], arch))
        reject(lambda: inspect(data[:56], arch))
        reject(lambda: inspect(data, next(a for a in MACHINES if a != arch)))
        for offset, value in [(0, 0), (4, 1), (5, 2), (16, 1), (24, 0), (24, 272),
                              (32, 65536), (56, 0), (56, 65535), (64, 3),
                              (68, 7), (96, 273), (104, 32), (124, 7),
                              (176, 3), (184, 999), (208, 17), (256, 7),
                              *((240, tag) for tag in (1, 15, 22, 29, 0x7fffffff))]:
            bad = data.copy()
            struct.pack_into("<I", bad, offset, value)
            reject(lambda: inspect(bad, arch))
        with tempfile.TemporaryDirectory() as root:
            binary = Path(root) / "rlq"
            binary.write_bytes(data)
            binary.chmod(0o600)
            reject(lambda: verify(binary, arch))
            binary.chmod(0o755)
            verify(binary, arch)
            for marker in (os.fsencode(Path.cwd() / "private"), b"RLQ_FIXTURE_CA",
                           b"RLQ_TEST_", b"synthetic-sentinel"):
                binary.write_bytes(data + marker)
                reject(lambda: verify(binary, arch))
            binary.write_bytes(data)
            alias = binary.with_name("alias")
            alias.symlink_to(binary)
            reject(lambda: verify(alias, arch))


def require(valid, message):
    if not valid:
        raise ValueError(message)


def inspect(data, arch):
    require(HEADER.size <= len(data) <= LIMIT, "ELF size")
    ident, kind, machine, version, entry, table, _, _, size, stride, count, *_ = HEADER.unpack_from(data)
    require(ident[:7] == b"\x7fELF\x02\x01\x01" and version == 1, "ELF64 little endian")
    require(kind in (2, 3) and entry and machine == MACHINES[arch], "target mismatch")
    require(size == HEADER.size and stride == PROGRAM.size and 0 < count <= 256
            and size <= table <= len(data) - count * stride, "program headers")
    executable = stack = dynamic = False
    for index in range(count):
        tag, flags, offset, addr, _, length, memory, align = PROGRAM.unpack_from(
            data, table + index * stride)
        require(offset + length <= len(data), "segment outside file")
        require(tag != 3, "external interpreter")
        if tag == STACK:
            require(not stack and not flags & 1, "unsafe stack")
            stack = True
        elif tag == 1:
            require(length <= memory and addr + memory <= 1 << 64, "load size")
            require(align in (0, 1) or (align & (align - 1) == 0
                    and offset % align == addr % align), "alignment")
            require(flags & 3 != 3, "writable code")
            if flags & 1 and addr <= entry < addr + length:
                executable = True
        elif tag == 2:
            # Static PIE may include relocation metadata. Reject runtime dependencies.
            require(not dynamic and 0 < length <= 65536 and length % DYNAMIC.size == 0,
                    "invalid dynamic table")
            dynamic = True
            for key, value in DYNAMIC.iter_unpack(data[offset:offset + length]):
                if key == 0:
                    break
                require(key not in (1, 15, 22, 29, 0x6ffffefb, 0x6ffffefc,
                                    0x7ffffffd, 0x7fffffff)
                        and not (key == 30 and value & 4), "dynamic dependency or text relocations")
            else:
                raise ValueError("missing dynamic terminator")
    require(stack and executable, "missing stack policy or executable entry")


def verify(path, arch):
    require(stat.S_ISREG(path.lstat().st_mode), "expected regular binary")
    with os.fdopen(os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb") as stream:
        info = os.fstat(stream.fileno())
        require(stat.S_ISREG(info.st_mode) and info.st_mode & 0o100
                and not info.st_mode & 0o7022 and info.st_size <= LIMIT, "unsafe executable")
        data = stream.read(info.st_size + 1)
        require(len(data) == info.st_size and os.path.samestat(info, path.lstat()),
                "changed file")
    inspect(data, arch)
    try:
        check_bytes(data)
    except AssertionError as error:
        raise ValueError("local build path embedded") from error
    for marker in (b"RLQ_FIXTURE_", b"RLQ_TEST_", b"synthetic-sentinel"):
        require(marker not in data, "test marker embedded")
    return hashlib.sha256(data).hexdigest()


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("The archive checks require Python assertions")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--arch", choices=MACHINES)
    parser.add_argument("--target-dir", type=Path, default=Path("target"))
    args = parser.parse_args()
    negative_tests()
    if args.arch:
        directory = args.target_dir / (args.arch + "-unknown-linux-musl") / "release"
        for name in BINS:
            print(args.arch, verify(directory / name, args.arch), name)
