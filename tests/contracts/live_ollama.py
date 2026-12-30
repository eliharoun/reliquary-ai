"""Opt-in signed Ollama smoke with test-generated weights and a private store."""
from contextlib import contextmanager
from hashlib import file_digest, sha256
import json
import os
from pathlib import Path
import signal
import socket
import subprocess
import time
from uuid import UUID

from contracts.ollama_import import BIN, DIGEST, REQUIREMENT

RUNNER = str(Path(BIN).with_name("llama-server"))
RUNNER_HASH = "3976db37fb4495d2523223e4d67129ddb240473a91c14a8fc0d31b2820cde2d5"
PORT = 11434
ADDRESS = f"127.0.0.1:{PORT}"


def verify():
    subprocess.run(["/usr/bin/codesign", "--verify", "--deep", "--strict", "/Applications/Ollama.app"],
                   check=True, timeout=30)
    for binary, digest in ((BIN, DIGEST), (RUNNER, RUNNER_HASH)):
        if sha256(Path(binary).read_bytes()).hexdigest() != digest:
            raise RuntimeError("Unknown Ollama executable")
        subprocess.run(["/usr/bin/codesign", "--verify", "--strict", "-R=" + REQUIREMENT, binary],
                       check=True, timeout=15)


def own(server):
    for _ in range(60):
        if server.poll() is not None:
            raise RuntimeError("Private provider exited")
        listener = subprocess.run(
            ["/usr/sbin/lsof", "-nP", "-iTCP:" + str(PORT), "-sTCP:LISTEN", "-Fpn"],
            capture_output=True, text=True, timeout=5)
        if listener.stdout:
            rows = listener.stdout.splitlines()
            if (listener.returncode or len(rows) != 3 or rows[0] != f"p{server.pid}"
                    or not rows[1].startswith("f") or rows[2] != "n" + ADDRESS):
                raise RuntimeError("Unexpected provider listener")
            return
        time.sleep(.1)
    raise TimeoutError("No private provider listener")


def fingerprint(data):
    if isinstance(data, Path):
        with data.open("rb") as file:
            return file_digest(file, "sha256").hexdigest(), data.stat().st_size
    return sha256(data).hexdigest(), len(data)


def import_copy(root, vault, models, model, data, server, *, by_id=False):
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root / "state"))
    def cli(*flags):
        result = subprocess.run(["target/debug/rlq", "--json", "--vault", vault, *flags,
                                 "import-ollama", model if by_id else "sample", "--provider-folder", models],
                                env=env, capture_output=True, timeout=300)
        assert result.returncode == 0, (result.returncode, result.stdout[:280])
        return json.loads(result.stdout)["data"]
    plan = cli("--dry-run")
    tag = "reliquary/" + plan["plan_id"]
    digest, size = fingerprint(data)
    assert plan["input"]["model"] == model and plan["destination"] == ADDRESS + "/" + tag
    assert plan["files"] == [dict(path="weights.gguf", size=size, sha256=digest)]
    saved = root / ("second-review.json" if by_id else "review.json")
    saved.write_text(json.dumps(plan))
    own(server)
    receipt = cli("--apply-plan", saved, "--yes")
    assert receipt["ollama_tag"] == tag
    item = "manifests/registry.ollama.ai/" + tag + "/latest"
    layer, = [row for row in json.loads((models / item).read_bytes())["layers"]
              if row["mediaType"] == "application/vnd.ollama.image.model"]
    assert layer["digest"] == "sha256:" + digest and layer["size"] == size
    assert fingerprint(models / "blobs" / ("sha256-" + digest)) == (digest, size)
    print("Signed provider imported the reviewed GGUF into an isolated store", flush=True)
    return item


def second_archive(root, vault, model):
    from contracts.tiny_llama import gguf
    data = gguf("B")
    if sha256(data).hexdigest() != "f936470313e80bb347382b332dc65d03fc6137d4dc453c050ae0b965532de66b":
        raise RuntimeError("Unexpected second synthetic model")
    folder = root / "second"
    folder.mkdir(mode=0o700)
    file = folder / "tiny-b-F32.gguf"
    file.write_bytes(data)
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root / "state"), RELIQUARY_OFFLINE="1")
    result = subprocess.run(["target/debug/rlq", "--json", "--vault", vault, "add", folder,
                             "--source", "folder-chat", "--yes"], env=env,
                            stdin=subprocess.DEVNULL, capture_output=True, timeout=60)
    assert result.returncode == 0, (result.returncode, result.stdout[:280])
    second = json.loads(result.stdout)["data"]["model_id"]
    assert UUID(second).version == 7 and str(UUID(second)) == second and second != model
    archived, = vault.glob("models/*/*/files/" + file.name)
    assert not archived.samefile(file) and archived.read_bytes() == file.read_bytes() == data
    return second, data, archived


def server_environment(home, models, *, cpu_trial):
    env = dict(HOME=str(home), TMPDIR=str(home), PATH="/usr/bin:/bin",
               OLLAMA_NO_CLOUD="1", OLLAMA_NOPRUNE="1", OLLAMA_MODELS=str(models),
               OLLAMA_HOST=ADDRESS, OLLAMA_NUM_PARALLEL="1", OLLAMA_MAX_LOADED_MODELS="1")
    if cpu_trial:
        env["GGML_METAL_DEVICES"] = "0"
        # The runner can otherwise retain copies of prior prompt states
        # independently of the current 4096-token context.
        env["LLAMA_ARG_CACHE_RAM"] = "0"
    return env


def require_free_port():
    # An early check can avoid a large download. It never reserves the port.
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", PORT))


