"""Private native development rehearsal. Never reads a signing identity."""
from pathlib import Path
import hashlib
import json
import os
import shutil
import subprocess
import tempfile
import tarfile
import platform

ROOT = Path.cwd()
OUT = Path(tempfile.mkdtemp(prefix="rehearsal-", dir=ROOT/"target"))
KIT = OUT / "kit"
SOURCE = KIT / "source"
SOURCE.mkdir(parents=True)
CARGO = shutil.which("cargo")
assert CARGO and shutil.disk_usage(OUT).free >= 5 << 30


def run(*args, **kw):
    return subprocess.run(args, check=True, **kw)


def copy_new(file, dest):
    if file.is_symlink() or not file.is_file():
        raise ValueError(file)
    with file.open("rb") as src, dest.open("xb") as dst:
        shutil.copyfileobj(src, dst)
    dest.chmod(0o700)


def digest(file):
    with file.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def prepare():
    for tree in ("crates", "locales", "fuzz/seeds"):
        shutil.copytree(ROOT/tree, SOURCE/tree)
    for file in ("Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "LICENSE",
                 "README.md", "SECURITY.md", "CHANGELOG.md", "docs/REPAIR.md", "docs/VAULT-FORMAT.md",
                 "docs/repair-vectors.json", "tests/contracts/hub-2026-12-24.jsonl"):
        dst = SOURCE/file
        dst.parent.mkdir(exist_ok=True, parents=True)
        shutil.copyfile(ROOT/file, dst)
    (SOURCE/".cargo").mkdir()
    vendor = run(CARGO, "vendor", "--locked", "--offline", "vendor",
                 cwd=SOURCE, stdout=subprocess.PIPE)
    (SOURCE/".cargo/config.toml").write_bytes(vendor.stdout)
    env = dict(os.environ, CARGO_HOME=str(OUT/"empty-cache"),
               CARGO_TARGET_DIR=str(OUT/"build"), CARGO_NET_OFFLINE="true")
    env.pop("RUSTC_WRAPPER", None)
    meta = run(CARGO, "metadata", "--frozen", "--format-version", "1",
               cwd=SOURCE, env=env, stdout=subprocess.PIPE)
    packages = json.loads(meta.stdout)["packages"]
    inventory = sorted((p["name"], p["version"], p["license"], p["checksum"]
                        if "checksum" in p else None) for p in packages)
    (KIT/"dependencies.json").write_text(json.dumps(inventory, indent=2))
    tree = run(CARGO, "tree", "--frozen", "--no-default-features", "-p",
               "rlq-cli", "-e", "normal", cwd=SOURCE, env=env,
               stdout=subprocess.PIPE).stdout
    assert all(n not in tree for n in (b"reqwest ", b"rustls ", b"tokio "))
    run(CARGO, "build", "--frozen", "--release", "-p", "rlq-cli", "--no-default-features",
        "--bin", "rlq-recover", cwd=SOURCE, env=env)
    copy_new(OUT/"build/release/rlq-recover", KIT/"rlq-recover")
    assert b"RLQ_FIXTURE_" not in (KIT/"rlq-recover").read_bytes()
    run(KIT/"rlq-recover", "--version", env={})
    print("Vendored packages", len(packages), flush=True)


def sign_test():
    manifest = OUT/"artifacts.json"
    manifest.write_text(json.dumps({str(p.relative_to(OUT)): digest(p)
                                   for p in sorted(KIT.rglob("*")) if p.is_file()},
                                  sort_keys=True))
    with tempfile.TemporaryDirectory() as tmp:
        key = Path(tmp)/"ephemeral"
        run("ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-C", "fixture",
            "-f", key)
        allowed = OUT/"test-signers"
        allowed.write_text("fixture " + key.with_suffix(".pub").read_text())

        def verify():
            with manifest.open("rb") as stream:
                result = subprocess.run(["ssh-keygen", "-Y", "verify", "-f", allowed,
                    "-I", "fixture", "-n", "rlq-rehearsal", "-s", str(manifest)+".sig"],
                    stdin=stream, capture_output=True)
            return result.returncode == 0

        assert not verify()
        run("ssh-keygen", "-Y", "sign", "-f", key, "-n", "rlq-rehearsal", manifest)
        assert verify()
        native_package(key, allowed)
        original = manifest.read_bytes()
        exe = KIT/"rlq-recover"
        saved = exe.read_bytes()
        exe.write_bytes(saved + b"alteration")
        manifest.write_bytes(original.replace(hashlib.sha256(saved).hexdigest().encode(),
                                              digest(exe).encode()))
        assert not verify()
        exe.write_bytes(saved)
        manifest.write_bytes(original)
        assert verify()
    with tarfile.open(OUT/"local-kit.tar.gz", "x:gz") as archive:
        for f in (KIT, manifest, OUT/"artifacts.json.sig"):
            archive.add(f, arcname=f.name)
    with tempfile.TemporaryDirectory() as tmp, tarfile.open(OUT/"local-kit.tar.gz", "r:gz") as archive:
        root = Path(tmp).resolve()
        seen = set()
        entries = json.loads(manifest.read_text())
        for member in archive:
            assert member.name not in seen
            seen.add(member.name)
            if member.isdir():
                continue
            assert member.isfile()
            file = archive.extractfile(member)
            if member.name.startswith("kit/"):
                data = file.read()
                assert hashlib.sha256(data).hexdigest() == entries.pop(member.name)
                if member.name == "kit/rlq-recover":
                    (root/"rlq-recover").write_bytes(data)
            else:
                assert member.name in {"artifacts.json", "artifacts.json.sig"}
                data = file.read()
                assert data == (OUT/member.name).read_bytes()
                (root/member.name).write_bytes(data)
        assert not entries
        with (root/"artifacts.json").open("rb") as stream:
            run("ssh-keygen", "-Y", "verify", "-f", allowed, "-I", "fixture",
                "-n", "rlq-rehearsal", "-s", root/"artifacts.json.sig", stdin=stream)
        recovery_test(root)
    print("Private kit", OUT.name, digest(OUT/"local-kit.tar.gz"), flush=True)


