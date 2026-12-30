"""Exercise local macOS installation under a disposable home, without opening a UI."""
import hashlib
import json
import os
from pathlib import Path
import platform
import plistlib
import shutil
import stat
import subprocess
import tempfile
import threading


REPO = Path(__file__).resolve().parents[1]
APP = "Reliquary AI.app"
PAYLOAD = b"disposable model" * 1024


def snapshot(app):
    """Detect both in-place edits and replacement of identical files."""
    state = {}
    for path in [app, *app.rglob("*")]:
        meta = path.lstat()
        assert stat.S_ISREG(meta.st_mode) or stat.S_ISDIR(meta.st_mode), path.name
        digest = None
        if stat.S_ISREG(meta.st_mode):
            checksum = hashlib.sha256()
            with path.open("rb") as file:
                for chunk in iter(lambda: file.read(1024 * 1024), b""):
                    checksum.update(chunk)
            digest = checksum.digest()
        state[path.relative_to(app)] = (meta.st_ino, meta.st_mode, meta.st_mtime_ns, digest)
    return state


def check_bundle(app, work):
    contents = app / "Contents"
    info = plistlib.loads((contents / "Info.plist").read_bytes())
    assert info["CFBundleName"] == info["CFBundleDisplayName"] == "Reliquary AI"
    assert info["CFBundlePackageType"] == "APPL"
    assert info["CFBundleExecutable"] == "ReliquaryGallery"
    resources = contents / "Resources"
    assert info["CFBundleIconFile"] == "Reliquary.icns"
    assert (resources / "Reliquary.icns").read_bytes().startswith(b"icns")
    labels = json.loads((resources / "locales/en/gallery.json").read_bytes())
    assert labels["brand"] == "Reliquary AI"
    assert labels["recoveryCopyMenu"] == "Copy Recovery Files…"
    assert labels["recoveryVerifyMenu"] == "Verify Recovery Files…"
    assert labels["recoveryCopyConfirm"] == "Copy Files"
    assert (resources / "locales/en/recovery.txt").read_bytes() == (REPO / "locales/en/recovery.txt").read_bytes()
    for source in (REPO / "desktop").glob("*.mjs"):
        assert (resources / "desktop" / source.name).read_bytes() == source.read_bytes()
    binaries = contents / "MacOS"
    assert {p.name for p in binaries.iterdir()} == {"ReliquaryGallery", "gallery", "rlq", "rlq-recover"}
    for path in binaries.iterdir():
        meta = path.lstat()
        assert stat.S_ISREG(meta.st_mode) and meta.st_nlink == 1
        assert os.access(path, os.X_OK) and not meta.st_mode & 0o022

    def offline(*args):
        result = subprocess.run(
            [binaries / args[0], *args[1:]], cwd=work, stdin=subprocess.DEVNULL,
            env={"HOME": str(work), "RELIQUARY_OFFLINE": "1", "RELIQUARY_LANGUAGE": "en"},
            timeout=20, capture_output=True, check=True,
        )
        return result.stdout

    assert not offline("ReliquaryGallery", "--check-resources")
    assert not offline("gallery")
    if platform.machine() == "arm64":
        assert not offline("gallery", "--verify-diagnostic-consent")
    assert offline("rlq", "--version").decode().strip() == f"Reliquary AI {info['CFBundleShortVersionString']}"
    assert offline("rlq-recover", "--version") == offline("rlq", "--version")


def vault_trial(app, work, saved=None):
    """Use the installed worker across launches with no checkout or shell environment."""
    profile = work / "profile"
    source = work / "Local model"
    vault = work / "Offline library"
    payload = PAYLOAD
    env = dict(HOME=str(work), RELIQUARY_HOME=str(profile), RELIQUARY_OFFLINE="1",
               RELIQUARY_LANGUAGE="en", PATH="/usr/bin:/bin")
    with subprocess.Popen(
        [app / "Contents/MacOS/gallery"], cwd="/", env=env,
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
    ) as worker:
        def send(op, **fields):
            print(json.dumps(dict(op=op, **fields)), file=worker.stdin, flush=True)
            while True:
                reply = json.loads(worker.stdout.readline())
                if "event" not in reply:
                    assert "result" in reply, (op, reply.get("error"))
                    return reply["result"]

        def apply(op, **fields):
            plan = send(op, **fields)
            assert plan["caller"] == "desktop" and plan["offline"] and not plan["network"]
            send("approve", hash=plan["plan_hash"])

        timer = threading.Timer(60, worker.kill)
        timer.start()
        try:
            if saved is None:
                assert not send("list")["drives"] and not profile.exists()
                apply("create", folder=str(work), name=vault.name)
                # The gallery refreshes its active drive after creation.
                assert send("list")["collection"]["id"]
                source.mkdir()
                original = source / "weights.bin"
                original.write_bytes(payload)
                apply("save", folder=str(source), name="cedar")
                assert original.read_bytes() == payload
                original.unlink()
                source.rmdir()
            collection = send("list")["collection"]
            drive = collection["id"]
            model, = collection["models"]
            identity = (drive, model["id"], model["content_id"])
            assert saved is None or identity == saved

            def verify(status):
                assert send("inspectall", drive=drive) == dict(vault_id=drive, checks=[
                    dict(model_id=model["id"], content_id=model["content_id"], status=status)
                ])
                check = subprocess.run(
                    ["/usr/bin/shasum", "-a", "256", "-c", "SHA256SUMS"],
                    cwd=copy.parent.parent, env=env, stdin=subprocess.DEVNULL,
                    capture_output=True, timeout=20,
                )
                assert check.returncode == int(status == "damaged")
                expected = b"OK" if status == "verified" else b"FAILED"
                assert b"weights.bin: " + expected in check.stdout

            copy, = vault.rglob("weights.bin")
            assert copy.read_bytes() == payload
            verify("verified")
            if saved is not None:
                plan = send("evidence", folder=str(work), model=model["id"])
                proof = Path(plan["destination"])
                assert proof.parent == work and plan["offline"] and not plan["network"]
                receipt = send("approve", hash=plan["plan_hash"], confirmation=str(proof))
                digest = receipt["identity_sha256"]
                assert digest == hashlib.sha256((proof / "identity.json").read_bytes()).hexdigest()
                copy.write_bytes(b"X" + payload[1:])
                verify("damaged")
            worker.stdin.close()
            assert worker.wait() == 0
            return identity if saved is None else (copy.parent.parent, proof, digest)
        finally:
            timer.cancel()
            if worker.poll() is None:
                worker.kill()


