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


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as temp:
        probe(Path(temp).resolve())
