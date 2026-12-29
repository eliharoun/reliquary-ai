"""Build an unsigned, private x64 MSI from a separately verified cargo-dist ZIP."""

import argparse
import io
import json
from pathlib import Path
import stat
import subprocess
import tempfile
import uuid
import xml.etree.ElementTree as xml
import zipfile
import native_dist as dist

LABELS = json.loads(
    (
        Path(__file__).resolve().parents[1] / "locales/en/windows-installer.json"
    ).read_bytes()
)
CHOICES = {
    "short": ("rlq.exe",),
    "long": ("reliquary.exe",),
    "both": ("rlq.exe", "reliquary.exe"),
}
CONDITION = "Installed OR NOT RLQOCCUPIED"


def require(condition):
    if not condition:
        raise ValueError("private MSI verification failed")


def payload(archive, pin, choice):
    require(
        archive.is_file()
        and not archive.is_symlink()
        and archive.stat().st_size <= 513 << 20
    )
    raw = archive.read_bytes()
    require(choice in CHOICES and dist.digest(raw) == pin)
    programs = dist.programs(dist.WINDOWS)
    with zipfile.ZipFile(io.BytesIO(raw)) as z:
        require(sorted(z.namelist()) == sorted((*programs, *dist.DOCUMENTS)))
        require(sum(e.file_size for e in z.infolist()) <= 512 << 20)
        require(
            all(
                stat.S_IFMT(e.external_attr >> 16) in (0, stat.S_IFREG)
                and not e.flag_bits & 1
                for e in z.infolist()
            )
        )
        data = {k: z.read(k) for k in z.namelist()}
    record = json.loads(data["provenance.json"])
    require(
        record["kind"] == "private-rehearsal"
        and record["version"] == dist.VERSION
        and record["target"] == dist.WINDOWS
    )
    require(record["outputs"] == {k: dist.digest(data[k]) for k in programs})
    require(record["inventory_sha256"] == dist.digest(data["dependencies.json"]))
    require(
        record["source_inventory_sha256"] == dist.digest(data["source-digests.json"])
    )
    for name in programs:
        image = data[name]
        offset = int.from_bytes(image[60:64], "little")
        require(
            image.startswith(b"MZ")
            and offset >= 64
            and image[offset : offset + 6] == b"PE\0\0\x64\x86"
            and image[offset + 24 : offset + 26] == b"\x0b\x02"
            and int.from_bytes(image[offset + 20 : offset + 22], "little") >= 112
            and offset + int.from_bytes(image[offset + 20 : offset + 22], "little") + 24
            <= len(image)
            and image[offset + 92 : offset + 94] == b"\x03\x00"
            and int.from_bytes(image[offset + 22 : offset + 24], "little") & 0x2002 == 2
        )
    return {k: data[k] for k in (*CHOICES[choice], "rlq-recover.exe", *dist.DOCUMENTS)}


def definition(folder, data):
    def guid(key):
        return str(
            uuid.uuid5(
                uuid.NAMESPACE_URL, "urn:reliquary-ai:private-msi:" + folder + ":" + key
            )
        ).upper()

    root = xml.Element("Wix", xmlns="http://schemas.microsoft.com/wix/2006/wi")
    add = xml.SubElement
    app = add(
        root,
        "Product",
        Id=guid("product"),
        Name=LABELS["product"],
        Manufacturer=LABELS["manufacturer"],
        Language="1033",
        Version=dist.VERSION,
        UpgradeCode=guid("upgrade"),
    )
    add(
        app,
        "Package",
        InstallerVersion="500",
        Compressed="yes",
        InstallScope="perMachine",
    )
    add(app, "Media", Id="1", Cabinet="payload.cab", EmbedCab="yes")
    add(app, "Condition", Message=LABELS["occupied"]).text = CONDITION
    base = add(app, "Directory", Id="TARGETDIR", Name="SourceDir")
    parent = add(base, "Directory", Id="ProgramFiles64Folder")
    dest = add(parent, "Directory", Id="AppFolder", Name=folder)
    feature = add(app, "Feature", Id="Main", Title=LABELS["feature"], Level="1")
    for i, name in enumerate(sorted(data)):
        component = add(dest, "Component", Id=f"Part{i}", Guid=guid(name), Win64="yes")
        add(component, "File", Id=f"File{i}", Source=name, Name=name, KeyPath="yes")
        add(feature, "ComponentRef", Id=f"Part{i}")
    return xml.tostring(root, encoding="utf-8", xml_declaration=True)


def tool(*args, cwd=None):
    return subprocess.check_output(args, cwd=cwd, timeout=90).decode().splitlines()


def table(msi, name):
    return tool("msiinfo", "export", msi, name)