def check_recovery_resources(app, work):
    """All refusals must come from the host, even with the checkout available."""
    contents = app / "Contents"

    def check(expected, case):
        result = subprocess.run(
            [contents / "MacOS/ReliquaryGallery", "--check-resources"], cwd=REPO,
            env={"HOME": str(work), "RELIQUARY_OFFLINE": "1"},
            stdin=subprocess.DEVNULL, timeout=20, capture_output=True,
        )
        assert result.returncode == expected and not result.stdout, (case, result.returncode)

    for path in (contents / "MacOS/rlq-recover", contents / "Resources/locales/en/recovery.txt"):
        original = path.stat()
        with tempfile.TemporaryDirectory(dir=work) as scratch:
            # Keep the original executable inode untouched, including its code signature.
            saved = path.rename(Path(scratch) / path.name)
            try:
                check(1, (path.name, "missing"))
                shutil.copy2(saved, path)
                with path.open("r+b") as altered:
                    first = altered.read(1)
                    assert first
                    altered.seek(0)
                    altered.write(bytes([first[0] ^ 1]))
                check(1, (path.name, "changed"))
                path.unlink()
                shutil.copy2(saved, path)
                path.chmod(stat.S_IMODE(original.st_mode) | stat.S_IWGRP)
                check(1, (path.name, "group writable"))
                path.unlink()
                path.symlink_to(saved)
                check(1, (path.name, "symlink"))
                path.unlink()
                os.link(saved, path)
                assert path.stat().st_nlink == 2
                check(1, (path.name, "hardlink"))
            finally:
                path.unlink(missing_ok=True)
                saved.rename(path)
        assert path.stat().st_ino == original.st_ino and path.stat().st_nlink == 1
        check(0, (path.name, "restored"))


def retain_recovery(home, app):
    clean = home / "Separate recovery"
    clean.mkdir(mode=0o700)
    tool = clean / "rlq-recover"
    contents = app / "Contents"
    subprocess.run(
        ["/bin/cp", "-n", contents / "MacOS/rlq-recover",
         contents / "Resources/locales/en/recovery.txt", clean], check=True, timeout=20,
    )
    assert (clean / "recovery.txt").read_bytes() == (REPO / "locales/en/recovery.txt").read_bytes()
    return tool


def recover_detached(tool, app, work, sealed, proof, digest):
    clean = tool.parent
    model = sealed.rename(clean / "Detached")
    evidence = proof.rename(clean / "Evidence")
    before = snapshot(model), snapshot(evidence)
    dest = clean / "Recovered"
    profile = clean / "unused"
    policy = """(version 1)(allow default)(deny network*)
        (deny file-read* file-write* (subpath (param "APP"))
          (subpath (param "WORK")) (subpath (param "CHECKOUT")))"""

    def run(*args, code=0):
        result = subprocess.run(
            ["/usr/bin/sandbox-exec", "-D", f"APP={app}", "-D", f"WORK={work}",
             "-D", f"CHECKOUT={REPO}", "-p", policy, tool, "--json", *args],
            cwd=clean, env=dict(HOME=str(clean), RELIQUARY_HOME=str(profile),
                                RELIQUARY_OFFLINE="1", PATH="/usr/bin:/bin"),
            stdin=subprocess.DEVNULL, capture_output=True, timeout=45,
        )
        assert result.returncode == code, (result.returncode, result.stderr[-300:], result.stdout[:300])
        return json.loads(result.stdout)["error" if code else "data"]

    restore = ["restore", model, "--to", dest, "--evidence", evidence, "--identity-sha256"]
    assert run(*restore, "0" * 64, "--yes", code=6)["code"] == "DAMAGED"
    plan = run(*restore, digest, "--dry-run")
    assert plan["caller"] == "rlq-recover" and plan["offline"] and not plan["network"]
    assert not dest.exists()
    result = run(*restore, digest, "--yes")
    assert result["intact"] and result["reconstructed_blocks"] == 1
    assert (dest / "files/weights.bin").read_bytes() == PAYLOAD
    assert run("verify", dest, "--evidence", evidence, "--identity-sha256", digest)["intact"]
    assert not profile.exists() and before == (snapshot(model), snapshot(evidence))


