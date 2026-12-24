"""Owner-approved exceptions must stay scoped to the named graph and version."""
from pathlib import Path
import subprocess
import tomllib


def check():
    root = tomllib.loads(Path("deny.toml").read_text())
    assert root["licenses"]["exceptions"] == [
        dict(name="webpki-root-certs", version="=1.0.12", allow=["CDLA-Permissive-2.0"])]
    assert not {"NCSA", "CDLA-Permissive-2.0"}.intersection(root["licenses"]["allow"])
    fuzz = tomllib.loads(Path("fuzz/deny.toml").read_text())
    assert fuzz["licenses"].pop("exceptions") == [
        dict(name="libfuzzer-sys", version="=0.4.13", allow=["NCSA"])]
    root["licenses"].pop("exceptions")
    assert fuzz == root
    for manifest in ("Cargo.toml", "tests/baseline/Cargo.toml"):
        graph = subprocess.check_output(["cargo", "tree", "--manifest-path", manifest,
            "--offline", "--locked", "--prefix", "none", "--target", "all", "--all-features"],
            text=True)
        assert "libfuzzer-sys " not in graph
        if "webpki-root-certs " not in graph:
            continue
        for target in ("x86_64-pc-windows-msvc", "x86_64-apple-darwin", "aarch64-apple-darwin",
                       "x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu"):
            native = subprocess.check_output(["cargo", "tree", "--manifest-path", manifest,
                "--offline", "--locked", "--target", target, "--all-features"], text=True)
            assert "webpki-root-certs " not in native, target


if __name__ == "__main__":
    check()
