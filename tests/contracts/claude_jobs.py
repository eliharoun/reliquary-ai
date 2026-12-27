"""Disposable signed Claude Code MCP exercise. A scripted loopback peer only."""

from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
import json
import secrets
import sys
import threading
import time
import uuid

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import delegation  # noqa: E402

PREFIX = "mcp__reliquary__"


def events(turn, block):
    using = block["type"] == "tool_use"
    start = dict(block, input={}) if using else dict(type="text", text="")
    delta = (
        dict(type="input_json_delta", partial_json=json.dumps(block["input"]))
        if using
        else dict(type="text_delta", text=block["text"])
    )
    message = dict(
        id=f"msg_{turn}",
        type="message",
        role="assistant",
        model="sample",
        content=[],
        stop_reason=None,
        stop_sequence=None,
        usage=dict(input_tokens=8, output_tokens=0),
    )
    entries = [
        dict(type="message_start", message=message),
        dict(type="content_block_start", index=0, content_block=start),
        dict(type="content_block_delta", index=0, delta=delta),
        dict(type="content_block_stop", index=0),
        dict(
            type="message_delta",
            delta=dict(stop_reason="tool_use" if using else "end_turn", stop_sequence=None),
            usage=dict(output_tokens=8),
        ),
        dict(type="message_stop"),
    ]
    return "".join(
        f"event: {event['type']}\ndata: {json.dumps(event)}\n\n" for event in entries
    ).encode()


def exercise(root, vault, cli, env, product, client, origin=None):
    delegation.BIN = cli
    home = Path(env["RELIQUARY_HOME"])
    src = root / "original"
    src.mkdir()
    (src / "private.txt").write_bytes(b"sentinel")
    model = product("add", src, "--yes")["model_id"]
    incoming = root / "incoming"
    incoming.mkdir()
    payload = b"approved test folder"
    (incoming / "private.txt").write_bytes(payload)
    for level in ("look", "save"):
        run(root, vault, cli, env, client, model, incoming, home, level, origin)
        assert product("check", "original", "--no-repair")["intact"]
        if origin is not None:
            import agent_save as hub
            server, _ = origin
            hub.check_client_save(server, level, home, vault, product)
            print("Signed Claude Code private HTTPS snapshot trial passed", level)
            continue
        if level == "look":
            assert not (vault / "models" / "incoming").exists() and not list(home.glob("agent-*"))
        else:
            assert product("check", "incoming", "--no-repair")["intact"]
            (copy,) = (vault / "models" / "incoming").glob("*/files/private.txt")
            assert copy.read_bytes() == payload == (incoming / "private.txt").read_bytes()
        print("Signed Claude Code completed isolated", level, "MCP trial")


