"""LM Studio terminal consent with a disposable GGUF and test-owned listener."""
import json
import os
from pathlib import Path
import subprocess
import tempfile

from cli_ollama_ask import terminal_review
from gallery_ask import LIST_PROMPT, check_narrow, offered
from gallery_lm_ask import ADDRESS
from gallery_loaded import ENDPOINTS, LM_CHAT, inventory_server, lm_row
from local_chat import weights


def exercise(root):
    vault, state = root / "vault", root / "state"
    env = dict(HOME=str(root), RELIQUARY_HOME=str(state), TERM="dumb", NO_COLOR="1")
    cli = ["target/debug/rlq", "--vault", vault]

    def offline(*args):
        result = subprocess.run([*cli, "--offline", "--json", *args], env=env,
                                stdin=subprocess.DEVNULL, check=True, capture_output=True, timeout=45)
        return json.loads(result.stdout)

    drive = offline("vault", "create", "--yes")["data"]["vault_id"]
    source = root / "sample"
    source.mkdir()
    data = weights()
    (source / "model.gguf").write_bytes(data)
    model = offline("add", source, "--source", "folder-chat", "--yes")["data"]["model_id"]
    folder = root / "library" / "publisher" / "sample"
    for path in (folder.parent.parent, folder.parent, folder):
        path.mkdir(mode=0o700)
    weight = folder / "sample.gguf"
    weight.write_bytes(data)
    row = lm_row(folder, 512)
    instance, = row["loaded_instances"]
    prompt = "private-studio-prompt café"
    args = ["lmstudio-ask", model, prompt, "--provider-folder", folder, "--context", "512"]
    endpoint = ENDPOINTS["lmstudio"][1]

    def snapshot():
        return {p: (s.st_ino, s.st_size, s.st_mode, s.st_mtime_ns)
                for p in root.rglob("*") for s in [p.lstat()]}

    # An occupied port must abort the fixture before any provider request.
    with inventory_server("lmstudio", row, lm_ask=True) as studio:
        before = snapshot()
        omitted = offline(*args[:2], *args[3:], "--dry-run")
        assert omitted["action"] == "lmstudio-ask" and omitted["data"]["provider"]["weight_match"]
        preview = offline(*args, "--allow-models", "--dry-run")
        assert preview["action"] == "lmstudio-ask"
        assert all(value not in json.dumps(preview) for value in (str(root), prompt, instance["id"]))
        report = preview["data"]
        assert report["model_id"] == model and report["inputs"]["context"] == 512
        assert report["provider"]["weight_match"] and report["provider"]["lmstudio"]["mode"] == "copy"
        assert not report["execution"] and not report["history"]
        for bad in (" ", "bad\nASK " + ADDRESS, "bad\u202e", "x" * 2001):
            result = subprocess.run([*cli, "--offline", "--dry-run", *args[:2], bad, *args[3:]],
                                    env=env, stdin=subprocess.DEVNULL, capture_output=True, timeout=30)
            assert result.returncode == 2
        for flags, extra, code in [
            ([], [], 10), (["--json"], [], 10), (["--offline"], [], 5),
            (["--yes"], [], 2), (["--permanently"], [], 2), (["--apply-plan", root / "absent"], [], 2),
            ([], ["--find-copy"], 2), ([], ["--provider-item", "sample.gguf"], 2),
            ([], ["--allow-models", "--allow-drives"], 2), ([], ["--allow-inventory", "--allow-drives"], 2),
        ]:
            result = subprocess.run([*cli, *flags, *args, *extra], env=env, capture_output=True,
                                    input=f"ASK {ADDRESS}\n".encode(), timeout=30)
            assert result.returncode == code, (result.returncode, code)
        assert not studio.calls and snapshot() == before

        def session(scope, replies=(), *, response=None, code=0, change=None, inspections=(), calls=None,
                    hidden=None, inventory_prompt=LIST_PROMPT):
            assert not studio.answers
            studio.answers.extend(replies)
            start, sent = len(studio.calls), len(studio.asks)

            def confirm():
                assert len(studio.calls) == start
                if change:
                    change()

            flags = [] if scope == "question" else ["--allow-" + scope]
            phrase = ("ASK" if scope == "question" else scope.upper()) + " " + ADDRESS
            question = inventory_prompt if scope == "inventory" else prompt
            command = [*cli, *args, *flags]
            command[command.index(prompt)] = question
            shown = terminal_review(root, command, (model, "publisher/sample", "512", "LM Link"),
                                    question, confirm, phrase, scope, "AB", response, code, inspections,
                                    forbidden=(instance["id"], "replacement-instance"), hidden=hidden)
            assert not studio.answers and len(studio.asks) == sent + len(replies)
            expected = [endpoint, LM_CHAT, endpoint] * len(replies) if calls is None else calls
            assert studio.calls[start:] == expected
            turns = []
            for body in studio.asks[sent:]:
                assert all(value not in str(body) for value in
                           (str(root), "publisher/sample", "hidden-sentinel", "plan_id", "plan_hash"))
                if scope == "question":
                    assert drive not in str(body) and model not in str(body)
                system, user = body["messages"]
                assert system["role"] == "system" and user["role"] == "user"
                turn = json.loads(user["content"])
                assert turn["request"] == question
                assert sorted(tool["action"] for tool in turn["permitted"]) == sorted(offered(scope, turn, model))
                turns.append(turn)
            if turns:
                assert not turns[0]["observations"]
                assert [tool["action"] for tool in turns[0]["permitted"]] == shown
            return turns

        for scope, wrong in (("question", ""), ("question", "ASK 127.0.0.1:11434"),
                             ("models", "DRIVES " + ADDRESS), ("drives", "INVENTORY " + ADDRESS),
                             ("inventory", "ASK " + ADDRESS)):
            session(scope, response=wrong, code=130)
        # Each mismatch stops before the first disclosure, even after typed consent.
        for rejected in (
            dict(row, loaded_instances=[]),
            dict(row, remote_host="hidden-sentinel"),
            dict(row, extra=[{"remoteHost": "hidden-sentinel"}]),
            dict(row, loaded_instances=[dict(instance, config=dict(context_length=1024))]),
        ):
            studio.rows = [rejected]
            session("question", code=None, calls=[endpoint])
        studio.rows = [row]
        answer = dict(answer="A\u202e\x1b\nB")
        models = dict(action="list_models", input={})
        drives = dict(action="list_drives", input={})
        for hidden in ("blank", "interrupt", "paste"):
            session("question", response="", code=130, hidden=hidden)
        session("question", [answer], hidden="question")
        session("question", [answer])
        turns = session("question", [models, answer])
        assert turns[1]["observations"] == [dict(error="INVALID_RESPONSE")]
        for scope, denied, allowed in (("models", drives, models), ("drives", models, drives)):
            turns = session(scope, [denied, allowed, answer], inspections=[allowed["action"]])
            check_narrow(scope, turns, model)
        session("inventory", [answer], inventory_prompt="Can you help?", hidden="question")
        session("inventory", [answer], inventory_prompt="Check " + model)
        session("inventory", [models, answer], inspections=["list_models"])

        def replace_instance():
            studio.rows = [dict(row, loaded_instances=[dict(instance, id="replacement-instance")])]

        studio.after_post = replace_instance
        session("question", [answer], code=None)
        studio.after_post = None
        studio.rows = [row]
        assert snapshot() == before and not (state / "chat-history").exists()
        replacement = root / "replacement"
        replacement.write_bytes(data)
        session("question", code=None, change=lambda: replacement.replace(weight))
        # A fresh comparison can review the new file. A second substitution
        # while the response is pending must suppress it before another GET.
        replacement.write_bytes(data)
        studio.after_post = lambda: replacement.replace(weight)
        session("question", [answer], code=None, calls=[endpoint, LM_CHAT])
        assert not replacement.exists() and not (state / "chat-history").exists()


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Assertions are required")
    with tempfile.TemporaryDirectory() as temp:
        exercise(Path(temp).resolve())
    print("Terminal LM Studio Ask scopes, consent, loaded instance and stale evidence passed")