def protect(msi, folder):
    # wixl 0.106 cannot compile DirectorySearch. Add the standard Windows
    # Installer directory search to both execution modes before launch checks.
    files = []
    for name, line in [
        ("DrLocator", f"Existing\t\t[ProgramFiles64Folder]{folder}\t0"),
        ("AppSearch", "RLQOCCUPIED\tExisting"),
        ("InstallUISequence", "AppSearch\t\t50"),
        ("InstallExecuteSequence", "AppSearch\t\t50"),
    ]:
        rows = (
            [
                "Signature_\tParent\tPath\tDepth",
                "s72\tS72\tS255\tI2",
                "DrLocator\tSignature_\tParent\tPath",
            ]
            if name == "DrLocator"
            else table(msi, name)
        )
        dest = msi.with_name(name + ".idt")
        dest.write_bytes(("\r\n".join([*rows, line]) + "\r\n").encode())
        files.append(dest)
    tool("msibuild", msi, "-i", *files)


def inspect(msi, folder, data):
    require("Template: x64;1033" in tool("msiinfo", "suminfo", msi))

    def rows(name):
        return [line.split("\t") for line in table(msi, name)[3:]]

    for name in (
        "Environment",
        "CustomAction",
        "RemoveFile",
        "Shortcut",
        "Registry",
        "ServiceInstall",
        "Signature",
        "Upgrade",
    ):
        require(not rows(name))
    require(dict(rows("Property"))["ProductName"] == LABELS["product"])
    require(rows("AppSearch") == [["RLQOCCUPIED", "Existing"]])
    require(
        rows("DrLocator") == [["Existing", "", "[ProgramFiles64Folder]" + folder, "0"]]
    )
    require(rows("LaunchCondition") == [[CONDITION, LABELS["occupied"]]])
    for name in ("InstallUISequence", "InstallExecuteSequence"):
        times = {
            action: int(seq) for action, condition, seq in rows(name) if not condition
        }
        require(
            0 < times["AppSearch"] < times["LaunchConditions"] < times["CostInitialize"]
        )
    require(
        sorted(rows("Directory"))
        == sorted(
            [
                ["AppFolder", "ProgramFiles64Folder", folder],
                ["ProgramFiles64Folder", "TARGETDIR", "."],
                ["TARGETDIR", "", "SourceDir"],
            ]
        )
    )
    require(
        len(rows("Component")) == len(data)
        and all(row[2:4] == ["AppFolder", "256"] for row in rows("Component"))
    )
    require(sorted(row[2] for row in rows("File")) == sorted(data))
    require(
        sorted(tool("msiextract", "-l", msi)) == sorted(folder + "/" + k for k in data)
    )
    with tempfile.TemporaryDirectory() as tmp:
        tool("msiextract", "-C", tmp, msi)
        for name, expected in data.items():
            path = Path(tmp) / folder / name
            require(not path.is_symlink() and path.read_bytes() == expected)


def build(archive, pin, choice, output):
    if output.exists() or output.is_symlink():
        raise FileExistsError(output)
    data = payload(archive, pin, choice)
    folder = f"Reliquary-ai-{dist.VERSION}-{choice}-{pin[:16]}"
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        for name, raw in data.items():
            (root / name).write_bytes(raw)
        (root / "private.wxs").write_bytes(definition(folder, data))
        msi = root / "private.msi"
        tool("wixl", "-a", "x64", "-o", msi, "private.wxs", cwd=root)
        protect(msi, folder)
        inspect(msi, folder, data)
        raw = msi.read_bytes()
    with output.open("xb") as f:
        f.write(raw)
    return dist.digest(raw)


def prepare(folder, output):
    require(folder.is_dir() and not folder.is_symlink())
    files = {
        name: folder / name for name in (*dist.programs(dist.WINDOWS), *dist.DOCUMENTS)
    }
    with tempfile.TemporaryDirectory() as tmp:
        archive = Path(tmp) / dist.archive_name(dist.WINDOWS)
        dist.assemble(files, dist.WINDOWS, archive)
        raw = archive.read_bytes()
        pin = dist.digest(raw)
        payload(archive, pin, "both")
    with output.open("xb") as f:
        f.write(raw)
    return pin


if __name__ == "__main__":
    ap = argparse.ArgumentParser(description=__doc__)
    commands = ap.add_subparsers(dest="action", required=True)
    prep = commands.add_parser("prepare")
    prep.add_argument("folder", type=Path)
    prep.add_argument("output", type=Path)
    installer = commands.add_parser("build")
    installer.add_argument("zip", type=Path)
    installer.add_argument("sha256")
    installer.add_argument("commands", choices=CHOICES)
    installer.add_argument("output", type=Path)
    args = ap.parse_args()
    if args.action == "prepare":
        print(prepare(args.folder, args.output))
    else:
        print(build(args.zip, args.sha256, args.commands, args.output))
