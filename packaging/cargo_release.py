"""Create a separate, publication-disabled Cargo packaging workspace."""
from pathlib import Path
import hashlib
import json
import os
import re
import shutil
import subprocess
import tarfile
import tomllib

ROOT = Path(__file__).resolve().parents[1]
VERSION = tomllib.loads((ROOT/"Cargo.toml").read_text())["workspace"]["package"]["version"]
PACKAGES = {f"rlq-{name}": f"rlq-{name}" for name in ("model", "repair", "vault", "fit", "source", "engine", "actions")}
PACKAGES["rlq-cli"] = "reliquary-ai"
ASSETS = {
    "rlq-actions": ("crates/rlq-actions/chat/index.html", "crates/rlq-actions/chat/chat.js",
                    "crates/rlq-actions/chat/chat.css", "data/licences.toml", "data/models.toml", "data/helpers.json", "evals/ask/v1.yaml",
                    "locales/en/bootstrap.ftl", "locales/en-XA/bootstrap.ftl",
                    "locales/en/drill.txt", "locales/en/drill-next.txt",
                    "locales/en/comparison.json", "locales/en/diagnostic.json",
                    "locales/en/quantize.json", "locales/en/serving.json",
                    "locales/en/vault-chat.json"),
    "rlq-engine": ("locales/en/gateway.ftl", "tests/contracts/llama-2026-12-25.json"),
    "rlq-vault": ("locales/en/archive.ftl", "locales/en/recovery.txt", "locales/en/verify-windows.txt",
                  "docs/repair-vectors.json",
                  "fuzz/seeds/record"),
}


def stage(dest):
    dest.mkdir(mode=0o700)
    tracked = set(subprocess.check_output(["git", "ls-files", "-z"], cwd=ROOT).decode().split("\0"))
    def copy(name, base):
        source = ROOT/name
        if name not in tracked or not source.is_file() or source.resolve() != source:
            raise ValueError(name)
        path = base/name
        path.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source, path)
    for file in ("Cargo.toml", "rust-toolchain.toml"):
        copy(file, dest)
    lock = (ROOT/"Cargo.lock").read_text()
    lock = re.sub(r'\[\[package\]\]\nname = "rlq-agent"\n.*?\n\n', '', lock, flags=re.S)
    (dest/"Cargo.lock").write_text(lock.replace('name = "rlq-cli"', 'name = "reliquary-ai"'))
    for old, new in PACKAGES.items():
        relative = f"crates/{old}"
        package = dest if old == "rlq-cli" else dest/relative
        if package != dest:
            package.mkdir(parents=True)
        for file in ("LICENSE","SECURITY.md","README.md", *ASSETS.get(old, ())):
            copy(file, package)
        for file in sorted(tracked):
            if file.startswith(relative+"/src/"):
                copy(file, package)
        manifest = (ROOT/relative/"Cargo.toml").read_text()
        description = json.loads((ROOT/"locales/en/homebrew.json").read_text())["description"]
        manifest = manifest.replace(f'name = "{old}"', f'name = "{new}"\ndescription = {json.dumps(description)}')
        manifest = re.sub(r'\{\s*path\s*=\s*"(\.\./rlq-[a-z]+)"\s*\}',
                          lambda m: '{ path = "'+m[1]+'", version = "='+VERSION+'" }', manifest)
        # Preserve byte-identical sources, including every relative include path.
        manifest += f'\n[lib]\nname = "{old.replace("-", "_")}"\npath = "{relative}/src/lib.rs"\n'
        if old == "rlq-cli":
            # Cargo carries release settings into a registry archive only
            # when they belong to the packaged manifest itself.
            members = [f"crates/{name}" for name in PACKAGES if name != old]
            root = (dest/"Cargo.toml").read_text().replace('["crates/*"]',json.dumps(members))
            manifest = manifest.replace('"../rlq-actions"', '"crates/rlq-actions"')
            manifest = manifest.replace('[features]', '[features]\nrecovery-tool = []')
            manifest = root + "\n" + manifest
            for binary in ("rlq", "reliquary", "rlq-recover"):
                manifest += f'\n[[bin]]\nname = "{binary}"\npath = "{relative}/src/bin/{binary}.rs"\n'
            manifest += 'required-features = ["recovery-tool"]\n'
        (package/"Cargo.toml").write_text(manifest)


def package_all(work):
    work.mkdir(mode=0o700)
    src = work/"source"
    stage(src)
    env = dict(os.environ, CARGO_NET_OFFLINE="true", CARGO_INCREMENTAL="0",
               CARGO_TARGET_DIR=str(work/"build"), CARGO_PROFILE_DEV_DEBUG="0")
    for key in list(env):
        if key.startswith(("CARGO_REGISTRIES_", "CARGO_PROFILE_RELEASE_")) or key in ("CARGO_REGISTRY_TOKEN","CARGO_ENCODED_RUSTFLAGS",
                "RUSTC_WRAPPER","RUSTC_WORKSPACE_WRAPPER","RUSTFLAGS"):
            env.pop(key)
    if tomllib.loads((src/"Cargo.toml").read_text())["workspace"]["package"]["publish"] is not False:
        raise ValueError("requires a private workspace")
    config = work/"sources.toml"
    vendor = work/"vendor"
    with config.open("xb") as stream:
        subprocess.run(["cargo", "vendor", "--locked", "--offline", vendor],
                       cwd=src, env=env, check=True, stdout=stream)
    env["CARGO_HOME"] = str(work/"empty-home")
    archives = work/"build/package"
    for name in PACKAGES.values():
        subprocess.run(["cargo","--config", config, "package", "--frozen",
                        "-p", name], cwd=src, env=env, check=True)
        archive = archives/f"{name}-{VERSION}.crate"
        folder = vendor/archive.stem
        files = {}
        with tarfile.open(archive) as package:
            for member in package:
                path = Path(member.name)
                if (not member.isfile() or not member.name.startswith(archive.stem+"/")
                        or ".." in path.parts or path.is_absolute()):
                    raise ValueError(member.name)
                dest = vendor/path
                dest.parent.mkdir(parents=True, exist_ok=True)
                content = package.extractfile(member).read()
                with dest.open("xb") as stream:
                    stream.write(content)
                files[str(dest.relative_to(folder))] = hashlib.sha256(content).hexdigest()
        checksums = {"files":files, "package":hashlib.sha256(archive.read_bytes()).hexdigest()}
        with (folder/".cargo-checksum.json").open("x") as stream:
            json.dump(checksums, stream)
    return env


if __name__ == "__main__":
    import argparse
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("new_directory", type=Path)
    package_all(parser.parse_args().new_directory.absolute())
