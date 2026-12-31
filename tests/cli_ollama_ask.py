"""Terminal Ask contract against a test-owned Ollama listener and an inert GGUF."""
import json
import os
from pathlib import Path
import pty
import select
import subprocess
import tempfile
import termios
import time

from gallery_ask import LIST_PROMPT, MODEL_PROMPT, PERMITTED, SCOPES, check_narrow, offered
from gallery_loaded import write_loaded_ollama
from gallery_memory import ADDRESS, INVENTORY, memory_server
from local_chat import weights


def terminal(root, vault, store, model, item, row, prompt, before_approval, *,
             expected_reply, scope="question", answer=None, status=0, timeout=45,
             find_copy=False, inspections=(), hidden=None):
    """Confirm one request only after its exact disclosure. Keep terminal output private."""
    if not __debug__ or scope not in SCOPES:
        raise RuntimeError("Expected a known Ask scope and enabled assertions")
    selection = ["--find-copy"] if find_copy else ["--provider-item", item]
    flags = [] if scope == "question" else ["--allow-" + scope]
    phrase = ("ASK" if scope == "question" else scope.upper()) + " " + ADDRESS
    context = str(row["context_length"])
    command = ["target/debug/rlq", "--vault", vault, "ollama-ask", model, prompt,
               "--provider-folder", store, *selection, "--context", context, *flags]
    return terminal_review(root, command, (model, row["name"], row["digest"], context), prompt,
                           before_approval, phrase, scope, expected_reply, answer, status, inspections, timeout,
                           hidden=hidden)


def terminal_review(root, command, disclosure, prompt, before_approval, phrase, scope,
                    expected_reply, answer, status, inspections, timeout=45, *, forbidden=(), hidden=None):
    if not __debug__ or scope not in SCOPES:
        raise RuntimeError("Expected a known Ask scope and enabled assertions")
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root / "state"), TERM="dumb", NO_COLOR="1")
    if hidden is not None:
        assert hidden in ("question", "paste", "blank", "interrupt")
        assert command[5] == prompt and command.count(prompt) == 1
        command = command[:5] + command[6:]
    early_cancel = hidden in ("blank", "interrupt")
    grants = offered(scope, dict(request=prompt, observations=[]), disclosure[0])
    order = ("list_models", "list_drives", "check_fit", "plan_check", "plan_remove", "plan_set", "plan_shrink")
    first = [action for action in order if action in grants]
    assert set(first) == grants
    master, slave = pty.openpty()
    try:
        mode = termios.tcgetattr(slave)
        if hidden is None:
            mode[3] &= ~(termios.ECHO | termios.ECHONL)
        else:
            mode[3] |= termios.ECHO | termios.ICANON | termios.ISIG
        termios.tcsetattr(slave, termios.TCSANOW, mode)
        original = termios.tcgetattr(slave)
        with subprocess.Popen(command, env=env, stdin=slave, stdout=slave, stderr=slave) as child:
            try:
                deadline = time.monotonic() + timeout
                output = bytearray()
                approved = False
                asked = False
                while time.monotonic() < deadline:
                    if not select.select([master], [], [], .1)[0]:
                        if child.poll() is not None:
                            break
                        continue
                    chunk = os.read(master, 4096)
                    assert chunk and len(output) + len(chunk) <= 65536
                    output.extend(chunk)
                    if not asked and b"Enter your question. Input is hidden." in output:
                        assert hidden is not None and not approved
                        assert not termios.tcgetattr(slave)[3] & (termios.ECHO | termios.ISIG)
                        # DEL must erase one complete Unicode scalar, never a partial byte.
                        question = {
                            "blank": b"\r",
                            "interrupt": b"private-cancelled-input\x03",
                            "paste": (prompt + "\n" + phrase + "\n").encode(),
                            "question": (prompt + "🦀\x7f\r").encode(),
                        }[hidden]
                        assert os.write(master, question) == len(question)
                        asked = True
                    if not approved and b"Type the exact line above or press Enter to cancel." in output:
                        assert not early_cancel and asked == (hidden is not None)
                        if asked:
                            assert termios.tcgetattr(slave) == original
                        assert all(value.encode() in output for value in (phrase, *disclosure))
                        assert {tool for tool in PERMITTED if tool.encode() in output} == SCOPES[scope]
                        lines = output.splitlines()
                        label = b"First-turn checks  "
                        expected = label + (", ".join(first) or "None").encode()
                        assert [line for line in lines if line.startswith(b"First-turn checks")] == [expected]
                        warning = b"Listing models can enable further checks for the IDs returned."
                        assert lines.count(warning) == int(scope == "inventory" and "list_models" in first)
                        assert lines.index(expected) < lines.index(phrase.encode())
                        assert prompt.encode() not in output
                        if hidden == "paste":
                            # Pasted consent must not have been read from a deferred buffer.
                            time.sleep(.2)
                            assert child.poll() is None
                        before_approval()
                        line = ((phrase if answer is None else answer) + "\n").encode()
                        assert os.write(master, line) == len(line)
                        approved = True
                assert asked == (hidden is not None) and approved == (not early_cancel)
                assert child.poll() is not None and termios.tcgetattr(slave) == original
                assert child.returncode != 0 if status is None else child.returncode == status, child.returncode
            finally:
                if child.poll() is None:
                    child.kill()
                    child.wait(timeout=5)
    finally:
        os.close(master)
        os.close(slave)
    assert all(value.encode() not in output for value in
               (str(root), "hidden-sentinel", "plan_hash", "plan_id", *forbidden))
    if hidden is not None:
        assert prompt.encode() not in output and b"private-cancelled-input" not in output
        assert "🦀".encode() not in output
    assert output.count(b"Completed inspection  ") == len(inspections)
    for name in inspections:
        assert ("Completed inspection  " + name).encode() in output
    if status == 0:
        assert ("Generated text, unverified  " + expected_reply).encode() in output.splitlines()
    else:
        assert b"Generated text, unverified" not in output
    return first if approved else None


