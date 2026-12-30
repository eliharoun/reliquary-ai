"""Select an Ollama receipt in a local library without contacting a service."""
from pathlib import Path
import subprocess
import tempfile

from gallery_finish import cli, environment
from gallery_host import compile_host
from gallery_loaded import write_loaded_ollama
from local_chat import weights


def exercise(root):
    fixture = root / "fixture"
    fixture.mkdir()
    cli(fixture, "vault", "create", "--yes")
    source = fixture / "sample"
    source.mkdir()
    data = weights()
    (source / "model.gguf").write_bytes(data)
    model = cli(fixture, "add", source, "--source", "folder-chat", "--yes")["model_id"]
    store = fixture / "library"
    store.mkdir(mode=0o700)
    # The first row is a valid different import. Renumbering filtered rows
    # would compare against that row instead of the selected one.
    write_loaded_ollama(store, "0193a000-1111-7000-8000-1111ccdd1234", weights("other"))
    target = write_loaded_ollama(store, "0193a000-1111-7000-8000-1111ccdd5678", data)
    compile_host(root, {})

    def snapshot():
        return {p: (p.stat().st_ino, p.stat().st_mtime_ns) for p in fixture.rglob("*")}

    def check(expected):
        before = snapshot()
        subprocess.run([root / "preview", root, "--provider-search", store, model, expected],
                       env=environment(fixture), stdin=subprocess.DEVNULL, check=True, timeout=90)
        assert snapshot() == before

    check(target["name"])
    # Two claims to the same blob require selection. A damaged second
    # manifest must not turn the remaining hint into an automatic choice.
    other = store / "manifests/registry.ollama.ai/reliquary/0193a000-1111-7000-8000-1111ccdd1234/latest"
    candidate = store / "manifests/registry.ollama.ai" / target["name"].removesuffix(":latest") / "latest"
    other.write_bytes(candidate.read_bytes())
    check("ambiguous")
    other.write_bytes(b"{}")
    check("partial")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve())
