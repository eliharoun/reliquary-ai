"""Build and inspect private MSIs on a packaging host. Never install them."""

from pathlib import Path
import json
import subprocess
import sys
import tempfile
import zipfile

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "packaging"))
import native_dist as dist
import windows_package as msi


def reject(fn):
    try:
        fn()
    except (ValueError, FileExistsError):
        return
    raise AssertionError("invalid installation input accepted")


def build_fixture(root):
    # Link inert console images with no imports. No Windows SDK required.
    host = next(
        line[6:]
        for line in subprocess.check_output(["rustc", "-vV"], text=True).splitlines()
        if line.startswith("host: ")
    )
    linker = (
        Path(
            subprocess.check_output(["rustc", "--print", "sysroot"], text=True).strip()
        )
        / "lib/rustlib"
        / host
        / "bin/rust-lld"
    )
    names = dist.programs(dist.WINDOWS)
    files = {name: root / name for name in (*names, *dist.DOCUMENTS)}
    for i, name in enumerate(names):
        subprocess.run(
            [
                "clang",
                "--target=" + dist.WINDOWS,
                "-x",
                "c",
                "-c",
                "-",
                "-o",
                "test.obj",
                "-ffreestanding",
                "-fno-stack-protector",
            ],
            cwd=root,
            input=f"int start(void){{return {i};}}".encode(),
            check=True,
        )
        subprocess.run(
            [
                linker,
                "-flavor",
                "link",
                "test.obj",
                "/nodefaultlib",
                "/out:" + name,
                "/subsystem:console,10.0",
                "/entry:start",
            ],
            check=True,
            cwd=root,
        )
    for name in dist.DOCUMENTS:
        files[name].write_text("test " + name)
    files["provenance.json"].write_text(
        json.dumps(
            dict(
                kind="private-rehearsal",
                version=dist.VERSION,
                target=dist.WINDOWS,
                outputs={n: dist.digest(files[n].read_bytes()) for n in names},
                inventory_sha256=dist.digest(files["dependencies.json"].read_bytes()),
                source_inventory_sha256=dist.digest(
                    files["source-digests.json"].read_bytes()
                ),
            )
        )
    )
    package = root / dist.archive_name(dist.WINDOWS)
    msi.prepare(root, package)
    return package


def exercise(root):
    package = build_fixture(root)
    pin = dist.digest(package.read_bytes())
    output = root / "trial.msi"
    reject(lambda: msi.build(package, "0" * 64, "short", output))
    reject(lambda: msi.build(package, pin, "unknown", output))
    assert not output.exists()
    with zipfile.ZipFile(package) as z:
        original = {n: z.read(n) for n in z.namelist()}
    for defect in ("machine", "subsystem", "link", "hash", "version"):
        bad = root / (defect + ".zip")
        altered = dict(original)
        key = "rlq-recover.exe"
        image = bytearray(original[key])
        offset = int.from_bytes(image[60:64], "little")
        record = json.loads(original["provenance.json"])
        if defect in ("machine", "subsystem"):
            image[offset + (4 if defect == "machine" else 92)] ^= 1
            record["outputs"][key] = dist.digest(image)
        if defect == "hash":
            image[-1] ^= 1
        if defect == "version":
            record["version"] = "0.0.0"
        altered[key] = image
        altered["provenance.json"] = json.dumps(record).encode()
        with zipfile.ZipFile(bad, "w") as z:
            for name, raw in altered.items():
                entry = zipfile.ZipInfo(name)
                if name == key and defect == "link":
                    entry.external_attr = 0o120777 << 16
                z.writestr(entry, raw)
        reject(lambda: msi.build(bad, dist.digest(bad.read_bytes()), "both", output))
        assert not output.exists()
    folders = set()
    for choice, names in [
        ("short", ["rlq.exe"]),
        ("long", ["reliquary.exe"]),
        ("both", ["rlq.exe", "reliquary.exe"]),
    ]:
        dest = root / (choice + ".msi")
        stamp = msi.build(package, pin, choice, dest)
        assert stamp == dist.digest(dest.read_bytes())
        reject(lambda: msi.build(package, pin, choice, dest))
        assert dist.digest(dest.read_bytes()) == stamp
        entries = subprocess.check_output(
            ["msiextract", "-l", dest], text=True
        ).splitlines()
        (folder,) = {str(Path(item).parent) for item in entries}
        assert choice in folder and folder not in folders
        folders.add(folder)
        assert sorted(Path(item).name for item in entries) == sorted(
            [*names, "rlq-recover.exe", *dist.DOCUMENTS]
        )
        # Removing the protective AppSearch must invalidate the built MSI.
        subprocess.run(
            ["msibuild", dest, "-q", "DELETE FROM \x60AppSearch\x60"], check=True
        )
        reject(
            lambda: msi.inspect(
                dest,
                folder,
                {
                    Path(item).name: (root / Path(item).name).read_bytes()
                    for item in entries
                },
            )
        )
    with zipfile.ZipFile(package, "a") as z:
        z.writestr("../additional.exe", b"not selected")
    reject(
        lambda: msi.build(package, dist.digest(package.read_bytes()), "short", output)
    )
    assert not output.exists()
    print(
        "Three x64 MSI layouts, contents, protected directory checks, tamper and collision refusal passed"
    )


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("tests require assertions")
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp))
