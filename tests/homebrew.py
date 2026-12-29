"""Install a digest-pinned private Mac rehearsal archive in a disposable Brew tree."""
from pathlib import Path
import argparse
import hashlib
import json
import os
import pwd
import platform
import shutil
import subprocess
import sys
import tarfile
import tempfile

sys.path.insert(0, str(Path("packaging").resolve()))
from brew_formula import formula, BINARIES, DOCUMENTS, TARGETS, VERSION

if not __debug__:
    raise RuntimeError("Run with Python assertions")


def contract():
    base = "https://example.invalid/downloads"
    records = {target: (f"{base}/{target}.tar.gz", hashlib.sha256(target.encode()).hexdigest())
               for target in TARGETS}
    ruby = formula(records)
    subprocess.run(["/usr/bin/ruby", "-c"], input=ruby, text=True, check=True)
    assert "libexec.install" in ruby and "bin.install" not in ruby
    for url, digest in records.values():
        assert ruby.count(url) == ruby.count(digest) == 1
    first, second, *_ = TARGETS
    for bad in (dict(), dict(list(records.items())[1:]), dict(records, unknown=("a","b")),
                {**records, first: records[second]},
                {**records, first: [records[first][0], records[second][1]]}):
        try:
            formula(bad)
        except ValueError:
            continue
        raise AssertionError("accepted incomplete target list")
    for url, digest in [(base+"/a.tar.gz", "x"*64), (base+"/#{exit}.tar.gz", "0"*64),
                        ("http://x/a.tar.gz", "0"*64), ("file:///tmp/f.tar.gz", "0"*64),
                        (base+"/../a.tar.gz", "0"*64), ("https://key@x/a.tar.gz", "0"*64)]:
        try:
            formula({**records, next(iter(records)): (url,digest)})
        except ValueError:
            continue
        raise AssertionError("accepted unsafe release input")


