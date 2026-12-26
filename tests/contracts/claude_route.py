"""Opt-in Messages wire test through the Rust gateway. No tools or inference."""
from contextlib import contextmanager
import os
from pathlib import Path
import socket
import subprocess
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from fit import shard


def exercise(root, product, client):
    src = root / "sample"
    src.mkdir()
    for i in range(2):
        (src / f"model-0000{i+1}-of-00002.gguf").write_bytes(shard(i))
    product("add", src, "--yes")
    with gateway(root, "claude") as (number, token):
        port = int(number)
        route = product("serve", "sample", "--for", "claude-code", "--port",
                        number, "--dry-run")["routing"]
        env = dict(route["child_environment"])
        assert env["ANTHROPIC_BASE_URL"] == f"http://127.0.0.1:{port}"
        env[route["credential_variable"]] = token
        assert route["arguments"] == ["--tools", "", "--strict-mcp-config",
                                      "--disable-slash-commands", "--setting-sources", ""]
        answer = client(*route["arguments"], "--print", "--no-session-persistence",
                        "Return the fixture marker.",
                        extra=env, port=port)
        assert answer.strip() == "synthetic-route-ok"
    print("Signed Claude Code streamed a synthetic reply through the local gateway")


@contextmanager
def gateway(root, name):
    command = ["cargo", "test", "--offline", "--locked", "-p", "rlq-engine",
               "--features", "gateway-http", "gateway::http::client_fixture::" + name,
               "--", "--ignored", "--exact"]
    with socket.socket(socket.AF_UNIX) as channel:
        path = str(root / "ready")
        channel.bind(path)
        channel.listen(1)
        channel.settimeout(90)
        with subprocess.Popen(command, env=dict(os.environ, RLQ_TEST_CHANNEL=path)) as server:
            try:
                conn, _ = channel.accept()
                with conn, conn.makefile("rb") as reader:
                    conn.settimeout(5)
                    number, token = reader.readline(96).decode("ascii").split()
                port = int(number)
                assert 0 < port < 65536 and len(token) == 64
                yield number, token
                assert server.wait(timeout=5) == 0
            finally:
                if server.poll() is None:
                    server.terminate()
