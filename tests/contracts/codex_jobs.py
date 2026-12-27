"""Opt-in offline macOS Codex app-server integration. No inference or accounts."""

import json
import os
from pathlib import Path
import select
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import delegation  # noqa: E402

CLI = Path("target/debug/rlq").resolve(strict=True)
CODEX = Path("/opt/homebrew/bin/codex").resolve(strict=True)
REQUIREMENT = (
    'anchor apple generic and identifier "codex" and certificate leaf[subject.OU] = "2DC432GLL2"'
)
POLICY = """(version 1)
(allow default)
(deny network-outbound network-inbound network-bind)
(deny file-read-data (subpath "/Users") (subpath "/Volumes") (subpath "/private/var/root"))
(allow file-read* file-map-executable (literal (param "CLI")))
(deny file-write* (subpath "/"))
(allow file-write* (subpath (param "ROOT")) (subpath "/dev"))
(deny mach-lookup (global-name "com.apple.securityd") (global-name "com.apple.securityd.xpc") (global-name "com.apple.secd") (global-name "com.apple.security.agent"))
(deny process-exec)
(allow process-exec (literal (param "BIN")) (literal (param "CLI")))
"""


def exercise(root, level, origin=None):
    cli, policy = CLI, POLICY
    if origin is not None:
        import agent_save as hub
        server, ca = origin
        cli = hub.BIN.resolve(strict=True)
        delegation.BIN = cli
        policy += f'(allow network-outbound (remote ip "localhost:{int(server.server_port)}"))'
    home, work, vault, profile = (root / name for name in ("home", "work", "drive", "cx"))
    work.mkdir()
    profile.mkdir(mode=0o700)
    env = dict(
        PATH="/usr/bin:/bin",
        HOME=str(root),
        CODEX_HOME=str(profile),
        TMPDIR=str(root),
        RELIQUARY_HOME=str(home),
        RELIQUARY_OFFLINE="1",
    )

    def product(*args):
        p = subprocess.run(
            [cli, "--vault", vault, "--json", *args],
            cwd=root,
            env=env,
            stdin=subprocess.DEVNULL,
            capture_output=True,
            check=True,
            timeout=30,
        )
        return json.loads(p.stdout)["data"]

    source = root / "sample"
    source.mkdir()
    (source / "private.txt").write_bytes(b"sentinel")
    product("vault", "create", "--yes")
    model = product("add", source, "--yes")["model_id"]
    wrapper = [
        "/usr/bin/sandbox-exec",
        "-D",
        "BIN=" + str(CODEX),
        "-D",
        "CLI=" + str(cli),
        "-D",
        "ROOT=" + str(root),
        "-p",
        policy,
        CODEX,
    ]
    version = subprocess.run(
        [*wrapper, "--version"], cwd=work, env=env, capture_output=True, check=True, timeout=15
    )
    assert version.stdout.strip() == b"codex-cli 0.138.0"
    settings = {
        "command": str(cli),
        "args": ["mcp", "--vault", str(vault), "--level", level, "--allow-inventory"],
        "env.RELIQUARY_HOME": str(home),
        "env.RELIQUARY_OFFLINE": "1",
        "required": True,
    }
    incoming = root / "incoming"
    incoming.mkdir()
    payload = incoming / "private.txt"
    content = b"sentinel imported by the approved offline worker"
    payload.write_bytes(content)
    if origin is None:
        settings["args"].extend(["--add-from", str(incoming)])
    else:
        settings["args"].extend(["--allow-save", hub.REPO+"@"+hub.REV,
                                 "--disclose-to", "huggingface.co"])
        for key, value in dict(RELIQUARY_OFFLINE="0", RLQ_FIXTURE_CA=ca,
                               RLQ_FIXTURE_PORT=str(server.server_port)).items():
            settings["env."+key] = value
            env[key] = value
    flags = [
        arg
        for k, v in settings.items()
        for arg in ("-c", "mcp_servers.reliquary." + k + "=" + json.dumps(v))
    ]
    command = [*wrapper, "app-server", *flags]
    with subprocess.Popen(
        command,
        cwd=work,
        env=env,
        stdin=subprocess.PIPE,
        bufsize=0,
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
    ) as client:
        seq = 0
        pending = bytearray()

        def receive(deadline):
            while b"\n" not in pending:
                remaining = deadline - time.monotonic()
                assert remaining > 0 and select.select([client.stdout], [], [], remaining)[0]
                chunk = os.read(client.stdout.fileno(), 65536)
                assert chunk and len(pending) + len(chunk) <= 4 << 20
                pending.extend(chunk)
            raw, _, rest = pending.partition(b"\n")
            pending[:] = rest
            return json.loads(raw)

        def rpc(method, params, notification=False, refusal=False):
            nonlocal seq
            seq += 1
            message = dict(method=method, params=params)
            if not notification:
                message["id"] = seq
            client.stdin.write((json.dumps(message) + "\n").encode())
            if notification:
                return
            deadline = time.monotonic() + 20
            while time.monotonic() < deadline:
                reply = receive(deadline)
                if "id" not in reply:
                    continue
                assert "method" not in reply, reply.get("method")
                if refusal:
                    assert reply["id"] == seq and reply["error"]["code"] == -32603
                    description = reply["error"]["message"]
                    assert "Mcp error: -32602:" in description
                    assert "unavailable within the authorised scope" in description
                    return dict(isError=True, description=description)
                assert reply["id"] == seq and "result" in reply, (
                    method,
                    reply.get("error", {}).get("code"),
                )
                return reply["result"]
            raise TimeoutError(method)

        try:
            rpc(
                "initialize",
                dict(clientInfo=dict(name="rlq_fixture", title="Fixture", version="1")),
            )
            rpc("initialized", {}, True)
            thread = rpc("thread/start", dict(cwd=str(work), ephemeral=True, sandbox="read-only"))[
                "thread"
            ]["id"]
            status = rpc("mcpServerStatus/list", dict(threadId=thread))
            (entry,) = [server for server in status["data"] if server["name"] == "reliquary"]
            controls = {"request_approval", "apply_plan", "cancel_job", "get_job"}
            assert controls & set(entry["tools"]) == (controls if level == "save" else set())

            def tool(name, arguments, fail=False):
                reply = rpc(
                    "mcpServer/tool/call",
                    dict(threadId=thread, server="reliquary", tool=name, arguments=arguments),
                    refusal=fail,
                )
                raw = json.dumps(reply)
                assert "sentinel" not in raw and str(root) not in raw and "private.txt" not in raw
                assert bool(reply.get("isError")) == fail, name
                if not fail:
                    return reply["structuredContent"]

            assert tool("list_models", {})["models"] == [dict(bytes=8, model_id=model)]
            preview = tool("plan_check", dict(model_id=model))

            def execute(preview):
                assert preview["requires_approval"]
                plan = preview["plan_id"]
                if level == "look":
                    tool("request_approval", dict(plan_id=plan), True)
                    assert not list(home.glob("agent-*"))
                    return
                args = dict(plan_id=plan)
                assert tool("request_approval", args)["status"] == "awaiting_human"
                tool("apply_plan", args, True)
                assert not (home / f"agent-{plan}.claimed").exists()
                assert not (home / f"{plan}.receipt").exists()
                if origin is not None:
                    assert server.payloads == 0
                delegation.approve(env, plan, plan, 0)
                job = tool("apply_plan", args)
                deadline = time.monotonic() + 15
                while time.monotonic() < deadline:
                    result = tool("get_job", job)
                    if result["state"] == "succeeded":
                        break
                    assert result["state"] in ("preflight", "applying"), result["state"]
                    time.sleep(0.1)
                assert result["state"] == "succeeded" and (home / f"{plan}.receipt").exists()
                tool("apply_plan", args, True)
                return result

            if origin is not None:
                assert "plan_save" in entry["tools"] and "search_models" not in entry["tools"]
                request = dict(repo=hub.REPO, revision=hub.REV)
                tool("plan_save", dict(request, revision="main"), True)
                tool("plan_save", dict(request, repo="other/input"), True)
                assert not server.requests
                plan = tool("plan_save", request)
                assert plan["download_bytes"] == len(hub.BODY)
                assert plan["reservation_bytes"] == 2 * len(hub.BODY)
                saved = execute(plan)
                hub.check_client_save(server, level, home, vault, product)
                if level == "save":
                    assert saved["completed_bytes"] == 2 * len(hub.BODY)
                    assert len(tool("list_models", {})["models"]) == 2
                else:
                    assert not server.payloads and len(tool("list_models", {})["models"]) == 1
                print("Signed Codex private HTTPS snapshot trial passed", level)
                return
            execute(preview)
            tool("plan_add", {"path": str(source)}, True)
            saved = execute(tool("plan_add", {}))
            assert product("check", "sample", "--no-repair")["intact"]
            assert payload.read_bytes() == content
            if level == "save":
                assert saved["completed_bytes"] == len(content)
                assert product("check", "incoming", "--no-repair")["intact"]
                (copy,) = (vault / "models" / "incoming").glob("*/files/private.txt")
                assert copy.read_bytes() == content
                assert len(tool("list_models", {})["models"]) == 2
            else:
                assert len(tool("list_models", {})["models"]) == 1
                assert not (vault / "models" / "incoming").exists()
        finally:
            client.stdin.close()
            if client.poll() is None:
                client.terminate()
            try:
                client.wait(timeout=6)
            except subprocess.TimeoutExpired:
                client.kill()
                client.wait()
                raise
    print("Signed Codex app-server completed isolated", level, "MCP trial")


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Run the fixture with assertions enabled")
    subprocess.run(
        ["/usr/bin/codesign", "--verify", "--strict", "-R=" + REQUIREMENT, CODEX], check=True
    )
    assert sys.argv[1:] in ([], ["--fixture-save"])
    for level in ("look", "save"):
        with tempfile.TemporaryDirectory() as tmp:
            if sys.argv[1:]:
                import agent_save
                with agent_save.fixture() as (tls, server):
                    exercise(Path(tmp).resolve(), level, (server, (tls/"ca.pem").read_text()))
            else:
                exercise(Path(tmp).resolve(), level)
