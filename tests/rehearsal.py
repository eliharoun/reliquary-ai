"""Private native development rehearsal. Never reads a signing identity."""
from pathlib import Path
import hashlib
from portable_archive import check_bytes, check_header, private_archive, public_header, rehearsal_workspace
import json
import os
import shutil
import subprocess
import tempfile
import tarfile
import platform
import sys
import tomllib
import kit_media

sys.path.insert(0, str(Path(__file__).resolve().parents[1]/"packaging"))
import native_dist

if not __debug__:
    raise RuntimeError("The rehearsal requires Python assertions")

ROOT = Path.cwd()
NAMES = ("rlq", "reliquary", "rlq-recover")
CARGO = shutil.which("cargo")


def run(*args, **kw):
    return subprocess.run(args, check=True, **kw)


def copy_new(file, dest, *, executable=False):
    if file.is_symlink() or not file.is_file():
        raise ValueError(file)
    with file.open("rb") as src, dest.open("xb") as dst:
        shutil.copyfileobj(src, dst)
    dest.chmod(0o700 if executable else 0o600)


def digest(file):
    with file.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def evidence(packages):
    """Bind the offline source inventory to registry checksums and the toolchain."""
    locked = tomllib.loads((SOURCE/"Cargo.lock").read_text())["package"]
    sums = {(p["name"],p["version"]):p["checksum"] for p in locked if "checksum" in p}
    inventory = []
    notices = KIT/"THIRD-PARTY-NOTICES.txt"
    with notices.open("xb") as output:
        for p in sorted(packages,key=lambda p:(p["name"],p["version"])):
            name,version = p["name"],p["version"]
            checksum = sums.get((name,version))
            inventory.append((name,version,p["license"],checksum))
            if not p["source"]:
                continue
            assert checksum and len(checksum)==64
            directory = Path(p["manifest_path"]).parent.resolve()
            assert directory.parent == SOURCE/"vendor"
            index = json.loads((directory/".cargo-checksum.json").read_bytes())
            assert index["package"] == checksum
            output.write(f"\n{name} {version}  {p['license']}\n".encode())
            # Preserve upstream notice files byte for byte, including nested
            # attributions for bundled components.
            for rel, expected in sorted(index["files"].items()):
                file = directory/rel
                if not file.name.lower().startswith(("license","licence","notice","copying","copyright")):
                    continue
                assert file.resolve().is_relative_to(directory) and not file.is_symlink()
                assert digest(file)==expected
                output.write(f"\n{rel}\n".encode()+file.read_bytes()+b"\n")
    (KIT/"dependencies.json").write_text(json.dumps(inventory,indent=2))
    rustc = run("rustc","-vV",stdout=subprocess.PIPE,text=True).stdout
    build = dict(kind="private-rehearsal",rustc=rustc,
                 cargo=run(CARGO,"--version",stdout=subprocess.PIPE,text=True).stdout.strip(),
                 lock_sha256=digest(SOURCE/"Cargo.lock"),
                 inventory_sha256=digest(KIT/"dependencies.json"),
                 recovery_build="cargo build --frozen --release -p rlq-cli --no-default-features --bin rlq-recover",
                 target=next(line[6:] for line in rustc.splitlines() if line.startswith("host: ")))
    (KIT/"provenance.json").write_text(json.dumps(build,indent=2))
    assert all(str(ROOT) not in (KIT/file).read_text() for file in ("dependencies.json","provenance.json"))
    return build["target"]


