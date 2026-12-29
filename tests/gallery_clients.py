"""Exercise the bundled registration workflow only in private disposable profiles."""
import json
from pathlib import Path
import select
import shutil
import subprocess
import sys
import tempfile
import tomllib

BUNDLE = Path("target/debug/Reliquary AI.app/Contents/MacOS").resolve()


def check_tools(entry, env, inventory):
    """Run the exact saved command as a stdio client would."""
    with subprocess.Popen([entry["command"], *entry["args"]], env=env,
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True) as server:
        def call(method, params, seq):
            request = dict(jsonrpc="2.0", method=method, params=params)
            if seq:
                request["id"] = seq
            print(json.dumps(request), file=server.stdin, flush=True)
            if seq:
                assert select.select([server.stdout], [], [], 10)[0]
                reply = json.loads(server.stdout.readline())
                assert reply["id"] == seq
                return reply["result"]

        call("initialize", dict(protocolVersion="2025-11-25", capabilities={},
                                clientInfo=dict(name="fixture", version="1")), 1)
        call("notifications/initialized", {}, None)
        tools = {item["name"] for item in call("tools/list", {}, 2)["tools"]}
        assert ("list_models" in tools) if inventory else not tools
        assert not tools.intersection({"apply_plan", "request_approval", "cancel_job"})
        server.stdin.close()
        assert server.wait(timeout=10) == 0


