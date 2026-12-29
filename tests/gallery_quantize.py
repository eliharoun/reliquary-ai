"""Real Mac window, inert tool files, synthetic GGUF and an isolated vault."""
from hashlib import sha256
import json
import os
from pathlib import Path
import subprocess
import tempfile

from gallery_finish import cli, environment
from gallery_host import compile_host
from gallery_output import fixture_key
from runtime_selection import signed_tools


def originals_snapshot(root):
    return {p: (p.stat().st_mtime_ns, p.stat().st_mode,
                sha256(p.read_bytes()).digest() if p.is_file() else None)
            for p in root.rglob("*")}


def review_quantizer(root, output, fixture, model, private_matrix, expected, env):
    _, sign, key = fixture_key()
    install, platform_id, _ = signed_tools(fixture, lambda *args: cli(fixture, *args), key, sign)
    release = "v1.9.0"
    install(release, "13.3")
    for cached in (False, True):
        if cached:
            cli(fixture, "engines", "cache", release, platform_id, "--verify-key", key, "--yes")
        before = originals_snapshot(fixture)
        details = dict(key=key, model=model, version=release, target=platform_id, cached=cached,
                       modelDigest=expected["modelDigest"], matrixDigest=expected["matrixDigest"])
        subprocess.run(
            [str(root / "preview"), str(output), "--quantizer-cache", json.dumps(details)],
            env={**env, **environment(fixture), **({"RLQ_TEST_MATRIX": str(private_matrix)} if cached else {})}, timeout=90, check=True,
        )
        assert originals_snapshot(fixture) == before


if __name__ == "__main__":
    from shrink import gguf
    from imatrix import matrix

    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp).resolve()
        fixture = root / "shrink-output"
        fixture.mkdir()
        output = root / "screens"
        output.mkdir()
        env = dict(os.environ, **environment(fixture))
        compile_host(root, env)
        cli(fixture, "vault", "create", "--yes")
        parent = fixture / "parent"
        parent.mkdir()
        weights = gguf("weights", attention=True, shape=(64, 1), token="one")
        (parent/"weights.gguf").write_bytes(weights)
        (parent/"LICENSE").write_bytes(b"licence")
        (parent/"README.md").write_bytes(b"card")
        private_matrix = fixture / "candidate-matrix"
        private_matrix.mkdir()
        calibration = matrix()
        (private_matrix/"imatrix.gguf").write_bytes(calibration)
        model = cli(fixture, "add", parent, "--yes")["model_id"]
        expected = dict(modelDigest=sha256(weights).hexdigest(), matrixDigest=sha256(calibration).hexdigest())
        review_quantizer(root, output, fixture, model, private_matrix, expected, env)
