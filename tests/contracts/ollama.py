"""Isolated installed-provider contract check. Uses only synthetic bytes."""
import hashlib
import json
from pathlib import Path
import socket
import subprocess
import tempfile
import time
import http.client


def probe(base):
    models = base / "models"
    manifest = models / "manifests/registry.ollama.ai/library/rlq-fixture/latest"
    manifest.parent.mkdir(parents=True)
    blobs = models / "blobs"
    blobs.mkdir()

    def blob(data, media):
        digest = hashlib.sha256(data).hexdigest()
        (blobs / ("sha256-" + digest)).write_bytes(data)
        return dict(mediaType=media, size=len(data), digest="sha256:" + digest)

    config = blob(b'{"model_format":"gguf","model_family":"fixture"}',
                  "application/vnd.docker.container.image.v1+json")
    layer = blob(b"synthetic", "application/vnd.ollama.image.model")
    manifest.write_text(json.dumps(dict(schemaVersion=2, config=config, layers=[layer],
                            mediaType="application/vnd.docker.distribution.manifest.v2+json")))

    def snapshot():
        return {p: p.read_bytes() for p in models.rglob("*") if p.is_file()}

    before = snapshot()
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    env = dict(PATH="/usr/bin:/bin", HOME=str(base), OLLAMA_NO_CLOUD="1",
               OLLAMA_NOPRUNE="1", OLLAMA_MODELS=str(models),
               OLLAMA_HOST=f"127.0.0.1:{port}")
    help_text = subprocess.check_output(["/usr/local/bin/ollama","create","--help"],
                                        env=env,timeout=10,text=True)
    assert "ollama create MODEL" in help_text and "-f, --file" in help_text
    with subprocess.Popen(["/usr/local/bin/ollama", "serve"], env=env,
                          stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL) as proc:
        try:
            for _ in range(50):
                assert proc.poll() is None
                conn = http.client.HTTPConnection("127.0.0.1", port, timeout=30)
                try:
                    conn.request("GET", "/api/tags")
                    tags = json.loads(conn.getresponse().read(65536))
                    assert any(m["name"] == "rlq-fixture:latest" for m in tags["models"])
                    conn.request("GET", "/api/version")
                    version = json.loads(conn.getresponse().read(4096))["version"]
                    assert all(n.isdigit() for n in version.split("."))
                    print("Ollama",version)
                    break
                except ConnectionRefusedError:
                    time.sleep(.1)
                finally:
                    conn.close()
            else:
                raise TimeoutError()
        finally:
            proc.terminate()
            proc.wait(timeout=5)
    assert before == snapshot()
    binary = Path("target/debug/rlq").resolve()
    env.update(RELIQUARY_OFFLINE="1", RELIQUARY_HOME=str(base/"records"),
               RELIQUARY_VAULT=str(base/"drive"))

    def cli(*args):
        r = subprocess.run([binary, "--json", *args], env=env,
                           check=True, capture_output=True, timeout=120)
        return json.loads(r.stdout)["data"]

    candidates = cli("add", "--source", "ollama", "--discover")["candidates"]
    item = manifest.relative_to(models).as_posix()
    assert any(c["item"] == item and c["folder"] == str(models) for c in candidates)
    cli("vault", "create", "--yes")
    args = ["add", models, "--source", "ollama", "--item", item, "--name", "trial"]
    plan = cli(*args, "--dry-run")
    assert plan["offline"] and not plan["network"]
    preview = base/"plan.json"
    preview.write_text(json.dumps(plan))
    result = cli("--apply-plan", preview, "--yes", *args)
    assert cli("check", result["model_id"], "--no-repair")["intact"]
    assert before == snapshot()
    print("Isolated Ollama tags, discovery, pinned copy and offline check passed")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as temp:
        probe(Path(temp).resolve())