def cargo_installer(env):
    """Run the actual path installer only in disposable, untracked prefixes."""
    common = [CARGO, "install", "--frozen", "--path", "crates/rlq-cli"]
    evidence = {}
    with tempfile.TemporaryDirectory(dir=OUT) as tmp:
        scratch = Path(tmp)
        for occupied in ("rlq", "reliquary"):
            prefix = scratch / occupied
            folder = prefix / "bin"
            folder.mkdir(parents=True)
            existing = folder / occupied
            existing.write_bytes(b"other application")
            existing.chmod(0o700)
            before = (existing.stat().st_ino, digest(existing))
            command = [*common, "--root", prefix]
            refused = subprocess.run([*command, "--bin", "rlq", "--bin", "reliquary"],
                                     cwd=SOURCE, env=env, capture_output=True, timeout=300)
            assert refused.returncode != 0 and b"already exists" in refused.stderr, refused.stderr[-500:]
            assert set(folder.iterdir()) == {existing}
            assert before == (existing.stat().st_ino, digest(existing))
            chosen = "rlq" if occupied == "reliquary" else "reliquary"
            run(*command, "--bin", chosen, cwd=SOURCE, env=env, timeout=300)
            installed = folder / chosen
            assert set(folder.iterdir()) == {existing, installed}
            assert before == (existing.stat().st_ino, digest(existing))
            assert installed.is_file() and not installed.is_symlink()
            assert digest(installed) == digest(BUILT / chosen)
            run(installed, "--version", cwd=scratch, env={}, timeout=15)
            evidence[chosen] = dict(occupied=occupied, sha256=digest(installed),
                                    combined_install_refused=True)
    print("Frozen Cargo collision and single-command installs passed", flush=True)
    return evidence


def prepare():
    for tree in ("crates", "locales", "fuzz/seeds"):
        shutil.copytree(ROOT/tree, SOURCE/tree)
    copy_new(SOURCE/"locales/en/verify-windows.txt", KIT/"VERIFY-WINDOWS.txt")
    for file in ("data/models.toml", "data/licences.toml", "data/helpers.json", "evals/ask/v1.yaml", "Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "LICENSE",
                 "README.md", "SECURITY.md", "CHANGELOG.md", "docs/REPAIR.md", "docs/VAULT-FORMAT.md",
                 "docs/repair-vectors.json", "tests/contracts/llama-2026-12-25.json", "tests/contracts/hub-2026-12-24.jsonl"):
        dst = SOURCE/file
        dst.parent.mkdir(exist_ok=True, parents=True)
        shutil.copyfile(ROOT/file, dst)
    (SOURCE/".cargo").mkdir()
    vendor = run(CARGO, "vendor", "--locked", "--offline", "vendor",
                 cwd=SOURCE, stdout=subprocess.PIPE)
    (SOURCE/".cargo/config.toml").write_bytes(vendor.stdout)
    env = dict(os.environ, CARGO_HOME=str(WORK/"empty-cache"),
               CARGO_TARGET_DIR=str(WORK/"build"), CARGO_NET_OFFLINE="true")
    for name in ("RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", "RUSTFLAGS",
                 "CARGO_ENCODED_RUSTFLAGS", "CARGO_BUILD_TARGET", "CARGO_BUILD_RUSTFLAGS"):
        env.pop(name, None)
    env["CARGO_ENCODED_RUSTFLAGS"] = f"--remap-path-prefix={WORK}=/reliquary-build"
    meta = run(CARGO, "metadata", "--frozen", "--format-version", "1",
               cwd=SOURCE, env=env, stdout=subprocess.PIPE)
    packages = json.loads(meta.stdout)["packages"]
    target = evidence(packages)
    tree = run(CARGO, "tree", "--frozen", "--no-default-features", "-p",
               "rlq-cli", "-e", "normal", cwd=SOURCE, env=env,
               stdout=subprocess.PIPE).stdout
    assert all(n not in tree for n in (b"reqwest ", b"rustls ", b"tokio "))
    run(CARGO, "build", "--frozen", "--release", "-p", "rlq-cli", "--no-default-features",
        "--bin", "rlq-recover", cwd=SOURCE, env=env)
    copy_new(BUILT/"rlq-recover", KIT/"rlq-recover", executable=True)
    run(CARGO, "build", "--frozen", "--release", "-p", "rlq-cli",
        "--bin", "rlq", "--bin", "reliquary", cwd=SOURCE, env=env)
    assert digest(BUILT/"rlq-recover") == digest(KIT/"rlq-recover")
    for name in NAMES:
        binary = BUILT/name
        assert binary.is_file() and not binary.is_symlink()
        check_bytes(binary.read_bytes())
        assert all(marker not in binary.read_bytes() for marker in
                   (b"RLQ_FIXTURE_", b"RLQ_TEST_", b"synthetic-sentinel"))
    provenance = KIT/"provenance.json"
    details = json.loads(provenance.read_bytes())
    details["path_remapping"] = "--remap-path-prefix=<private build directory>=/reliquary-build"
    details["native_build"] = "cargo build --frozen --release -p rlq-cli --bin rlq --bin reliquary"
    details["outputs"] = {name:digest(BUILT/name) for name in NAMES}
    inputs = {file.relative_to(SOURCE).as_posix():digest(file)
              for file in sorted(SOURCE.rglob("*")) if file.is_file()}
    (KIT/"source-digests.json").write_text(json.dumps(inputs,sort_keys=True))
    details["source_inventory_sha256"] = digest(KIT/"source-digests.json")
    details["cargo_path_install"] = cargo_installer(env)
    assert inputs == {file.relative_to(SOURCE).as_posix():digest(file)
                      for file in sorted(SOURCE.rglob("*")) if file.is_file()}
    assert details["outputs"] == {name:digest(BUILT/name) for name in NAMES}
    provenance.write_text(json.dumps(details,indent=2))
    assert str(ROOT) not in provenance.read_text()
    run(KIT/"rlq-recover", "--version", env={})
    print("Vendored packages", len(packages), flush=True)
    return target