def trial(home):
    apps = home / "Applications"
    apps.mkdir(mode=0o700)
    app = apps / APP
    work = home / "unrelated working directory"
    work.mkdir(mode=0o700)
    env = os.environ.copy()
    for key, leaf in (("CARGO_HOME", ".cargo"), ("RUSTUP_HOME", ".rustup")):
        env[key] = str(Path(env.get(key) or Path.home() / leaf).expanduser().resolve())
    env.update(HOME=str(home), CARGO_NET_OFFLINE="true")
    bins = [home / "bin", home / ".local/bin"]
    for folder in bins:
        folder.mkdir(mode=0o700, parents=True)
    env["PATH"] = os.pathsep.join([*map(str, bins), env["PATH"]])
    startup = home / ".zprofile"
    startup.write_text("# unchanged\n")

    def install(refuse=False):
        result = subprocess.run(
            [REPO / "desktop/run", "--install"], cwd=work, env=env,
            stdin=subprocess.DEVNULL, capture_output=True, timeout=900,
        )
        assert result.returncode == int(refuse), (result.returncode, result.stderr[-1200:])
        if refuse:
            assert APP.encode() in result.stderr, result.stderr[-500:]
        assert all(not list(folder.iterdir()) for folder in bins)
        assert startup.read_text() == "# unchanged\n"
        for name in (".zshrc", ".profile", ".bash_profile", ".bashrc"):
            assert not os.path.lexists(home / name)

    install()
    assert list(apps.iterdir()) == [app]
    before = snapshot(app)
    check_bundle(app, work)
    saved = vault_trial(app, work)
    install(refuse=True)
    assert snapshot(app) == before and list(apps.iterdir()) == [app]

    moved = home / "relocated" / APP
    moved.parent.mkdir(mode=0o700)
    app.rename(moved)
    check_bundle(moved, work)
    recovery = vault_trial(moved, work, saved)
    app.symlink_to(moved, target_is_directory=True)
    install(refuse=True)
    assert app.is_symlink() and app.readlink() == moved
    assert snapshot(moved) == before and list(apps.iterdir()) == [app]
    app.unlink()

    # A non-app collision and a directory writable by other users must
    # also stop before installation. Preserve both the file and its mode.
    app.write_bytes(b"private")
    original = snapshot(apps)
    install(refuse=True)
    assert snapshot(apps) == original
    app.unlink()
    apps.chmod(0o777)
    install(refuse=True)
    assert not list(apps.iterdir())
    apps.chmod(0o700)
    apps.rmdir()
    outside = home / "other directory"
    outside.mkdir(mode=0o700)
    (outside / "preserve").write_bytes(b"unchanged")
    original = snapshot(outside)
    apps.symlink_to(outside, target_is_directory=True)
    install(refuse=True)
    assert apps.is_symlink() and apps.readlink() == outside
    assert snapshot(outside) == original

    check_recovery_resources(moved, work)
    tool = retain_recovery(home, moved)
    # Use a unique private pasteboard, never the user's general clipboard.
    with tempfile.TemporaryDirectory(dir=home) as tmp:
        driver = Path(tmp) / "copy-test"
        subprocess.run(
            ["swiftc", "-module-cache-path", "target/swift-cache", "desktop/RecoveryCopy.swift",
             "tests/RecoveryCopyTest.swift", "-o", driver], cwd=REPO, check=True, timeout=180,
        )
        digests = [before[Path(name)][-1].hex() for name in (
            "Contents/MacOS/rlq-recover", "Contents/Resources/locales/en/recovery.txt")]
        subprocess.run([driver, tmp, tool.parent, *digests], check=True, timeout=30)

    # A damaged bundle must fail its resource check even when launched
    # from the checkout where the missing resource is available.
    script = moved / "Contents/Resources/desktop/gallery.mjs"
    script.unlink()
    broken = subprocess.run(
        [moved / "Contents/MacOS/ReliquaryGallery", "--check-resources"], cwd=REPO,
        env={"HOME": str(work), "RELIQUARY_OFFLINE": "1"},
        stdin=subprocess.DEVNULL, timeout=20, capture_output=True,
    )
    assert broken.returncode == 1 and not broken.stdout
    # Remove only the disposable installation before standalone recovery.
    shutil.rmtree(moved)
    recover_detached(tool, moved, work, *recovery)


if __name__ == "__main__":
    assert platform.system() == "Darwin"
    with tempfile.TemporaryDirectory() as temporary:
        trial(Path(temporary).resolve())
    print("Reliquary AI app installed and relocated in a disposable home. Collisions refused.")
