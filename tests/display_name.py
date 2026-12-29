"""Check display names independently from stable paths, CLI aliases and signing domains."""

import json
import plistlib
from pathlib import Path
import subprocess
import tempfile
import sys
from xml.etree import ElementTree

sys.path.insert(0, str(Path("packaging").resolve()))
from windows_package import definition

brand = "Reliquary AI"
info = plistlib.loads(Path("desktop/Info.plist").read_bytes())
assert info["CFBundleName"] == info["CFBundleDisplayName"] == brand
assert info["CFBundleExecutable"].casefold() not in {"rlq", "reliquary"}
assert json.loads(Path("locales/en/gallery.json").read_text())["brand"] == brand
assert (
    json.loads(Path("locales/en/windows-installer.json").read_text())["product"]
    == brand
)
product = ElementTree.fromstring(definition("fixed-folder", ["rlq.exe"])).find(
    "{*}Product"
)
assert product is not None and product.get("Name") == brand
assert product.find(".//{*}Directory[@Id='AppFolder']").get("Name") == "fixed-folder"
for cli in ("rlq", "reliquary", "rlq-recover"):
    binary = Path("target/debug") / cli
    for flag in ("--version", "--help"):
        result = subprocess.run(
            [binary, flag],
            capture_output=True,
            text=True,
            check=True,
            env={"RELIQUARY_OFFLINE": "1", "RELIQUARY_LANGUAGE": "en"},
            timeout=15,
        )
        assert result.stdout.startswith(brand + " "), result.stdout[:60]
with tempfile.TemporaryDirectory() as temp:
    root = Path(temp).resolve()
    env = {
        "RELIQUARY_OFFLINE": "1",
        "RELIQUARY_HOME": str(root / "profile"),
        "RELIQUARY_LANGUAGE": "en",
    }
    recovery = subprocess.check_output(
        ["target/debug/rlq-recover", "--help"], env=env, text=True, timeout=15
    )
    assert recovery.startswith(brand + " offline recovery")
    drive = root / "display"
    model = root / "sample"
    model.mkdir()
    (model / "weights.bin").write_bytes(b"test")
    for args in (["vault", "create"], ["add", model]):
        subprocess.run(
            ["target/debug/rlq", "--vault", drive, *args, "--yes"],
            env=env,
            check=True,
            capture_output=True,
            timeout=30,
        )
    assert brand in (drive / "START-HERE.txt").read_text()
    # These unbranded guides are included verbatim in evidence and kit inventories.
    for target, source in (
        ("README.txt", "recovery.txt"),
        ("VERIFY-WINDOWS.txt", "verify-windows.txt"),
    ):
        guide = (drive / "recovery" / target).read_bytes()
        assert guide == (Path("locales/en") / source).read_bytes()
        assert b"Reliquary-ai" not in guide
    (record,) = (drive / "models").glob("*/*/model.json")
    assert json.loads(record.read_text())["made_by"].startswith(brand + " ")
print(
    "Display name verified in app metadata, gallery, installer labels, CLI aliases, vault text, recovery and model record"
)