def sign_test(target):
    manifest = OUT/"artifacts.json"
    manifest.write_text(json.dumps({str(p.relative_to(WORK)): digest(p)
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
    with private_archive(OUT/"local-kit.tar.gz") as archive:
        for f in (KIT, manifest, OUT/"artifacts.json.sig"):
            archive.add(f, arcname=f.name, filter=public_header)
    with tempfile.TemporaryDirectory() as tmp, tarfile.open(OUT/"local-kit.tar.gz", "r:gz") as archive:
        root = Path(tmp).resolve()
        seen = set()
        entries = json.loads(manifest.read_text())
        for member in archive:
            check_header(member)
            assert member.name not in seen
            seen.add(member.name)
            if member.isdir():
                continue
            assert member.isfile()
            file = archive.extractfile(member)
            if member.name.startswith("kit/"):
                data = file.read()
                check_bytes(data)
                assert hashlib.sha256(data).hexdigest() == entries.pop(member.name)
                if member.name == "kit/rlq-recover":
                    (root/"rlq-recover").write_bytes(data)
            else:
                assert member.name in {"artifacts.json", "artifacts.json.sig"}
                data = file.read()
                assert data == (OUT/member.name).read_bytes()
                (root/member.name).write_bytes(data)
        guide = "kit/VERIFY-WINDOWS.txt"
        assert not entries and guide in seen
        assert archive.extractfile(guide).read() == (ROOT/"locales/en/verify-windows.txt").read_bytes()
        assert not archive.getmember(guide).mode & 0o111
        with (root/"artifacts.json").open("rb") as stream:
            run("ssh-keygen", "-Y", "verify", "-f", allowed, "-I", "fixture",
                "-n", "rlq-rehearsal", "-s", root/"artifacts.json.sig", stdin=stream)
        recovery_test(root)
    if target in {"aarch64-apple-darwin","x86_64-apple-darwin","x86_64-unknown-linux-musl","aarch64-unknown-linux-musl"}:
        media=OUT/"offline-media"
        media.mkdir()
        copy_new(OUT/"local-kit.tar.gz",media/"kit.tar.gz")
        assert not (media/"kit.tar.gz").stat().st_mode & 0o111
        key=kit_media.sign(media,target)
        (OUT/"independent-kit-key.txt").write_text(key+"\n")
        with tempfile.TemporaryDirectory() as tmp:
            kit_media.exercise(BUILT/"rlq",media,key,Path(tmp).resolve(),target)
        print("Signed offline media verified on vault creation",target,flush=True)
    print("Private kit SHA-256", digest(OUT/"local-kit.tar.gz"), flush=True)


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
        run(BUILT/"rlq", "--json", "--vault", vault, *args, "--yes",
            env=dict(RELIQUARY_OFFLINE="1", RELIQUARY_HOME=str(home)),
            stdout=subprocess.PIPE, timeout=90)

    main("vault", "create")
    kit_media.check_guide(vault)
    assert "recovery/README.txt" in (vault/"START-HERE.txt").read_text()
    assert (vault/"recovery/README.txt").read_bytes() == (SOURCE/"locales/en/recovery.txt").read_bytes()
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
    names = NAMES
    package = OUT/f"private-{platform.system()}-{platform.machine()}.tar.gz"
    tools = {name: BUILT/name for name in names}
    tools.update({name: SOURCE/name for name in ("README.md", "LICENSE", "SECURITY.md")})
    for label in ("dependencies.json","provenance.json","source-digests.json","THIRD-PARTY-NOTICES.txt"):
        tools[label] = KIT/label
    target = json.loads(tools["provenance.json"].read_bytes())["target"]
    for name in names:
        assert b"RLQ_FIXTURE_" not in tools[name].read_bytes()
    native_dist.assemble(tools, target, package)
    sums = OUT/"native.sha256"
    sums.write_text(f"{digest(package)}  {package.name}\n")
    def verified():
        with sums.open("rb") as stream:
            result = subprocess.run(["ssh-keygen", "-Y", "verify", "-f", allowed,
                "-I", "fixture", "-n", "rlq-native", "-s", str(sums)+".sig"],
                stdin=stream, capture_output=True)
        return (result.returncode == 0 and
                sums.read_bytes() == f"{digest(package)}  {package.name}\n".encode())

    assert not verified()
    run("ssh-keygen", "-Y", "sign", "-f", key, "-n", "rlq-native", sums)
    assert verified()
    original = package.read_bytes()
    signed = sums.read_bytes()
    with package.open("ab") as stream:
        stream.write(b"changed")
    assert not verified()
    sums.write_text(f"{digest(package)}  {package.name}\n")
    assert not verified()
    package.write_bytes(original)
    sums.write_bytes(signed)
    assert verified()
    manifest = json.loads((KIT/"provenance.json").read_bytes())
    assert manifest["source_inventory_sha256"] == digest(KIT/"source-digests.json")
    assert manifest["outputs"] == {name:digest(tools[name]) for name in names}
    with tempfile.TemporaryDirectory() as tmp, tarfile.open(package) as tar:
        dest = Path(tmp).resolve()
        assert sorted(tar.getnames()) == sorted(tools)
        for member in tar:
            check_header(member)
            assert member.isfile()
            data = tar.extractfile(member).read()
            check_bytes(data)
            assert hashlib.sha256(data).hexdigest() == digest(tools[member.name])
            if member.name in names:
                assert hashlib.sha256(data).hexdigest() == manifest["outputs"][member.name]
                path = dest/member.name
                with path.open("xb") as exe:
                    exe.write(data)
                path.chmod(0o700)
        for name in names:
            run(dest/name, "--version", env={}, cwd=dest)
        alias = dest/"alias-only"
        alias.mkdir()
        (alias/"reliquary").write_bytes(b"existing")
        copy_new(dest/"rlq", alias/"rlq", executable=True)
        run(alias/"rlq", "--version", env={}, cwd=alias)
        assert (alias/"reliquary").read_bytes() == b"existing"
    print("Private native", package.name, digest(package), flush=True)


def collisions():
    with tempfile.TemporaryDirectory() as root:
        dest = Path(root)
        for name in NAMES:
            path = dest/name
            copy_new(BUILT/name, path, executable=True)
            run(path, "--version", env={})
            before = digest(path)
            try:
                copy_new(KIT/"rlq-recover", path, executable=True)
            except FileExistsError:
                assert before == digest(path)
            else:
                raise AssertionError(name)
            link = dest/(name+".link")
            link.symlink_to(path)
            try:
                copy_new(BUILT/name, link, executable=True)
            except FileExistsError:
                assert link.is_symlink() and digest(path) == before
            else:
                raise AssertionError("followed occupied link")


if __name__ == "__main__":
    parent = ROOT/"target"
    assert CARGO and shutil.disk_usage(parent).free >= 5 << 30
    native_dist.plan()
    with rehearsal_workspace(parent) as (WORK, OUT):
        BUILT = WORK/"build/release"
        KIT = WORK/"kit"
        SOURCE = KIT/"source"
        SOURCE.mkdir(parents=True)
        host = prepare()
        collisions()
        sign_test(host)