def recovery_test(root):
    """F15. Only the authenticated archive executable is available via cwd."""
    exe = root/"rlq-recover"
    exe.chmod(0o700)
    vault, proof, home = root/"vault", root/"proof", root/"home"
    source = root/"sample"
    source.mkdir()
    payload = source/"weights.bin"
    payload.write_bytes(b"R" * (4 << 20))
    expected = digest(payload)

    def main(*args):
        run(ROOT/"target/release/rlq", "--json", "--vault", vault, *args, "--yes",
            env=dict(RELIQUARY_OFFLINE="1", RELIQUARY_HOME=str(home)),
            stdout=subprocess.PIPE, timeout=90)

    main("vault", "create")
    assert "recovery/README.txt" in (vault/"START-HERE.txt").read_text()
    assert (vault/"recovery/README.txt").read_bytes() == (ROOT/"locales/en/recovery.txt").read_bytes()
    main("save", source)
    main("recovery", "export", "sample", "--to", proof, "--with-index")
    home.rename(root/"unavailable")
    folder, = (vault/"models/sample").iterdir()
    archived = folder/"files/weights.bin"

    def kit(command, path, *args, status=0):
        cmd = [exe, command, path, "--evidence", proof, "--json", *args]
        if os.uname().sysname == "Darwin":
            cmd = ["/usr/bin/sandbox-exec", "-p", "(version 1)(allow default)(deny network*)", *cmd]
        result = subprocess.run(cmd, env={}, cwd=root, capture_output=True, timeout=90)
        assert result.returncode == status, (command, result.returncode, result.stderr[:300])
        json.loads(result.stdout)

    kit("verify", folder)
    with archived.open("r+b") as stream:
        stream.write(bytes(65536))
    damaged = digest(archived)
    assert damaged != expected
    kit("verify", folder, status=6)
    restored = root/"restored"
    kit("restore", folder, "--to", restored, "--yes")
    kit("verify", restored)
    assert digest(restored/"files/weights.bin") == digest(payload) == expected
    assert digest(archived) == damaged and not home.exists()
    print("Extracted recovery verified with independent evidence", flush=True)


def native_package(key, allowed):
    """Private host smoke archive. No writes to an installed location."""
    names = ("rlq", "reliquary", "rlq-recover")
    package = OUT/f"private-{platform.system()}-{platform.machine()}.tar.gz"
    tools = {name: ROOT/"target/release"/name for name in names}
    tools.update({name: ROOT/name for name in ("README.md", "LICENSE", "SECURITY.md")})
    tools["dependencies.json"] = KIT/"dependencies.json"
    with tarfile.open(package, "x:gz") as tar:
        for name, path in tools.items():
            assert path.is_file() and not path.is_symlink()
            if name in names:
                assert b"RLQ_FIXTURE_" not in path.read_bytes()
            tar.add(path, arcname=name)
    sums = OUT/"native.sha256"
    sums.write_text(f"{digest(package)}  {package.name}\n")
    run("ssh-keygen", "-Y", "sign", "-f", key, "-n", "rlq-native", sums)
    with sums.open("rb") as stream:
        run("ssh-keygen", "-Y", "verify", "-f", allowed, "-I", "fixture",
            "-n", "rlq-native", "-s", str(sums)+".sig", stdin=stream)
    assert sums.read_text() == f"{digest(package)}  {package.name}\n"
    with tempfile.TemporaryDirectory() as tmp, tarfile.open(package) as tar:
        dest = Path(tmp).resolve()
        assert sorted(tar.getnames()) == sorted(tools)
        for member in tar:
            assert member.isfile()
            data = tar.extractfile(member).read()
            assert hashlib.sha256(data).hexdigest() == digest(tools[member.name])
            if member.name in names:
                path = dest/member.name
                path.write_bytes(data)
                path.chmod(0o700)
                run(path, "--version", env={}, cwd=dest)
        alias = dest/"alias-only"
        alias.mkdir()
        (alias/"reliquary").write_bytes(b"existing")
        copy_new(dest/"rlq", alias/"rlq")
        run(alias/"rlq", "--version", env={}, cwd=alias)
        assert (alias/"reliquary").read_bytes() == b"existing"
    print("Private native", package.name, digest(package), flush=True)


def collisions():
    with tempfile.TemporaryDirectory() as root:
        dest = Path(root)
        for name in ("reliquary", "rlq", "rlq-recover"):
            path = dest/name
            copy_new(ROOT/"target/release"/name, path)
            run(path, "--version", env={})
            before = digest(path)
            try:
                copy_new(KIT/"rlq-recover", path)
            except FileExistsError:
                assert before == digest(path)
            else:
                raise AssertionError(name)


if __name__ == "__main__":
    prepare()
    collisions()
    sign_test()
