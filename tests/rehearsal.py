"""Private native development rehearsal. Never reads a signing identity."""
from pathlib import Path
import hashlib
import json
import os
import shutil
import subprocess
import tempfile
import tarfile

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
    with tarfile.open(OUT/"local-kit.tar.gz", "r:gz") as archive:
        entries = json.loads(manifest.read_text())
        for member in archive:
            if member.isdir():
                continue
            assert member.isfile()
            file = archive.extractfile(member)
            if member.name.startswith("kit/"):
                assert hashlib.sha256(file.read()).hexdigest() == entries.pop(member.name)
            else:
                assert member.name in {"artifacts.json", "artifacts.json.sig"}
                assert file.read() == (OUT/member.name).read_bytes()
        assert not entries
    print("Private kit", OUT.name, digest(OUT/"local-kit.tar.gz"), flush=True)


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