def run(root, vault, cli, env, client, model, incoming, home, level, origin):
    plan_tool = "plan_add"
    request = {}
    fixture_port = None
    approval_env = env
    if origin is not None:
        import agent_save as hub
        peer, ca = origin
        fixture_port = peer.server_port
        plan_tool = "plan_save"
        request = dict(repo=hub.REPO, revision=hub.REV)
        approval_env = dict(env, RELIQUARY_OFFLINE="0", RLQ_FIXTURE_CA=ca,
                            RLQ_FIXTURE_PORT=str(fixture_port))
    secret = secrets.token_hex(32)
    state = {}
    controls = {"request_approval", "apply_plan", "get_job", "cancel_job"}

    def step(doc):
        turn = state.get("turn", 0) + 1
        state["turn"] = turn
        assert turn <= 16

        def tool(name, **args):
            return dict(type="tool_use", id=f"toolu_{turn}", name=PREFIX + name, input=args)

        def done():
            state["done"] = True
            return dict(type="text", text="fixture-done")

        if turn == 1:
            names = {t["name"] for t in doc["tools"] if "name" in t}
            assert all(k.startswith(PREFIX) for k in names)
            assert PREFIX + "list_models" in names and PREFIX + plan_tool in names
            assert controls & {k.removeprefix(PREFIX) for k in names} == (
                controls if level == "save" else set()
            )
            return tool("list_models")
        (reply,) = [
            b
            for b in doc["messages"][-1]["content"]
            if b["type"] == "tool_result" and b["tool_use_id"] == f"toolu_{turn - 1}"
        ]
        raw = reply["content"]
        if isinstance(raw, list):
            raw = next(part["text"] for part in raw if part["type"] == "text")
        assert str(root) not in raw and "private.txt" not in raw and "sentinel" not in raw
        if turn == 5 or state.get("replay"):
            assert reply.get("is_error") and "unavailable within the authorised scope" in raw
            if state.get("replay"):
                return done()
            plan = state["plan"]
            assert not (home / f"agent-{plan}.claimed").exists()
            assert not (home / f"{plan}.receipt").exists()
            if origin is not None:
                assert not peer.payloads
            delegation.approve(approval_env, plan, plan, 0)
            return tool("apply_plan", plan_id=plan)
        assert not reply.get("is_error")
        result = json.loads(raw)
        if turn == 2:
            assert result["models"] == [dict(bytes=8, model_id=model)]
            return tool(plan_tool, **request)
        if turn == 3:
            assert result["requires_approval"]
            if origin is not None:
                assert result["action"] == "save" and result["download_bytes"] == len(hub.BODY)
                assert result["reservation_bytes"] == 2 * len(hub.BODY)
            else:
                assert result["action"] == "add"
            if level == "look":
                return done()
            plan = result["plan_id"]
            assert uuid.UUID(plan).version == 7
            state["plan"] = plan
            return tool("request_approval", plan_id=plan)
        plan = state["plan"]
        if turn == 4:
            assert result == dict(status="awaiting_human", plan_id=plan)
            return tool("apply_plan", plan_id=plan)
        if turn == 6:
            state["job"] = result["job_id"]
        else:
            assert result["job_id"] == state["job"]
            if result["state"] == "succeeded":
                assert (home / f"{plan}.receipt").exists()
                expected = 2 * len(hub.BODY) if origin else (incoming / "private.txt").stat().st_size
                assert result["completed_bytes"] == expected
                state["replay"] = True
                return tool("apply_plan", plan_id=plan)
            assert result["state"] in ("applying", "preflight")
            time.sleep(0.2)
        return tool("get_job", job_id=state["job"])

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_POST(self):
            try:
                self.connection.settimeout(3)
                assert self.path.split("?")[0] == "/v1/messages", self.path.split("?")[0]
                assert self.headers.get("Authorization") == "Bearer " + secret
                length = int(self.headers.get("Content-Length", 0))
                assert 0 < length <= 4 << 20
                doc = json.loads(self.rfile.read(length))
                assert doc["stream"] is True
                block = step(doc)
                payload = events(state["turn"], block)
                self.send_response(200)
                self.send_header("Content-Type", "text/event-stream")
                self.send_header("Content-Length", str(len(payload)))
                self.end_headers()
                self.wfile.write(payload)
            except Exception as exc:
                state.setdefault("error", exc)
                self.send_error(400)

    with HTTPServer(("127.0.0.1", 0), Handler) as server:
        port = server.server_port
        config = {
            "mcpServers": {
                "reliquary": {
                    "command": str(cli),
                    "args": [
                        "mcp",
                        "--vault",
                        str(vault),
                        "--level",
                        level,
                        "--allow-inventory",
                        "--add-from",
                        str(incoming),
                    ],
                    "env": {"RELIQUARY_HOME": str(home), "RELIQUARY_OFFLINE": "1"},
                }
            }
        }
        settings = dict(
            ANTHROPIC_BASE_URL=f"http://127.0.0.1:{port}",
            ANTHROPIC_API_KEY="",
            ANTHROPIC_AUTH_TOKEN=secret,
            ENABLE_TOOL_SEARCH="false",
            DISABLE_PROMPT_CACHING="1",
            CLAUDE_CODE_DISABLE_THINKING="1",
            MAX_THINKING_TOKENS="0",
        )
        if origin is not None:
            entry = config["mcpServers"]["reliquary"]
            entry["args"][-2:] = ["--allow-save", hub.REPO+"@"+hub.REV, "--disclose-to", "huggingface.co"]
            entry["env"].update(RELIQUARY_OFFLINE="0", RLQ_FIXTURE_CA=ca,
                                RLQ_FIXTURE_PORT=str(fixture_port))
        names = ["list_models", plan_tool]
        if level == "save":
            names += ["request_approval", "apply_plan", "get_job"]
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            answer = client(
                "--print",
                "--no-session-persistence",
                "--strict-mcp-config",
                "--mcp-config",
                json.dumps(config),
                "--disable-slash-commands",
                "--setting-sources",
                "",
                "--tools",
                "",
                "--allowedTools",
                ",".join(PREFIX + n for n in names),
                "--model",
                "sample",
                "Inspect the disposable fixture.",
                extra=settings,
                port=port,
                fixture_port=fixture_port,
            )
        finally:
            server.shutdown()
            thread.join()
            if "error" in state:
                raise state["error"]
        assert state.get("done") and answer.strip() == "fixture-done"