def trial(root, app, window):
    vault = root / "Drive with spaces"
    codex, claude = root / "codex", root / "claude"
    for folder in (codex, claude):
        folder.mkdir(mode=0o700)
    config, settings = codex / "config.toml", claude / ".claude.json"
    config.write_text('# private-sentinel\nmodel = "unrelated"\n')
    settings.write_text('{"private-sentinel":1.2300,"mcpServers":{"other":{}}}')
    for file in (config, settings):
        file.chmod(0o600)
    original = config.read_bytes(), settings.read_bytes()
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root / "profile"), RELIQUARY_OFFLINE="1",
               CODEX_HOME=str(codex), CLAUDE_CONFIG_DIR=str(claude))
    program = app / "rlq"
    subprocess.run(["target/debug/rlq", "--offline", "--vault", vault, "vault", "create", "--yes"],
                   env=env, check=True, capture_output=True)
    if window:
        import os
        from gallery_host import compile_host
        test_env = {**os.environ, **env, "RLQ_SMOKE_BUNDLE": "1"}
        assert "RLQ_FIXTURE_PORT" not in test_env
        compile_host(root, test_env)
        subprocess.run([root / "preview", root, "--client-install"], env=test_env,
                       timeout=120, check=True)
    else:
        with subprocess.Popen([app / "gallery"], env=env, stdin=subprocess.PIPE,
                              stdout=subprocess.PIPE, text=True) as worker:
            def send(op, error=None, **fields):
                print(json.dumps(dict(op=op, **fields)), file=worker.stdin, flush=True)
                while True:
                    line = worker.stdout.readline()
                    if op != "list":
                        assert "private-sentinel" not in line and str(root) not in line
                    reply = json.loads(line)
                    if "event" not in reply:
                        assert reply.get("error") == error, (op, error, reply.get("error"))
                        return reply.get("result")

            drive = send("list")["collection"]["id"]
            args = dict(drive=drive, client="codex", inventory="false")

            def preview(**changes):
                plan = send("installclient", **dict(args, **changes))
                assert plan["vault_id"] == drive and plan["caller"] == "desktop"
                assert plan["offline"] and plan["disclosure"] and plan["trust_change"]
                assert not (plan["execution"] or plan["network"] or plan["permanent"])
                return plan["plan_hash"]

            def unchanged():
                assert (config.read_bytes(), settings.read_bytes()) == original

            for bad in [dict(client="claude"), dict(client=""), dict(inventory="yes"),
                        dict(inventory=True), dict(level="save"), dict(program=str(program)),
                        dict(drive="not-an-id")]:
                send("installclient", "INVALID_INPUT", **dict(args, **bad))
            plan = preview()
            send("cancel")
            send("approve", "PLAN_USED", hash=plan, confirmation="INSTALL codex")
            for invalid in (None, "", "INSTALL claude-code", "INSTALL codex INVENTORY"):
                plan = preview()
                send("approve", "SOURCE_RESTRICTED", hash=plan,
                     **({} if invalid is None else dict(confirmation=invalid)))
                send("approve", "PLAN_USED", hash=plan, confirmation="INSTALL codex")
            preview()
            send("approve", "PLAN_CHANGED", hash="wrong", confirmation="INSTALL codex")
            unchanged()
            for file in (config, program):
                plan = preview()
                replacement = file.with_name("replacement")
                shutil.copy2(file, replacement)
                replacement.replace(file)
                send("approve", "PLAN_CHANGED", hash=plan, confirmation="INSTALL codex")
                unchanged()
            plan = preview()
            moved = vault.rename(root / "detached")
            try:
                send("approve", "NOT_FOUND", hash=plan, confirmation="INSTALL codex")
                unchanged()
            finally:
                moved.rename(vault)
            send("list")
            link = app / "rlq-copy"
            link.hardlink_to(program)
            send("installclient", "IDENTITY_UNCONFIRMED", **args)
            link.unlink()
            held = program.rename(app / "held")
            send("installclient", "UNSUPPORTED", **args)
            program.symlink_to(held)
            send("installclient", "IDENTITY_UNCONFIRMED", **args)
            program.unlink()
            shutil.copy2(held, program)
            program.chmod(0o775)
            send("installclient", "IDENTITY_UNCONFIRMED", **args)
            program.chmod(0o755)
            with program.open("ab") as f:
                f.write(b"tamper")
            send("installclient", "IDENTITY_UNCONFIRMED", **args)
            held.replace(program)
            unchanged()
            for client, inventory in (("codex", "false"), ("claude-code", "true")):
                plan = preview(client=client, inventory=inventory)
                typed = "INSTALL " + client + (" INVENTORY" if inventory == "true" else "")
                out = send("approve", hash=plan, confirmation=typed)
                assert out["vault_id"] == drive
                send("approve", "PLAN_USED", hash=plan, confirmation=typed)
                send("installclient", "PLAN_CHANGED", **dict(args, client=client, inventory=inventory))
            worker.stdin.close()
            assert worker.wait(timeout=10) == 0
    assert config.read_bytes().startswith(original[0]) and b"1.2300" in settings.read_bytes()
    entries = [tomllib.loads(config.read_text())["mcp_servers"]["reliquary"],
               json.loads(settings.read_text())["mcpServers"]["reliquary"]]
    for inventory, entry in enumerate(entries):
        assert entry["command"] == str(program)
        assert entry["args"] == ["mcp", "--vault", str(vault), "--level", "look"] + (
            ["--allow-inventory"] if inventory else [])
        check_tools(entry, env, inventory)

    if window:
        subprocess.run([root / "preview", root, "--client-change"], env=test_env,
                       timeout=160, check=True)
    else:
        with subprocess.Popen([app / "gallery"], env=env, stdin=subprocess.PIPE,
                              stdout=subprocess.PIPE, text=True) as worker:
            drive = send("list")["collection"]["id"]
            for client, change in [("codex","enable"), ("claude-code","disable"),
                                   ("codex","disconnect"), ("claude-code","disconnect")]:
                fields = dict(drive=drive, client=client, change=change)
                original_files = config.read_bytes(), settings.read_bytes()
                def prepare():
                    plan = send("changeclient", **fields)
                    assert plan["client"] == client and plan["change"] == change
                    assert plan["vault_id"] == drive
                    return plan["plan_hash"]
                phrase = change.upper() + " " + client + ("" if change == "disconnect" else " INVENTORY")
                plan = prepare()
                send("changeclient", "INVALID_INPUT", **fields, level="save")
                send("approve", "PLAN_USED", hash=plan, confirmation=phrase)
                send("approve", "SOURCE_RESTRICTED", hash=prepare(), confirmation=phrase+" ")
                send("approve", "PLAN_CHANGED", hash=prepare()+"0", confirmation=phrase)
                plan = prepare()
                replacement = app / "replacement"
                shutil.copy2(program, replacement)
                replacement.replace(program)
                send("approve", "PLAN_CHANGED", hash=plan, confirmation=phrase)
                assert (config.read_bytes(),settings.read_bytes()) == original_files
                plan = prepare()
                out = send("approve", hash=plan, confirmation=phrase)
                assert out["change"] == change and out["client"] == client
                send("approve", "PLAN_USED", hash=plan, confirmation=phrase)
                if change != "disconnect":
                    entry = (tomllib.loads(config.read_text())["mcp_servers"]["reliquary"]
                             if client == "codex" else json.loads(settings.read_text())["mcpServers"]["reliquary"])
                    check_tools(entry, env, change == "enable")
            worker.stdin.close()
            assert worker.wait(timeout=10) == 0
    assert (config.read_bytes(),settings.read_bytes()) == original


if __name__ == "__main__":
    window = sys.argv[1:] == ["--window"]
    with tempfile.TemporaryDirectory(dir="target") as tmp:
        root = Path(tmp).resolve()
        app = BUNDLE
        if not window:
            app = root / "Test.app/Contents/MacOS"
            app.mkdir(parents=True)
            for name in ("gallery", "rlq"):
                shutil.copy2(BUNDLE / name, app / name)
        trial(root, app, window)
    print("Bundled Codex and Claude Code look-only registration and MCP startup passed")
