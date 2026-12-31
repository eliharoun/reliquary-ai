"""Isolated local chat contracts. Bind each provider before invoking the CLI."""
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
from threading import Thread
import json
import os
import pty
import select
import subprocess
import sys
import tempfile
import time
from delegation import client,approve
from contracts.cpu_rehearsal import check_format


def trial(root,provider,port,inventory,chat):
    endpoint=f"127.0.0.1:{port}"
    model="demo:latest" if provider=="ollama" else "owner/demo"
    requests=[]
    mode="answer"
    wrong_id = "01930fff-aaa0-7000-8000-000000000001"
    by_id = {"plan_check", "check_fit", "plan_remove", "plan_copy", "plan_shrink"}

    def question():
        if mode == "budget":
            return "What can I save for coding with 64GB? sentinel"
        if mode == "free-space":
            return "How much space is free on my drive? sentinel"
        if mode == "vague":
            return "Can you help? sentinel"
        if mode == "check":
            return "sentinel " + saved["model_id"]
        if mode in ("inventory", "changed", "listed-check", "wrong-id", "limit", "rejected-target",
                    "invented-capacity", "previews", "lm-variant", "lm-unrelated"):
            return "List my models and drives. sentinel"
        return "sentinel"

    class Handler(BaseHTTPRequestHandler):
        def log_message(self,*args):
            pass
        def send(self,doc):
            body=doc if isinstance(doc, bytes) else json.dumps(doc).encode()
            self.send_response(200)
            self.send_header("Content-Type","application/json")
            if mode=="conflicting-media":
                self.send_header("Content-Type","text/plain")
            self.send_header("Content-Length",str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        def do_GET(self):
            requests.append((self.path,None))
            assert self.path==inventory
            if mode in ("swap-vault","swap-home","swap-source","swap-destination"):
                (root/swaps[mode]).rename(root/"displaced")
                (root/"replacement").rename(root/swaps[mode])
            key="other" if mode=="unknown" else model
            item={"model":key,"size":200,"digest":"a"*64} if provider=="ollama" else {
                "type":"llm","key":key,"loaded_instances":[{"id":key}]}
            if provider == "ollama" and mode.startswith("context-"):
                n = {"context-zero": 0, "context-negative": -1, "context-string": "512",
                     "context-overflow": 1 << 32, "context-null": None}.get(mode, 512)
                if ((mode == "context-changed" and len(requests) > 1)
                        or (mode == "context-retry-change" and len(requests) == 4)):
                    n = 4096
                if mode != "context-lost" or len(requests) == 1:
                    item["context_length"] = n
            if mode=="changed" and len(requests)>1:
                item.update(digest="b"*64,key="changed")
            if mode=="remote":
                item["remote_host"]="external"
            if mode=="nested-inventory" or (mode=="nested-changed" and len(requests)>1):
                item["details"]={"providers":[{"RemoteModel":"external"}]}
            if mode=="ambiguous-name":
                item["name"]=model
                item["model"]="other"
            if mode=="name-conflict":
                item["name"]="other"
            payload={"models":[item]}
            if mode.startswith("lm-"):
                assert provider == "lmstudio"
                instance, = item["loaded_instances"]
                instance["config"] = {"context_length": 512}
                item.update(publisher="owner", size_bytes=2048, selected_variant="first")
                if mode == "lm-variant" and len(requests) > 1:
                    item["selected_variant"] = "second"
                if mode == "lm-retry" and len(requests) == 4:
                    instance["config"]["context_length"] = 4096
                if mode == "lm-unrelated":
                    payload["models"].insert(0, dict(type="llm", key="other", loaded_instances=[],
                                                    size_bytes=100 + len(requests)))
            if mode=="inventory-error" or (mode=="late-error" and len(requests)>1):
                payload["error"]="inventory unavailable"
            if mode=="conflicting-key":
                item["key"]="other"
                payload["models"].append({"key":model,"type":"llm","loaded_instances":[]})
            if mode=="remote-inventory":
                payload["remote"]=True
            self.send(payload)
        def do_POST(self):
            assert self.path==chat
            assert not self.headers.get("Authorization") and not self.headers.get("Cookie")
            doc=json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            assert doc["model"]==model and doc["stream"] is False
            assert (doc.get("options") or doc)["temperature"]==0
            ctx=json.loads(doc["messages"][1]["content"])
            if provider == "ollama":
                options = {"temperature": 0}
                if mode.startswith("context-"):
                    options["num_ctx"] = 512
                assert doc["options"] == options and doc["think"] is False
                assert "response_format" not in doc
                grammar = doc["format"]
            else:
                assert "format" not in doc and "think" not in doc
                assert doc["response_format"]["json_schema"]["strict"] is True
                grammar = doc["response_format"]["json_schema"]["schema"]
                assert doc["response_format"] == {
                    "type":"json_schema", "json_schema":{"name":"reply","strict":True,"schema":grammar}}
            check_format(grammar, ctx["permitted"], ctx["request"])
            choices = grammar["anyOf"]
            keys = [tuple(option["required"]) for option in choices]
            assert ("answer",) in keys and ("question",) in keys
            assert any("action" in key for key in keys) == bool(ctx["permitted"])
            if ctx["permitted"]:
                actions = [c["properties"]["action"]["const"] for c in choices if "action" in c["properties"]]
                assert actions == [tool["action"] for tool in ctx["permitted"]]
                instruction = doc["messages"][0]["content"]
                observed = any("result" in row for row in ctx["observations"])
                assert ("Do not repeat completed checks" in instruction) == observed
                example = '{"action":"list_models","input":{}}'
                if mode == "budget":
                    assert "plan_set" in actions and "first call plan_set" in instruction
                    assert example not in instruction
                else:
                    assert (example in instruction) == ("list_models" in actions and not observed)
            assert all(option.get("additionalProperties") is False for option in choices)
            assert ctx["request"] == question() and str(root) not in str(doc)
            offers = {tool["action"] for tool in ctx["permitted"]}
            if mode != "check" and not any(row.get("action") == "list_models" for row in ctx["observations"]):
                assert not offers & by_id
            requests.append((self.path,ctx))
            if mode=="redirect":
                self.send_response(307)
                self.send_header("Location",f"http://{endpoint}/elsewhere")
                self.end_headers()
                return
            if mode=="oversize":
                self.send({"data":"x"*66000})
                return
            reply={"answer":"o\u061c\u200ek\u001b\u202e\u2028\u2029"}
            if mode == "invented-capacity":
                if ctx["observations"]:
                    assert ctx["observations"] == [{"error": "INVALID_RESPONSE"}]
                    assert ctx["permitted"] == [] and "64GB" not in json.dumps(doc)
                    assert sorted(c["required"] for c in grammar["anyOf"]) == [["answer"], ["question"]]
                    reply = {"question": "How much space is available?"}
                else:
                    assert "plan_set" not in offers
                    reply = {"action": "plan_set", "input": {"size": "64GB", "uses": "coding"}}
            if mode == "rejected-target":
                assert "private-rejected-target" not in json.dumps(doc)
                if ctx["observations"]:
                    assert ctx["observations"] == [{"error": "INVALID_RESPONSE"}]
                    assert ctx["permitted"] == []
                    assert sorted(c["required"] for c in grammar["anyOf"]) == [["answer"], ["question"]]
                    reply = {"question": "Which model?"}
                else:
                    assert action not in offers
                    args = {"model_id": "private-rejected-target"}
                    if action == "check_fit":
                        args["on"] = "16GB Mac"
                    reply = {"action": action, "input": args}
            if mode == "free-space":
                assert [tool["action"] for tool in ctx["permitted"]] == ["list_drives"]
                assert saved["model_id"] not in str(doc)
                seen = ctx["observations"]
                if not seen:
                    reply = {"action":"list_models","input":{}}
                elif len(seen) == 1:
                    assert seen == [{"error":"INVALID_RESPONSE"}]
                    reply = {"action":"list_drives","input":{}}
                else:
                    assert len(seen) == 2 and seen[1]["action"] == "list_drives"
            if mode == "vague":
                instruction = doc["messages"][0]["content"]
                assert ('{"question":' in instruction) == (not ctx["observations"])
                assert ('{"answer":' in instruction) == (not ctx["observations"])
                assert not offers and saved["model_id"] not in str(doc)
                if ctx["observations"]:
                    assert ctx["observations"] == [{"error":"INVALID_RESPONSE"}]
                    reply = {"question":"Which task?"}
                else:
                    reply = {"action":listing, "input":{}}
            if mode=="deny":
                reply={"action":"apply_plan","input":{}}
            if mode in ("inventory","changed","lm-variant","lm-unrelated") and not ctx["observations"]:
                reply={"action":"list_models","input":{}}
            if mode in ("list_models","list_drives") and not ctx["observations"]:
                reply={"action":mode,"input":{}}
            if mode in ("deny-models","deny-drives"):
                assert all(row == {"error":"INVALID_RESPONSE"} for row in ctx["observations"])
                reply={"action":"list_"+mode.removeprefix("deny-"),"input":{}}
            if mode in ("job","foreign") and not any("result" in item for item in ctx["observations"]):
                reply={"action":"get_job","input":{"job":"current" if mode=="job" else "all"}}
            if mode in ("listed-check", "wrong-id"):
                assert wrong_id not in str(doc)
                seen = ctx["observations"]
                if not seen:
                    assert "list_models" in offers and saved["model_id"] not in str(doc)
                    reply = {"action":"list_models","input":{}}
                elif len(seen) == 1:
                    assert seen[0]["action"] == "list_models"
                    selected, = json.loads(seen[0]["result"])["models"]
                    assert selected["model_id"] == saved["model_id"] != wrong_id
                    assert offers & by_id == by_id - {"plan_copy"}
                    target = wrong_id if mode == "wrong-id" else selected["model_id"]
                    reply = {"action":"plan_check","input":{"model_id":target}}
                elif mode == "wrong-id":
                    assert seen[1:] == [{"error":"INVALID_RESPONSE"}] and not offers
                    assert sorted(c["required"] for c in grammar["anyOf"]) == [["answer"], ["question"]]
                    reply = {"question":"Which model?"}
            if mode=="check" and not ctx["observations"]:
                assert offers & by_id == by_id - {"plan_copy"}
                reply={"action":"plan_check","input":{"model_id":saved["model_id"]}}
            if mode=="mixed-limit":
                reply={"action":"plan_add" if ctx["observations"] else "apply_plan","input":{}}
            if mode=="limit":
                reply={"action":"list_models","input":{}}
            if mode=="previews":
                assert "private-folder" not in str(doc) and "secret data" not in str(doc)
                assert "private-file" not in str(doc) and "plan_id" not in str(doc)
                seen=ctx["observations"]
                if not seen:
                    reply={"action":"list_models","input":{}}
                elif len(seen)<=3:
                    reply={"action":["plan_add","get_log","plan_copy"][len(seen)-1],"input":{}}
                    if len(seen)==3:
                        selected,=json.loads(seen[0]["result"])["models"]
                        reply["input"]={"model_id":selected["model_id"]}
            if mode=="swap-reply":
                (root/"vault").rename(root/"displaced")
                (root/"replacement").rename(root/"vault")
            msg={"role":"assistant","content":json.dumps(reply)}
            if mode=="nested-reply":
                msg["metadata"]={"source":[{"remote_host":"external"}]}
            if mode=="ordinary-text":
                msg["content"]=json.dumps({"answer":"remote_host cloud"})
            if mode in ("malformed-reply", "context-retry", "context-retry-change", "lm-retry") and len(requests)==2:
                msg["content"]="{"
            envelope={"model":model,"done":True,"done_reason":"stop","message":msg} if provider=="ollama" else {
                "model":model,"choices":[{"finish_reason":"stop","message":msg}]}
            if mode=="missing-stop":
                if provider=="ollama":
                    del envelope["done_reason"]
                else:
                    del envelope["choices"][0]["finish_reason"]
            if mode=="conflicting-stop":
                envelope["finish_reason" if provider=="ollama" else "done_reason"]="length"
            if mode=="error-in-message":
                msg["error"]="partial"
            if mode=="outer-tool":
                envelope["tool_calls"]=[{}]
            if mode=="image-in-message":
                msg["images"]=["unrequested"]
            if mode=="incomplete":
                if provider=="ollama":
                    envelope["done"]=False
                else:
                    envelope["choices"][0]["finish_reason"]="length"
            if mode=="tool-envelope":
                msg["tool_calls"]=[{}]
            if mode=="provider-error":
                envelope["error"]="generation failed"
            if mode=="mixed-envelope":
                envelope["choices" if provider=="ollama" else "message"]=[]
            if mode=="ambiguous":
                self.send(b'{"model":"external",'+json.dumps(envelope).encode()[1:])
                return
            self.send(envelope)

    with HTTPServer(("127.0.0.1",port),Handler) as server:
        Thread(target=server.serve_forever,daemon=True).start()
        cmd=["target/debug/rlq","--vault",root/"vault","--json","ask","sen\u2028tin\u200fel","--with",provider,
             "--local-model",model,"--disclose-to",endpoint]
        env=dict(RELIQUARY_HOME=str(root/"home"),HTTP_PROXY="http://127.0.0.1:1",HF_TOKEN="fake")
        def run(*args,code=0):
            requests.clear()
            invocation = cmd.copy()
            if question() != "sentinel":
                invocation[invocation.index("ask") + 1] = question()
            p=subprocess.run([*invocation,*args],env=env,capture_output=True,timeout=15)
            assert p.returncode==code,(p.returncode,p.stdout[:400],p.stderr[:180])
            assert b"sentinel" not in p.stdout+p.stderr
            if mode=="check" and code==6:
                assert json.loads(p.stdout)["error"]["code"]=="DAMAGED"
            if mode.startswith("lm-") and code == 4:
                assert json.loads(p.stdout)["error"]["code"] == "PLAN_CHANGED"
            data = json.loads(p.stdout).get("data")
            if code == 0:
                first = data["first_actions"]
                assert set(first) <= set(data["permitted"])
                if "--dry-run" in args:
                    assert not requests and not data["disclosed"]
                else:
                    initial = next(ctx for path, ctx in requests if path == chat)
                    assert initial["observations"] == []
                    assert first == [tool["action"] for tool in initial["permitted"]]
            return data
        def broad_preview(expected):
            preview = run("--allow-inventory", "--dry-run", "--offline")
            assert set(preview["permitted"]) == {
                "list_models", "list_drives", "plan_set", "check_fit", "plan_check",
                "plan_remove", "plan_shrink",
            }
            assert preview["first_actions"] == expected
            return expected
        def menu(answer, code, scope="1", swap=False):
            requests.clear()
            master, slave = pty.openpty()
            try:
                with subprocess.Popen(["target/debug/reliquary", "--plain", "--vault", root/"vault"],
                                      stdin=slave, stdout=slave, stderr=slave, env=env) as child:
                    try:
                        output=bytearray()
                        end=time.monotonic()+12
                        def wait_for(prompt):
                            while prompt not in output:
                                assert child.poll() is None and time.monotonic()<end,output
                                if select.select([master],[],[],.2)[0]:
                                    output.extend(os.read(master,8192))
                        wait_for(b"Choose an action")
                        assert b"Chat" in output and b"Ask" in output
                        choice="2" if provider=="ollama" else "3"
                        os.write(master,f"11\n{choice}\n{model}\n{scope}\n{question()}\n".encode())
                        wait_for(b"Type the displayed address")
                        assert b"keep or forward" in output and endpoint.encode() in output
                        assert (b"list_models" in output)==(scope in ("2","3"))
                        assert (b"list_drives" in output)==(scope in ("2","4"))
                        assert not requests
                        if swap:
                            (root/"vault").rename(root/"away")
                            (root/"backup").rename(root/"vault")
                        os.write(master,answer.encode()+b"\n")
                        if code==0:
                            wait_for(b"Generated text")
                        actual=child.wait(timeout=12)
                        assert actual==code,(actual,len(requests),output[-160:])
                        assert b"\x1b" not in output
                    finally:
                        if child.poll() is None:
                            child.kill()
                        if swap and (root/"away").exists():
                            (root/"vault").rename(root/"backup")
                            (root/"away").rename(root/"vault")
            finally:
                os.close(master)
                os.close(slave)
        for refused in ("","yes","127.0.0.1:1"):
            menu(refused,130)
            assert not requests
        menu(endpoint,6,"2",True)
        assert not requests
        swaps={"swap-home":"home","swap-vault":"vault","swap-source":"private-folder",
               "swap-destination":"backup","swap-reply":"vault"}
        for mode, name in swaps.items():
            flags=["--allow-inventory"]
            if name=="private-folder":
                flags.extend(["--add-from",root/name])
            if name=="backup":
                flags.extend(["--copy-to",root/name])
            try:
                run(*flags,code=4)
                assert (root/"displaced").exists()
                assert [r[0] for r in requests]==([inventory,chat] if mode=="swap-reply" else [inventory])
            finally:
                if (root/"displaced").exists():
                    (root/name).rename(root/"replacement")
                    (root/"displaced").rename(root/name)
        mode="answer"
        menu(endpoint,0)
        assert [r[0] for r in requests]==[inventory,chat,inventory] and not requests[1][1]["permitted"]
        mode="inventory"
        menu(endpoint,0,"2")
        assert requests[-2][1]["observations"][0]["action"]=="list_models"
        for scope, name, other in (("3","models","drives"),("4","drives","models")):
            mode="list_"+name
            flag="--allow-"+name
            preview=run(flag,"--dry-run","--offline")
            assert not requests and not preview["disclosed"] and not preview["execution"]
            assert preview["inventory"] and preview["permitted"]==[mode]
            assert preview["first_actions"] == [mode]
            assert saved["model_id"] not in str(preview)
            menu("",130,scope)
            assert not requests
            menu(endpoint,0,scope)
            assert requests[-2][1]["observations"][0]["action"]==mode
            result=run(flag)
            assert result["permitted"]==[mode] and result["disclosed"]
            assert [path for path,_ in requests]==[inventory,chat,inventory]*2
            step,=result["inspections"]
            assert step["action"]==mode and set(step["result"])=={name}
            assert [tool["action"] for tool in requests[1][1]["permitted"]]==[mode]
            assert requests[1][1]["permitted"]==requests[4][1]["permitted"]
            assert json.loads(requests[4][1]["observations"][0]["result"])==step["result"]
            if name=="models":
                assert step["result"][name][0]["model_id"]==saved["model_id"]
                assert "free_bytes" not in str(requests)
            else:
                assert step["result"][name][0]["scope"]=="selected"
                assert saved["model_id"] not in str(requests)
            mode="deny-"+other
            run(flag,code=10)
            assert [path for path,_ in requests]==[inventory,chat,inventory]*2
            assert requests[4][1]["observations"]==[{"error":"INVALID_RESPONSE"}]
            assert requests[1][1]["permitted"]==requests[4][1]["permitted"]
            assert saved["model_id"] not in str(requests)
        mode="answer"
        assert run("--dry-run")["first_actions"] == []
        run("--offline",code=5)
        assert not requests
        run("--yes",code=2)
        assert not requests
        cmd[-1]="localhost:8888"
        run(code=10)
        assert not requests
        cmd[-1]=endpoint
        mode="conflicting-media"
        run(code=5)
        assert requests==[(inventory,None)]
        if provider=="lmstudio":
            mode="conflicting-key"
            run(code=10)
            assert requests==[(inventory,None)]
            # Routing ID and key stay constant. Do not forward the listing
            # or repeat the prompt to a changed model or instance.
            mode = "lm-variant"
            run("--allow-inventory", code=4)
            assert [r[0] for r in requests] == [inventory, chat, inventory]
            mode = "lm-retry"
            run(code=4)
            assert [r[0] for r in requests] == [inventory, chat, inventory, inventory]
            mode = "lm-unrelated"
            assert run("--allow-inventory")["reply"] == {"answer": "ok"}
            assert [r[0] for r in requests] == [inventory, chat, inventory] * 2
        for mode in ("unknown","remote","remote-inventory","nested-inventory","inventory-error"):
            run(code=10)
            assert requests==[(inventory,None)]
        for mode in ("nested-reply","ambiguous","nested-changed","late-error","provider-error","mixed-envelope","incomplete","tool-envelope",
                     "missing-stop","conflicting-stop","error-in-message","outer-tool","image-in-message"):
            run("--allow-inventory",code=10)
            assert [r[0] for r in requests]==[inventory,chat,inventory]
        mode="ordinary-text"
        assert run()["reply"]=={"answer":"remote_host cloud"}
        mode="malformed-reply"
        assert run()["reply"]=={"answer":"ok"}
        assert [r[0] for r in requests]==[inventory,chat,inventory]*2
        mode = "invented-capacity"
        assert run("--allow-inventory")["reply"] == {"question": "How much space is available?"}
        assert [r[0] for r in requests] == [inventory, chat, inventory] * 2
        mode = "rejected-target"
        for action in ("plan_check", "check_fit", "plan_remove", "plan_copy", "plan_shrink"):
            flags = ["--allow-inventory"]
            if action == "plan_copy":
                flags.extend(["--copy-to", root/"backup"])
            result = run(*flags)
            assert result["reply"] == {"question": "Which model?"} and not result["inspections"]
            assert "private-rejected-target" not in str(result)
            assert [r[0] for r in requests] == [inventory, chat, inventory] * 2
            assert requests[1][1]["permitted"] and requests[4][1]["permitted"] == []
        if provider=="ollama":
            mode = "context-stable"
            assert run()["reply"] == {"answer": "ok"}
            mode = "context-retry"
            assert run()["reply"] == {"answer": "ok"}
            assert [r[0] for r in requests] == [inventory, chat, inventory] * 2
            mode = "context-retry-change"
            run(code=4)
            assert [r[0] for r in requests] == [inventory, chat, inventory, inventory]
            for mode in ("context-changed", "context-lost"):
                run(code=4)
                assert [r[0] for r in requests] == [inventory, chat, inventory]
            for mode in ("context-negative", "context-string", "context-overflow", "context-zero",
                         "context-null", "name-conflict", "ambiguous-name"):
                run(code=10)
                assert requests==[(inventory,None)]
        mode="answer"
        assert run()["reply"]=={"answer":"ok"}
        assert [r[0] for r in requests]==[inventory,chat,inventory] and not requests[1][1]["permitted"]
        mode = "vague"
        broad_preview([])
        for listing in ("list_models", "list_drives"):
            denied = run("--allow-inventory")
            assert denied["first_actions"] == []
            assert not denied["inspections"] and denied["reply"] == {"question":"Which task?"}
            assert [r[0] for r in requests] == [inventory,chat,inventory]*2
        mode = "budget"
        expected = broad_preview(["list_models", "list_drives", "plan_set"])
        assert run("--allow-inventory")["first_actions"] == expected
        mode = "free-space"
        broad_preview(["list_drives"])
        result = run("--allow-inventory")
        assert result["first_actions"] == ["list_drives"]
        assert result["reply"] == {"answer":"ok"}
        assert [r[0] for r in requests] == [inventory,chat,inventory]*3
        inspection, = result["inspections"]
        assert inspection["action"] == "list_drives"
        assert json.loads(requests[-2][1]["observations"][1]["result"]) == inspection["result"]
        drive, = inspection["result"]["drives"]
        assert set(drive) == {"scope","free_bytes"} and drive["scope"] == "selected"
        assert type(drive["free_bytes"]) is int and drive["free_bytes"] >= 0
        mode="inventory"
        result=run("--allow-inventory")
        assert result["inspections"][0]["action"]=="list_models" and result["disclosed"]
        assert requests[-2][1]["observations"][0]["action"]=="list_models"
        mode="changed"
        run("--allow-inventory",code=4)
        assert [r[0] for r in requests]==[inventory,chat,inventory]
        mode="previews"
        assert not {"get_log","plan_copy","plan_add"} & {tool["action"] for tool in requests[1][1]["permitted"]}
        flags=["--allow-inventory","--add-from",root/"private-folder","--copy-to",root/"backup","--allow-log"]
        plan=run(*flags,"--dry-run")
        assert not requests and str(root) not in str(plan)
        assert {"get_log","plan_copy","plan_add"} <= set(plan["permitted"])
        assert "plan_copy" not in plan["first_actions"]
        reviewed = run(*flags)
        assert reviewed["first_actions"] == plan["first_actions"]
        audit=reviewed["inspections"]
        assert [entry["action"] for entry in audit]==["list_models","plan_add","get_log","plan_copy"]
        for entry in [audit[1],audit[3]]:
            assert entry["result"]["preview_only"] and entry["result"]["requires_approval"]
        mode="job"
        flags=["--allow-inventory","--allow-job",ticket]
        run("--allow-inventory",code=10)
        assert all("get_job" not in [t["action"] for t in ctx["permitted"]] for _,ctx in requests if ctx)
        cmd[2]=root/"backup"
        run(*flags,code=10)
        assert not requests
        cmd[2]=root/"vault"
        status=run(*flags)["inspections"][0]["result"]
        assert status["state"]=="succeeded" and "job_id" not in status
        assert ticket not in str(requests) and job["job_id"] not in str(requests)
        mode="foreign"
        run(*flags,code=2)
        mode = "listed-check"
        expected = broad_preview(["list_models", "list_drives"])
        listed = run("--allow-inventory")
        assert listed["first_actions"] == expected
        audit = listed["inspections"]
        assert [entry["action"] for entry in audit] == ["list_models", "plan_check"]
        assert audit[-1]["result"] == dict(action="check", model_id=saved["model_id"],
                                           effect="look", intact=True, repair=False)
        mode = "wrong-id"
        denied = run("--allow-inventory")
        assert denied["reply"] == {"question":"Which model?"}
        assert [entry["action"] for entry in denied["inspections"]] == ["list_models"]
        assert wrong_id not in str(denied)
        assert [r[0] for r in requests] == [inventory,chat,inventory]*3
        mode="check"
        expected = broad_preview(["list_models", "list_drives", "check_fit", "plan_check",
                                  "plan_remove", "plan_shrink"])
        selected = run("--allow-inventory")
        assert selected["first_actions"] == expected
        checked=selected["inspections"][0]["result"]
        assert checked["intact"] and not checked["repair"] and "plan_id" not in checked
        assert "private-folder" not in str(requests) and "private-file" not in str(requests)
        payload,=(root/"vault"/"models").glob("*/*/files/private-file")
        prior=payload.read_bytes()
        previous=payload.stat()
        try:
            payload.write_bytes(b"x"*len(prior))
            run("--allow-inventory",code=6)
            assert payload.read_bytes()==b"x"*len(prior)
            assert len(requests)==3
        finally:
            payload.write_bytes(prior)
            os.utime(payload,ns=(previous.st_atime_ns,previous.st_mtime_ns))
        mode="limit"
        limited=run("--allow-inventory")
        assert limited["step_limit"] and limited["reply"] is None and limited["next"]
        assert len(limited["inspections"])==6 and [r[0] for r in requests]==[inventory,chat,inventory]*6
        assert limited["summary"]==dict(completed_inspections=6, rejected_replies=0,
            approval_previews=0, blocked_previews=0, unresolved=["no_final_reply"])
        assert limited["next"]==["rlq --offline list"]
        mode="mixed-limit"
        extra=["--allow-inventory","--add-from",root/"private-folder"]
        mixed=run(*extra)
        assert mixed["summary"]==dict(completed_inspections=5, rejected_replies=1,
            approval_previews=5, blocked_previews=0, unresolved=["no_final_reply","approval_required"])
        assert mixed["next"]==["rlq --help"]
        assert "private-folder" not in str(mixed) and "apply_plan" not in str(mixed)
        human=subprocess.run([*cmd[:3],*cmd[4:],*extra],env=env,capture_output=True,timeout=15,check=True)
        assert b"Try  rlq --help" in human.stdout and b"Rejected replies  1" in human.stdout
        assert b"Previews requiring approval  5" in human.stdout and b"sentinel" not in human.stdout
        mode="deny"
        run(code=10)
        assert len([r for r in requests if r[0]==chat])==2
        mode="redirect"
        run(code=5)
        assert len(requests)==2
        mode="oversize"
        run(code=5)
        assert len(requests)==2
        server.shutdown()
        print(provider,"scope, local selection, read-only inspection, retry, redirects and bounds passed")


if sys.argv[1:] not in ([], ["--lmstudio"]):
    raise SystemExit("usage: local_ask.py [--lmstudio]")
with tempfile.TemporaryDirectory() as tmp:
    root=Path(tmp).resolve()
    subprocess.run(["target/debug/rlq","--vault",root/"vault","vault","create","--yes"],
        env=dict(RELIQUARY_HOME=str(root/"home")),check=True,capture_output=True)
    folder=root/"private-folder"
    folder.mkdir()
    (folder/"private-file").write_text("secret data")
    for vault, args in [("backup",["vault","create"]),("vault",["add",folder])]:
        subprocess.run(["target/debug/rlq","--vault",root/vault,*args,"--yes"],
            env=dict(RELIQUARY_HOME=str(root/"home")),check=True,capture_output=True)
    env=dict(RELIQUARY_HOME=str(root/"home"),HOME=str(root),RELIQUARY_OFFLINE="1",NO_COLOR="1")
    with client(env,root/"vault","--level","save","--copy-to",root/"backup") as (call,_):
        saved,=call("list_models",{})["models"]
        ticket=call("plan_copy",{"model_id":saved["model_id"]})["plan_id"]
        call("request_approval",dict(plan_id=ticket))
        approve(env,ticket,ticket,0)
        job=call("apply_plan",dict(plan_id=ticket))
        deadline=time.monotonic()+15
        while call("get_job",job)["state"]!="succeeded":
            assert time.monotonic()<deadline
            time.sleep(.05)
    def snapshot():
        return {p:p.stat().st_mtime_ns for p in root.rglob("*")}
    (root/"replacement").mkdir(mode=0o700)
    before=snapshot()
    if not sys.argv[1:]:
        trial(root,"ollama",11434,"/api/ps","/api/chat")
    trial(root,"lmstudio",1234,"/api/v1/models","/v1/chat/completions")
    assert before==snapshot()