def install(root, source, pin, api):
    archive = root/"native.tar.gz"
    shutil.copyfile(source, archive)
    assert hashlib.file_digest(archive.open("rb"), "sha256").hexdigest() == pin
    target = {"arm64": "aarch64", "x86_64": "x86_64"}[platform.machine()] + "-apple-darwin"
    with tarfile.open(archive) as tar:
        assert sorted(tar.getnames()) == sorted(BINARIES + DOCUMENTS)
        assert all(member.isfile() for member in tar)
        assert json.load(tar.extractfile("provenance.json"))["target"] == target
        hashes = {name: hashlib.file_digest(tar.extractfile(name), "sha256").hexdigest()
                  for name in tar.getnames()}
    prefix = root/"brew"
    original = Path(shutil.which("brew")).resolve().parents[1]
    cellar = prefix/"Cellar"
    tap = prefix/"Library/Taps/private/homebrew-test/Formula"
    for folder in (prefix/"bin", cellar, tap, root/"tmp", root/"home", root/"logs", root/"cache"):
        folder.mkdir(parents=True, exist_ok=True)
    brew = prefix/"bin/brew"
    shutil.copy2(original/"bin/brew", brew)
    shutil.copytree(original/"Library/Homebrew", prefix/"Library/Homebrew", symlinks=True)
    name = "private/test/reliquary-ai"
    recipe = tap/"reliquary-ai.rb"
    recipe.write_text(formula({target:(archive.as_uri(),pin)},local_target=target))
    env = dict(XDG_CONFIG_HOME=str(root/"config"), HOME=str(root/"home"), TMPDIR=str(root/"tmp"), PATH="/usr/bin:/bin:/usr/sbin:/sbin",
               HOMEBREW_CACHE=str(root/"cache"), HOMEBREW_LOGS=str(root/"logs"),
               HOMEBREW_TEMP=str(root/"tmp"), HOMEBREW_NO_AUTO_UPDATE="1",
               HOMEBREW_NO_INSTALL_FROM_API="1", HOMEBREW_NO_ANALYTICS="1",
               HOMEBREW_NO_INSTALL_CLEANUP="1", HOMEBREW_NO_ENV_HINTS="1",
               HOMEBREW_NO_INSTALLED_DEPENDENTS_CHECK="1", HOMEBREW_NO_GITHUB_API="1",
               HOMEBREW_NO_BOOTSNAP="1", USER=pwd.getpwuid(os.getuid()).pw_name, LANG="en_US.UTF-8")

    def command(*args, reject_digest=False):
        result = subprocess.run([brew, *args], cwd=root, env=env, capture_output=True,
                                text=True, timeout=120, stdin=subprocess.DEVNULL)
        if reject_digest:
            assert result.returncode and pin in result.stderr and (
                "SHA256 mismatch" in result.stderr or "reports different checksum" in result.stderr
            ), result.stderr[-650:]
            return
        if result.returncode:
            raise RuntimeError((args, result.stdout[-500:], [s for s in result.stderr.splitlines() if "Could not determine home" not in s][:6]))
        return result.stdout.strip()

    assert Path(command("--prefix")) == prefix
    assert Path(command("--cellar")) == cellar
    assert Path(command("--repository")) == prefix
    print(command("--version"), flush=True)
    expected_store = root/"config/homebrew/trust.json"
    trust_path = command("ruby", "-e", 'require "trust"; puts Homebrew::Trust.trust_file')
    assert Path(trust_path).resolve() == expected_store
    command("trust", "--formula", name)
    assert expected_store.is_file()
    with archive.open("ab") as stream:
        stream.write(b"changed")
    command("fetch", "--formula", "--build-from-source", name, reject_digest=True)
    assert not (cellar/"reliquary-ai").exists()
    with archive.open("r+b") as stream:
        stream.truncate(archive.stat().st_size - len(b"changed"))
    assert hashlib.file_digest(archive.open("rb"), "sha256").hexdigest() == pin
    occupied = {}
    for command_name in BINARIES:
        path = prefix/"bin"/command_name
        path.write_text("occupied")
        path.chmod(0o755)
        occupied[path] = path.stat()
    if api:
        script = root/"exercise.rb"
        script.write_text("""
require "formulary"
f = Formulary.factory("private/test/reliquary-ai")
raise unless f.keg_only? && f.prefix.parent.parent == HOMEBREW_CELLAR
f.brew do |build|
  original = File.binread("provenance.json")
  wrong_host = JSON.parse(original)
  wrong_host["target"] = "other"
  wrong_hash = JSON.parse(original)
  wrong_hash.fetch("outputs")["rlq-recover"] = "0" * 64
  [wrong_host, wrong_hash].each do |bad|
    File.binwrite("provenance.json", JSON.generate(bad))
    begin
      build.install
    rescue RuntimeError
      raise if build.libexec.exist?
    else
      raise "unexpected acceptance"
    ensure
      File.binwrite("provenance.json", original)
    end
  end
  build.install
end
raise unless f.test_defined?
f.run_test
""")
        command("ruby", str(script))
    else:
        command("install", "--formula", "--build-from-source", name)
    package = cellar/"reliquary-ai"/VERSION
    assert not os.path.lexists(package/"bin")
    assert not os.path.lexists(package/"sbin")
    if not api:
        assert (prefix/"opt/reliquary-ai").resolve(strict=True) == package
    for filename, digest in hashes.items():
        installed = package/("libexec" if filename in BINARIES else "share/reliquary-ai")/filename
        assert not installed.is_symlink() and hashlib.file_digest(installed.open("rb"), "sha256").hexdigest() == digest
        if filename in BINARIES:
            version = subprocess.check_output([installed, "--version"], env={}, cwd=root, timeout=10)
            assert version.decode().strip() == f"Reliquary AI {VERSION}"
    if not api:
        command("test", name)
        command("uninstall", "--formula", name)
        assert not package.exists()
    for path, original_stat in occupied.items():
        assert os.path.samestat(path.lstat(), original_stat)
        assert path.stat().st_ctime_ns == original_stat.st_ctime_ns
        assert not path.is_symlink() and path.read_text() == "occupied"
    print("Formula API" if api else "Full install and uninstall", "file hashes, versions and collisions passed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--install", nargs=2, metavar=("HOST_ARCHIVE", "TRUSTED_SHA256"))
    parser.add_argument("--api", action="store_true")
    args = parser.parse_args()
    if args.api and not args.install:
        parser.error("--api requires --install")
    contract()
    if args.install:
        assert platform.system() == "Darwin"
        with tempfile.TemporaryDirectory(dir="/private/tmp", prefix="rlq-brew-") as tmp:
            install(Path(tmp), *args.install, args.api)
