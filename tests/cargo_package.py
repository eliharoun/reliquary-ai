"""Offline registry-format install test. No accounts or uploads."""
import hashlib
import os
from pathlib import Path
import re
import subprocess
import sys
import tarfile
import tempfile
import tomllib

ROOT = Path.cwd()
sys.path.insert(0, str(ROOT / "packaging"))
from cargo_release import PACKAGES, VERSION, package_all, ASSETS

if not __debug__:
    raise RuntimeError("Cargo package checks require assertions")


def action_locales():
    # Include native consent sheets even on hosts where those modules are disabled.
    includes = re.compile(r'\binclude_(?:str|bytes)!\s*\(\s*"([^"]*locales/[^"]+)"')
    required = {"locales/en/drill.txt", "locales/en/drill-next.txt"}
    for source in (ROOT/"crates/rlq-actions/src").rglob("*.rs"):
        for path in includes.findall(source.read_text()):
            required.add((source.parent/path).resolve().relative_to(ROOT).as_posix())
    missing = required.difference(ASSETS["rlq-actions"])
    assert not missing, sorted(missing)
    for path in sorted(required):
        assert (ROOT/path).is_file(), path
    print("All compile-time rlq-actions locales listed for Cargo packaging")


def packages(work):
    expected = {(p["name"],p["version"]):p["checksum"] for p in
                tomllib.loads((ROOT/"Cargo.lock").read_text())["package"] if "checksum" in p}
    output = work/"build/package"
    assert {p.name for p in output.glob("*.crate")} == {f"{p}-{VERSION}.crate" for p in PACKAGES.values()}
    for crate in sorted(output.glob("*.crate")):
        with tarfile.open(crate) as package:
            prefix = crate.stem+"/"
            manifest = tomllib.loads(package.extractfile(prefix+"Cargo.toml").read().decode())
            assert manifest["package"]["publish"] is False
            assert manifest["lints"]["rust"]["unsafe_code"] == "forbid"
            assert manifest["package"]["version"] == VERSION
            owner = next(old for old,new in PACKAGES.items() if new == manifest["package"]["name"])
            for name in ASSETS.get(owner, ()):
                assert package.extractfile(prefix+name).read() == (ROOT/name).read_bytes()
            lock = tomllib.loads(package.extractfile(prefix+"Cargo.lock").read().decode())
            for dependency in lock["package"]:
                name, version = dependency["name"], dependency["version"]
                if name in PACKAGES.values():
                    assert version == VERSION
                    if name != manifest["package"]["name"]:
                        dep = output / f"{name}-{version}.crate"
                        assert dependency["checksum"] == hashlib.sha256(dep.read_bytes()).hexdigest()
                else:
                    assert dependency["checksum"] == expected[name,version]
            assert all(item.isfile() and item.name.startswith(prefix) and ".." not in Path(item.name).parts
                       for item in package)
            for name, spec in manifest.get("dependencies", {}).items():
                if name in PACKAGES.values():
                    assert spec["version"] == "="+VERSION and "path" not in spec
            if manifest["package"]["name"] == "reliquary-ai":
                assert manifest["profile"]["release"] == {"strip":True, "overflow-checks":True}
                recovery = next(b for b in manifest["bin"] if b["name"]=="rlq-recover")
                assert recovery["required-features"] == ["recovery-tool"]
                assert {b["name"] for b in manifest["bin"]} == {"rlq", "reliquary", "rlq-recover"}
                assert set(manifest["features"]["default"]) == {"https", "mcp"}
    print("Packaged all CLI crates with exact internal versions")


def install(work, env):
    env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(
        f"--remap-path-prefix={path}={label}" for path,label in
        [(Path.home(), "/builder"), (work, "/reliquary-build")])
    command = ["cargo", "--config", work/"sources.toml", "install", "--frozen",
               "reliquary-ai", "--root"]

    def run(root, *flags, refuse=False, timeout=900):
        result = subprocess.run([*command, root, *flags], cwd=work/"source", env=env,
                                timeout=timeout, capture_output=True)
        if refuse:
            assert result.returncode and b"already exists" in result.stderr, result.stderr[-1000:]
        else:
            assert result.returncode == 0, result.stderr[-1500:]

    def check(binary):
        assert binary.is_file() and not binary.is_symlink()
        content = binary.read_bytes()
        for marker in (b"RLQ_FIXTURE_", b"RLQ_TEST_", b"synthetic-sentinel",
                       os.fsencode(Path.home())+b"/", os.fsencode(work)+b"/"):
            assert marker not in content
        actual = subprocess.check_output([binary, "--version"], cwd=work, env={}, timeout=15)
        assert actual.decode().strip() == f"Reliquary AI {VERSION}"
        return hashlib.sha256(content).digest()

    prefix = work/"clean"
    # A cold release build of both commands exceeded 15 minutes on hosted
    # Intel Macs. Keep the existing deadline for every subsequent install.
    intel_mac = sys.platform == "darwin" and os.uname().machine == "x86_64"
    run(prefix, timeout=1800 if intel_mac else 900)
    names = {"rlq", "reliquary"}
    assert {f.name for f in (prefix/"bin").iterdir()} == names
    hashes = {name:check(prefix/"bin"/name) for name in names}
    vault = work/"guide-vault"
    subprocess.run([prefix/"bin/rlq", "--vault", vault, "vault", "create", "--yes"],
                   cwd=work, env=dict(HOME=str(work), RELIQUARY_HOME=str(work/"profile"),
                                      RELIQUARY_OFFLINE="1"), check=True, timeout=30,
                   capture_output=True)
    guide = vault/"recovery/VERIFY-WINDOWS.txt"
    assert guide.read_bytes() == (ROOT/"locales/en/verify-windows.txt").read_bytes()
    assert "recovery/VERIFY-WINDOWS.txt" in (vault/"START-HERE.txt").read_text()
    assert not guide.is_symlink() and not guide.stat().st_mode & 0o111
    print("Both default command names and vault checksum guide passed", flush=True)
    for occupied, chosen in (("reliquary", "rlq"), ("rlq","reliquary")):
        root = work/occupied
        folder = root/"bin"
        folder.mkdir(parents=True)
        existing = folder/occupied
        existing.write_bytes(b"other program")
        existing.chmod(0o700)
        before = existing.stat()
        run(root, refuse=True)
        assert set(folder.iterdir()) == {existing}
        run(root, "--bin", chosen)
        assert set(folder.iterdir()) == {existing, folder/chosen}
        assert check(folder/chosen) == hashes[chosen]
        assert existing.read_bytes() == b"other program"
        assert os.path.samestat(before, existing.lstat()) and before.st_ctime_ns == existing.stat().st_ctime_ns
    print("Combined refusal and both selected-command installs passed", flush=True)
    recovery = work/"offline"
    run(recovery, "--no-default-features", "--features", "recovery-tool", "--bin", "rlq-recover")
    tool = recovery/"bin/rlq-recover"
    assert set((recovery/"bin").iterdir()) == {tool}
    check(tool)
    help_text = subprocess.check_output([tool, "--help"], cwd=work, env={}, timeout=15)
    assert b"verify" in help_text and b"restore" in help_text
    print("Standalone offline recovery installation passed", flush=True)


if __name__ == "__main__":
    action_locales()
    if sys.argv[1:] == ["--check-locales"]:
        sys.exit(0)
    with tempfile.TemporaryDirectory(dir=ROOT/"target") as temp:
        work = Path(temp)/"rehearsal"
        env = package_all(work)
        packages(work)
        install(work, env)