@contextmanager
def isolated_server(home, *, cpu_trial=False):
    if not __debug__:
        raise RuntimeError("Smoke checks require assertions")
    verify()
    require_free_port()
    home.mkdir(mode=0o700)
    models = home / "models"
    models.mkdir(mode=0o700)
    env = server_environment(home, models, cpu_trial=cpu_trial)
    # The provider selects an ephemeral loopback port for its child runner.
    policy = """(version 1)
(allow default)
(deny network-outbound network-inbound network-bind)
(allow network-bind network-inbound (local ip "localhost:*"))
(allow network-outbound (remote ip "localhost:*"))
(deny file-write* (subpath "/"))
(allow file-write* (subpath (param "HOME")) (literal "/dev/null"))
(deny file-read-data (subpath "/Users") (subpath "/Volumes") (subpath "/private/var/root"))
(deny mach-lookup (global-name "com.apple.securityd") (global-name "com.apple.secd"))
(deny process-exec)
(allow process-exec (literal (param "BIN")) (literal (param "RUNNER")))
"""
    if cpu_trial:
        policy += """(deny iokit-open)
(deny file-read-data (subpath (param "TRIAL")))
(allow file-read-data (subpath (param "HOME")))
"""
    cmd = ["/usr/bin/sandbox-exec", "-D", "BIN=" + BIN, "-D", "RUNNER=" + RUNNER, "-D", "HOME=" + str(home),
           "-D", "TRIAL=" + str(home.parent), "-p", policy, BIN, "serve"]
    with subprocess.Popen(cmd, cwd=home, env=env, stdin=subprocess.DEVNULL,
                          stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True) as server:
        try:
            own(server)
            yield models, server
        finally:
            try:
                if server.poll() is None:
                    os.killpg(server.pid, signal.SIGTERM)
                server.wait(timeout=8)
            except subprocess.TimeoutExpired:
                os.killpg(server.pid, signal.SIGKILL)
                server.wait(timeout=5)
            except ProcessLookupError:
                server.wait(timeout=5)
    verify()


def cli_memory(root, vault, models, model, item, server, *, context=512):
    """Check one verified import inside the caller's disposable isolated_server."""
    from cli_memory import terminal
    from contracts.live_switch import children, exited, runner, snapshot
    from contracts.switch_gallery import LIMIT, SwitchingGallery, identifier

    observer = SwitchingGallery(root, vault, models, server, own)
    operation = identifier(item.split("/")[-2])
    assert identifier(model) != operation
    assert item == f"manifests/registry.ollama.ai/reliquary/{operation}/latest"
    manifest = models / item
    assert manifest.resolve(strict=True).is_relative_to(models.resolve(strict=True))
    roots = (observer.state, vault, models)
    before = snapshot(roots)
    with manifest.open("rb") as source:
        data = source.read(LIMIT + 1)
    assert 0 < len(data) <= LIMIT
    tag = f"reliquary/{operation}:latest"
    row = dict(name=tag, digest=sha256(data).hexdigest(), context_length=context)

    def idle():
        assert observer._inventory("/api/ps") == [] and not children(server)

    def loaded():
        current, = observer._inventory("/api/ps")
        assert current["model"] == current["name"] == tag
        assert current["digest"] == row["digest"] and current["context_length"] == context

    idle()
    terminal(root, vault, models, model, item, row, "check", idle, observed=None)
    idle()
    terminal(root, vault, models, model, item, row, "load", idle, timeout=180, find_copy=True)
    loaded()
    pid = runner(server)
    terminal(root, vault, models, model, item, dict(row, context_length=256), "check",
             loaded, observed=context, find_copy=True)
    loaded()
    assert runner(server) == pid and snapshot(roots) == before
    print("Terminal inventory confirmed absence and a different live context without changing residency", flush=True)
    terminal(root, vault, models, model, item, row, "unload", loaded, timeout=180, find_copy=True)
    exited(server, pid)
    idle()
    assert snapshot(roots) == before
    print("Terminal load, exact residency and runner exit verified with unchanged files", flush=True)


def exercise(root, vault, model, name, data):
    if sha256(data).hexdigest() != "1d1bb7c3399aa31f54284aa4d68bba1ffe42f5e924e1e49d2841bbf3c90f3d42":
        raise RuntimeError("Expected only the deterministic test model")
    if not __debug__:
        raise RuntimeError("Smoke checks require assertions")
    verify()
    from gallery_host import compile_host
    compile_host(root, {})
    source, = vault.glob("models/*/*/files/" + name)
    originals = [(source, source.stat(), data)]
    assert source.read_bytes() == data
    with isolated_server(root / "private-provider") as (models, server):
        item = import_copy(root, vault, models, model, data, server)
        cli_memory(root, vault, models, model, item, server)
        from contracts.live_gallery import exercise as gallery
        own(server)
        gallery(root, vault, models, PORT, model, item, server, own)
        if os.environ.get("RLQ_LIVE_SWITCH") == "1":
            from contracts.live_switch import exercise as switch
            own(server)
            second_model, second_data, second_source = second_archive(root, vault, model)
            originals.append((second_source, second_source.stat(), second_data))
            own(server)
            second_item = import_copy(root, vault, models, second_model, second_data, server, by_id=True)
            assert second_item != item
            own(server)
            switch(root, vault, models, server, own, [(model, item), (second_model, second_item)])
            own(server)
    for path, original, weights in originals:
        assert path.stat() == original and path.read_bytes() == weights
    assert not list((root / "state").glob("session-*"))
    print("Original weight and provider executable unchanged, private session closed")
