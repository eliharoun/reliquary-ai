"""One-shot LM Studio Ask checks inside gallery_loaded.py's test-owned listener."""
import json
import os
import shutil

from contracts.cpu_rehearsal import check_format
from gallery_ask import LIST_PROMPT, MODEL_PROMPT, NARROW, SPACE_PROMPT, check_narrow, offered, preview_actions, preview_cases

ADDRESS = "127.0.0.1:1234"


def exercise(root, studio, send, preview, drive, model, context, pin, weight):
    def fresh(scope="question"):
        offer = preview("lmstudio")
        prefix = "ASK " if scope == "question" else scope.upper() + " "
        return dict(id=offer["id"], drive=drive, model=model, scope=scope,
                    confirmation=prefix + ADDRESS, prompt="private-prompt")

    def spent(fields):
        send("lmstudioask", **fields, refuse=True)

    preview_cases(send, "lmstudio", fresh)
    for bad in (dict(prompt=""), dict(prompt="a\nb"), dict(prompt="a\u202eb"), dict(prompt="a"*2001),
                dict(confirmation="ASK 127.0.0.1:11434"), dict(confirmation=ADDRESS),
                dict(confirmation="ASK " + ADDRESS + " "), dict(confirmation="INVENTORY " + ADDRESS),
                dict(scope="inventory"), dict(scope="all"), dict(model=drive), dict(drive=model),
                dict(id=model), dict(url=ADDRESS), dict(context=context), dict(history=True)):
        fields = fresh()
        spent(dict(fields, **bad))
        spent(fields)
    for scope, other in NARROW:
        for wrong in (other.upper(), "INVENTORY", "ASK"):
            fields = fresh(scope)
            spent(dict(fields, confirmation=wrong + " " + ADDRESS))
            spent(fields)
    fields = fresh()
    send("cancel")
    spent(fields)
    fields = fresh()
    send("list", drive=drive)
    spent(fields)
    fields = fresh()
    send("providerloaded", id=fields["id"], drive=drive, model=model, engine="lmstudio",
         confirmation=ADDRESS, contact="lmstudio")
    spent(fields)

    # No Ollama control, even with its correct confirmation, can use this offer.
    for op, extra in (("ollamaask", dict(scope="question", prompt="private-prompt",
                                          confirmation="ASK 127.0.0.1:11434")),
                      ("ollamachat", dict(confirmation="127.0.0.1:11434")),
                      ("ollamamemory", dict(action="load", confirmation="LOAD 127.0.0.1:11434"))):
        fields = fresh()
        send(op, id=fields["id"], drive=drive, model=model, **extra, refuse=True)
        spent(fields)

    for original in (pin, weight):
        fields = fresh()
        held = original.rename(root / "lm-held")
        try:
            shutil.copy2(held, original)
            spent(fields)
        finally:
            held.replace(original)
        spent(fields)

    def ask(scope, replies, *, kind="answer", text="AB", inspections=None, prompt=LIST_PROMPT,
            prose_retry=False):
        fields = fresh(scope)
        if scope == "inventory":
            fields["prompt"] = prompt
        first_actions = preview_actions(send, "lmstudio", fields)
        assert not studio.answers
        studio.answers.extend(replies)
        start = len(studio.asks)
        result = send("lmstudioask", **fields, asks=len(replies), refuse=kind is None)
        spent(fields)
        assert not studio.answers and len(studio.asks) == start + len(replies)
        if kind is not None:
            assert result == dict(id=fields["id"], vault_id=drive, model_id=model, context=context,
                                  scope=scope, history=False, kind=kind, text=text, inspections=inspections or [])
        turns = []
        for body in studio.asks[start:]:
            assert all(value not in str(body) for value in
                       (str(root), "model.gguf", "publisher/sample", "hidden-sentinel", "plan_id", "plan_hash"))
            system, user = body["messages"]
            assert system["role"] == "system" and user["role"] == "user"
            turn = json.loads(user["content"])
            assert set(turn) == {"request", "permitted", "observations"}
            assert turn["request"] == fields["prompt"]
            # Apply the same per-turn grammar contract used for Ollama, inside
            # LM Studio's strict response_format rather than a format override.
            response = body["response_format"]
            schema = response["json_schema"]["schema"]
            assert response == dict(type="json_schema", json_schema=dict(name="reply", strict=True, schema=schema))
            assert response["json_schema"]["strict"] is True and "format" not in body
            check_format(schema, turn["permitted"], turn["request"])
            tools = [item["action"] for item in turn["permitted"]]
            assert len(tools) == len(set(tools))
            if prose_retry and turns:
                assert len(turns) == 1 and turns[0]["permitted"] and not tools
                assert turn["observations"] == [dict(error="INVALID_RESPONSE")]
                assert all(value not in str(body) for value in replies[0]["input"].values())
            else:
                assert set(tools) == offered(scope, turn, model)
            if scope == "question":
                assert drive not in str(body) and model not in str(body)
                assert not any("result" in item for item in turn["observations"])
            turns.append(turn)
        assert not turns[0]["observations"]
        assert [tool["action"] for tool in turns[0]["permitted"]] == first_actions
        return turns

    answer = dict(answer="A\u202e\x1b\nB")
    models = dict(action="list_models", input={})
    ask("question", [answer])
    retry = ask("question", [models, answer])
    assert retry[1]["observations"] == [dict(error="INVALID_RESPONSE")]
    audit = ask("inventory", [models, dict(question="Which?")], kind="question",
                text="Which?", inspections=["list_models"])
    observation, = audit[1]["observations"]
    assert observation["action"] == "list_models"
    selected, = json.loads(observation["result"])["models"]
    assert selected["model_id"] == model
    ask("inventory", [answer], prompt="Can you help?")
    ask("inventory", [dict(action="list_drives",input={}), answer],
        prompt=SPACE_PROMPT, inspections=["list_drives"])
    turns = ask("inventory", [models, dict(action="list_drives",input={}), answer],
                prompt=MODEL_PROMPT, inspections=["list_models"])
    assert turns[-1]["observations"][-1] == dict(error="INVALID_RESPONSE")
    ask("inventory", [dict(action="plan_check",input=dict(model_id=model)), answer],
        prompt="Check " + model, inspections=["plan_check"])
    ask("inventory", [answer], prompt="Plan for 20 GB.")
    # A rejected invented prerequisite removes even previously available
    # listing branches. Only answer or clarification may be returned.
    for rejected in (dict(action="plan_set", input=dict(size="3967GB", uses="translation,coding,vision")),
                     dict(action="plan_check", input=dict(model_id="private-rejected-target"))):
        ask("inventory", [rejected, models], kind=None, prose_retry=True)
        ask("inventory", [rejected, dict(question="Which?")], kind="question", text="Which?",
            prose_retry=True)
    for scope, other in NARROW:
        denied = dict(action="list_" + other, input={})
        allowed = dict(action="list_" + scope, input={})
        turns = ask(scope, [denied, allowed, answer], inspections=[allowed["action"]])
        check_narrow(scope, turns, model)
    forbidden = dict(action="apply_plan", input={})
    ask("inventory", [forbidden, forbidden], kind=None)

    # The publisher, model key, context and bytes stay fixed. A changed instance
    # invalidates even a well-formed reply, without retrying on the replacement.
    original, = studio.rows
    instance, = original["loaded_instances"]
    changed = dict(original, loaded_instances=[dict(instance, id="replacement-instance")])

    def replace_instance():
        studio.rows = [changed]

    studio.after_post = replace_instance
    try:
        ask("question", [answer], kind=None)
    finally:
        studio.after_post = None
        studio.rows = [original]
    if os.environ.get("RLQ_GALLERY_CACHED_ASK") == "1":
        from gallery_cached_ask import exercise as cached
        cached(root, studio, send, "lmstudio", fresh, context, ADDRESS)
