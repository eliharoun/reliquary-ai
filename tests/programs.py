"""Read-only, signed portable file checks with ephemeral, independent test keys."""
import base64
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import tomllib

from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

TARGETS = ("x86_64-pc-windows-msvc", "aarch64-apple-darwin", "x86_64-apple-darwin",
           "aarch64-unknown-linux-musl", "x86_64-unknown-linux-musl")
SCRIPTS = ("Start on Windows.cmd", "Start on Mac.command", "start-on-linux.sh")
DOMAIN = b"Reliquary-ai portable programs v1\n"


def exercise(root):
    drive, records = root/"drive=one", root/"records"
    drive.mkdir()
    records.mkdir()
    for name in SCRIPTS:
        (drive/name).write_bytes((Path("packaging/launchers")/name).read_bytes())
    for target in TARGETS:
        directory = drive/"reliquary"/target
        directory.mkdir(parents=True)
        filename = "reliquary.exe" if "windows" in target else "reliquary"
        (directory/filename).write_bytes(b"non-executable fixture " + target.encode())
    files = [p for p in drive.rglob("*") if p.is_file()]
    inventory = {p.relative_to(drive).as_posix(): dict(size=p.stat().st_size,
                 sha256=hashlib.sha256(p.read_bytes()).hexdigest()) for p in files}
    release = tomllib.loads(Path("Cargo.toml").read_text())["workspace"]["package"]["version"]
    raw = json.dumps(dict(version=1, release=release, files=inventory), sort_keys=True).encode()
    key = Ed25519PrivateKey.generate()
    public = "ed25519:" + base64.b64encode(key.public_key().public_bytes_raw()).decode()
    manifest = records/"programs.json"
    proof = records/"programs.sig"

    def sign(data, domain=DOMAIN):
        manifest.write_bytes(data)
        proof.write_bytes(base64.b64encode(key.sign(domain+data)))

    def check(ok=False, signer=public, source=records, extra=(), plain=False):
        args = ["target/debug/rlq", "--vault", drive, "verify-programs", "--from", source,
                "--verify-key", signer, *extra]
        if not plain:
            args.append("--json")
        result = subprocess.run(args, capture_output=True, timeout=5,
                                env=dict(HOME=str(root), RELIQUARY_OFFLINE="1",
                                         RELIQUARY_HOME=str(root/"profile")))
        assert (result.returncode == 0) == ok, result
        assert not (root/"profile").exists() and not (drive/".reliquary").exists()
        assert bytes(root) not in result.stdout and public.encode() not in result.stdout
        if plain:
            assert b"signature" in result.stdout.lower() and b"startup" in result.stdout.lower()
        else:
            report = json.loads(result.stdout)
            assert report["ok"] == ok and report["action"] == "programs.verify", report
            if ok:
                assert report["data"]["programs_sha256"] == hashlib.sha256(raw).hexdigest()
                assert report["data"]["files_checked"] == 8
                assert report["warnings"]
            return report

    sign(raw)
    check(True)
    check(True, plain=True)
    if os.name == "posix" and os.geteuid() != 0:
        mode = proof.stat().st_mode
        try:
            proof.chmod(0)
            assert check()["error"]["code"] == "CHECK_INCOMPLETE"
        finally:
            proof.chmod(mode)
        check(True)
    check(signer="ed25519:" + base64.b64encode(Ed25519PrivateKey.generate().public_key().public_bytes_raw()).decode())
    check(source=drive)
    check(extra=("--yes",))
    sign(raw, b"Reliquary-ai recovery kit v1\n")
    assert check()["error"]["code"] == "IDENTITY_UNCONFIRMED"
    for invalid in (raw.replace(b'{"files":', b'{"files": {}, "files":'),
                    raw.replace(json.dumps(release).encode(), b'"different"'),
                    raw.replace(b'start-on-linux.sh', b'../start-on-linux.sh'),
                    raw.replace(b'"size": ', b'"extra": 1, "size": '),
                    b"x"*65537):
        sign(invalid)
        check()
    sign(raw)
    for path in [*files, manifest, proof]:
        old = path.read_bytes()
        path.write_bytes(bytes([old[0] ^ 1])+old[1:])
        check()
        path.unlink()
        check()
        saved = root/"held"
        saved.write_bytes(old)
        path.symlink_to(saved)
        check()
        path.unlink()
        path.hardlink_to(saved)
        check()
        saved.unlink()
    for parent in (drive/"reliquary", directory):
        extra = parent/"extra.dll"
        extra.write_bytes(b"extra")
        check()
        extra.unlink()
    check(True)


with tempfile.TemporaryDirectory() as tmp:
    exercise(Path(tmp).resolve())
print("Portable signature, inventory, path, substitution and no-write checks passed")