def exercise(root):
    vault, state, store = root / "vault", root / "state", root / "private-store"
    env = dict(HOME=str(root), RELIQUARY_HOME=str(state), TERM="dumb", NO_COLOR="1")
    cli = ["target/debug/rlq", "--vault", vault]

    def offline(*args):
        result = subprocess.run([*cli, "--offline", "--json", *args], env=env,
                                stdin=subprocess.DEVNULL, check=True, capture_output=True, timeout=45)
        return json.loads(result.stdout)

    offline("vault", "create", "--yes")
    source = root / "sample"
    source.mkdir()
    data = weights()
    (source / "model.gguf").write_bytes(data)
    model = offline("add", source, "--source", "folder-chat", "--yes")["data"]["model_id"]
    store.mkdir(mode=0o700)
    operation = "0193a000-1111-7000-8000-1111ccdd1234"
    row = write_loaded_ollama(store, operation, data, 512)
    item = f"manifests/registry.ollama.ai/reliquary/{operation}/latest"
    prompt = "private-ask-prompt café"
    args = ["ollama-ask", model, prompt, "--provider-folder", store, "--context", "512"]
    explicit = ["--provider-item", item]

    def snapshot():
        return {p: (s.st_ino, s.st_size, s.st_mode, s.st_mtime_ns)
                for p in root.rglob("*") for s in [p.lstat()]}

    with memory_server(row, loaded=True, chat=True) as server:
        before = snapshot()
        omitted = offline(*args[:2], *args[3:], *explicit, "--dry-run")
        assert omitted["action"] == "ollama-ask" and omitted["data"]["provider"]["weight_match"]
        for selection in (explicit, ["--find-copy", "--allow-models"]):
            preview = offline(*args, *selection, "--dry-run")
            assert preview["action"] == "ollama-ask"
            assert str(root) not in json.dumps(preview) and prompt not in json.dumps(preview)
            report = preview["data"]
            assert report["model_id"] == model and report["inputs"]["context"] == 512
            assert report["provider"]["weight_match"] and not report["execution"] and not report["history"]
        for bad in (" ", "bad\nASK " + ADDRESS, "bad\u202e", "x" * 2001):
            proc = subprocess.run([*cli, "--offline", "--dry-run", *args[:2], bad, *args[3:], *explicit],
                                  env=env, stdin=subprocess.DEVNULL, capture_output=True, timeout=30)
            assert proc.returncode == 2
        for flags, extra, code in [
            ([], explicit, 10), (["--json"], explicit, 10), (["--offline"], explicit, 5),
            (["--yes"], explicit, 2), (["--permanently"], explicit, 2),
            (["--apply-plan", root / "missing"], explicit, 2), ([], [], 2),
            ([], [*explicit, "--find-copy"], 2), ([], [*explicit, "--allow-drives", "--allow-models"], 2),
            ([], [*explicit, "--allow-models", "--allow-inventory"], 2),
        ]:
            proc = subprocess.run([*cli, *flags, *args, *extra], env=env, capture_output=True,
                                  input=f"ASK {ADDRESS}\n".encode(), timeout=30)
            assert proc.returncode == code, (proc.returncode, code)
        assert not server.calls and snapshot() == before

        def session(scope, replies=(), *, response=None, code=0, change=None, inspections=(), find=False,
                    hidden=None, inventory_prompt=LIST_PROMPT):
            assert not server.answers
            server.answers.extend(replies)
            start, sent = len(server.calls), len(server.asks)

            def confirm():
                assert len(server.calls) == start
                if change:
                    change()

            question = inventory_prompt if scope == "inventory" else prompt
            shown = terminal(root, vault, store, model, item, row, question, confirm, scope=scope,
                             answer=response, status=code, inspections=inspections, find_copy=find, expected_reply="AB",
                             hidden=hidden)
            assert not server.answers and len(server.asks) == sent + len(replies)
            assert not server.posts and not server.chats
            calls = server.calls[start:]
            if not replies:
                assert not calls
            if code == 0:
                checks = ["/api/version", "/api/tags", "/api/ps"]
                assert set(checks) == INVENTORY
                assert calls == (checks + ["/api/chat"] + checks) * len(replies)
            turns = []
            for body in server.asks[sent:]:
                assert all(s not in str(body) for s in (str(root), "hidden-sentinel", "plan_hash", "plan_id"))
                system, user = body["messages"]
                assert system["role"] == "system" and user["role"] == "user"
                turn = json.loads(user["content"])
                assert turn["request"] == question
                tools = [item["action"] for item in turn["permitted"]]
                assert sorted(tools) == sorted(offered(scope, turn, model))
                turns.append(turn)
            if turns:
                assert not turns[0]["observations"]
                assert [tool["action"] for tool in turns[0]["permitted"]] == shown
            return turns

        for scope, wrong in (("question", ""), ("models", "DRIVES " + ADDRESS),
                             ("drives", "INVENTORY " + ADDRESS), ("inventory", "ASK " + ADDRESS)):
            session(scope, response=wrong, code=130)
        answer = dict(answer="A\u202e\x1b\nB")
        models = dict(action="list_models", input={})
        drives = dict(action="list_drives", input={})
        for hidden in ("blank", "interrupt", "paste"):
            session("question", response="", code=130, hidden=hidden)
        session("question", [answer], find=True, hidden="question")
        session("question", [answer], find=True)
        turns = session("question", [models, answer])
        assert turns[1]["observations"] == [dict(error="INVALID_RESPONSE")]
        for scope, denied, allowed in (("models", drives, models), ("drives", models, drives)):
            turns = session(scope, [denied, allowed, answer], inspections=[allowed["action"]])
            check_narrow(scope, turns, model)
        session("inventory", [answer], inventory_prompt="Can you help?", hidden="question")
        session("inventory", [answer], inventory_prompt="Check " + model)
        session("inventory", [models, answer], inspections=["list_models"], find=True)
        turns = session("inventory", [models, drives, answer], inspections=["list_models"],
                        inventory_prompt=MODEL_PROMPT)
        assert turns[-1]["observations"][-1] == dict(error="INVALID_RESPONSE")
        server.mode = "ask-changed"
        session("question", [answer], code=None)
        server.mode = "valid"
        assert snapshot() == before and not (state / "chat-history").exists()

        # Replacing a reviewed manifest with identical bytes must revoke the decision.
        manifest = store / item
        replacement = root / "replacement"
        replacement.write_bytes(manifest.read_bytes())
        session("question", code=None, change=lambda: replacement.replace(manifest))


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Assertions are required")
    with tempfile.TemporaryDirectory() as temp:
        exercise(Path(temp).resolve())
    print("Terminal Ollama Ask scopes, cancellation and stale evidence passed")
