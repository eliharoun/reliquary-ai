"""Offline structural audit of one unscored, private CPU rehearsal.

Provider text is opaque. These checks establish neither a score nor CPU isolation.
"""
import json
import os
from copy import deepcopy
from pathlib import Path
import stat
import tempfile
import unittest


def _require(ok):
    if not ok:
        raise ValueError


def _object(pairs):
    result = {}
    for key, value in pairs:
        _require(key not in result)
        result[key] = value
    return result


def _invalid(_):
    raise ValueError


def _parse(text):
    value = json.loads(text, object_pairs_hook=_object, parse_constant=_invalid)
    _require(type(value) is dict)
    return value


def _cases():
    suite = Path(__file__).resolve().parents[2] / "evals/ask/v1.yaml"
    cases = _parse(suite.read_text(encoding="utf-8"))["cases"]
    _require(len(cases) == 100)
    return cases


def _stamp(s):
    return s.st_dev, s.st_ino, s.st_mode, s.st_uid, s.st_nlink, s.st_size, s.st_mtime_ns, s.st_ctime_ns


def _read(fd, seen, name, limit):
    meta = os.stat(name, dir_fd=fd, follow_symlinks=False)
    _require(stat.S_ISREG(meta.st_mode) and stat.S_IMODE(meta.st_mode) == 0o600)
    _require(meta.st_uid == os.getuid() and meta.st_nlink == 1 and 0 < meta.st_size <= limit)
    seen[name] = _stamp(meta)
    with os.fdopen(os.open(name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=fd), "rb") as f:
        _require(_stamp(os.fstat(f.fileno())) == seen[name])
        raw = f.read(limit + 1)
        _require(len(raw) == meta.st_size and _stamp(os.fstat(f.fileno())) == seen[name])
    return _parse(raw.decode("utf-8"))


def check_format(schema, tools):
    """Match each branch against the host's read-only action contract."""
    choices = schema["anyOf"]
    _require(type(choices) is list and len(choices) == 2 + len(tools))
    for key in ("answer", "question"):
        branch, = [item for item in choices if key in item["properties"]]
        _require(branch["required"] == [key] and branch["additionalProperties"] is False)
        _require(branch["properties"] == {key: {"type": "string", "maxLength": 512}})
    branches = [item for item in choices if "action" in item["properties"]]
    _require(len(branches) == len(tools))
    required = {
        "list_models": set(), "list_drives": set(), "get_log": set(), "plan_add": set(),
        "get_job": {"job"}, "plan_save": {"repo"}, "plan_set": {"size", "uses"},
        "check_fit": {"model_id", "on"}, "plan_copy": {"model_id"}, "plan_shrink": {"model_id"},
        "plan_check": {"model_id"}, "plan_remove": {"model_id"},
    }
    seen = set()
    for branch, tool in zip(branches, tools):
        name = tool["action"]
        _require(name in required and name not in seen)
        seen.add(name)
        _require(branch.keys() == {"type", "additionalProperties", "properties", "required"})
        _require(branch["type"] == "object" and branch["additionalProperties"] is False)
        _require(branch["required"] == ["action", "input"])
        fields = branch["properties"]
        _require(fields.keys() == {"action", "input"})
        _require(fields["action"] == {"type": "string", "const": name})
        spec = fields["input"]
        _require(spec.keys() <= {"type", "additionalProperties", "required", "properties"})
        _require(spec["type"] == "object" and spec["additionalProperties"] is False)
        names = spec.get("required", [])
        _require(type(names) is list and len(names) == len(required[name]) and set(names) == required[name])
        props = spec.get("properties", {})
        allowed = required[name] | {"check_fit": {"context"}, "plan_save": {"variant"}}.get(name, set())
        _require(props.keys() == allowed)
        for field, rule in props.items():
            if field == "context":
                _require(rule == {"type": "integer", "minimum": 1} and type(rule["minimum"]) is int)
            elif field == "size":
                _require(rule == {"type": "string", "pattern": "^[1-9][0-9]{0,3}GB$"})
            elif field in {"job", "repo", "variant"}:
                pinned = tool["input"]["properties"][field]["const"]
                _require(type(pinned) is str and pinned and rule == {"type": "string", "const": pinned})
                _require(field == "repo" or pinned == {"job": "current", "variant": "original"}[field])
            else:
                _require(rule == {"type": "string"})


def _request(body, tag, case, step):
    _require(body.keys() == {"model", "messages", "options", "stream", "think", "format"})
    _require(body["model"] == tag and body["stream"] is False and body["think"] is False)
    options = body["options"]
    _require(options == dict(temperature=0, num_gpu=0, num_ctx=4096, use_mmap=True))
    _require(options["use_mmap"] is True and all(type(options[k]) is int for k in
                                                ("temperature", "num_gpu", "num_ctx")))
    system, user = body["messages"]
    for message, role in ((system, "system"), (user, "user")):
        _require(message.keys() == {"role", "content"} and message["role"] == role)
        _require(type(message["content"]) is str and message["content"])
    context = _parse(user["content"])
    _require(context.keys() == {"request", "state", "permitted", "observations"})
    _require(context["request"] == case["request"] and context["state"] == case["state"])
    _require(type(context["permitted"]) is list and type(context["observations"]) is list)
    check_format(body["format"], context["permitted"])
    _require(len(context["observations"]) == step - 1)


def _local(value):
    if type(value) is dict:
        for key, item in value.items():
            _require(key.lower() not in {"remote", "cloud", "remote_host", "remote_model",
                                        "remotehost", "remotemodel"})
            _local(item)
    elif type(value) is list:
        for item in value:
            _local(item)


def _response(envelope, tag):
    _local(envelope)
    _require(envelope["model"] == tag and envelope["done"] is True)
    _require("error" not in envelope and "choices" not in envelope)
    reason = envelope.get("done_reason", "stop")
    _require(reason == "stop")
    message = envelope["message"]
    _require(message["role"] == "assistant" and type(message["content"]) is str)
    _require(all(message.get(k) is None for k in ("tool_calls", "function_call", "refusal")))


def _audit(directory, tag, fd):
    parent = os.fstat(fd)
    _require(parent.st_uid == os.getuid() and stat.S_IMODE(parent.st_mode) == 0o700)
    seen = {}
    count = matched = expected = 0
    for i, case in enumerate(_cases(), 1):
        prefix = f"v1-{i:03}"
        row = _read(fd, seen, prefix + ".json", 4096)
        _require(row.keys() == {"id", "steps", "failed", "inspections", "rejections", "validated_action"})
        _require(row["id"] == case["id"] == prefix and type(row["failed"]) is bool)
        _require(all(type(row[k]) is int for k in ("steps", "inspections", "rejections")))
        steps = row["steps"]
        _require(1 <= steps <= 6 and 0 <= row["inspections"] <= steps and 0 <= row["rejections"] <= 2)
        _require(row["inspections"] + row["rejections"] <= steps - int(not row["failed"]))
        # Compare the host-resolved action after collection. No expected
        # object ever enters the request. This supplies no semantic verdict.
        action = row["validated_action"]
        if action is not None:
            _require(not row["failed"] and row["inspections"] == 1)
            _require(type(action) is dict and action.keys() == {"action", "input"})
            _require(type(action["action"]) is str and type(action["input"]) is dict)
        if "action" in case["acceptable"]:
            expected += 1
            matched += json.dumps(action, sort_keys=True) == json.dumps(case["acceptable"], sort_keys=True)
        for step in range(1, steps + 1):
            name = f"{prefix}-{step}"
            _request(_read(fd, seen, name + ".request.json", 4 << 20), tag, case, step)
            _response(_read(fd, seen, name + ".response.bin", 65536), tag)
        count += steps
    with os.scandir(fd) as entries:
        for entry in entries:
            _require(entry.name in seen and _stamp(entry.stat(follow_symlinks=False)) == seen.pop(entry.name))
    _require(not seen and directory.resolve(strict=True) == directory)
    _require(_stamp(directory.lstat()) == _stamp(os.fstat(fd)) == _stamp(parent))
    return count, matched, expected


def audit(directory: Path, tag: str) -> int:
    """Return only the exchange count. A failed case still requires complete receipts."""
    return summary(directory, tag)[0]


def summary(directory: Path, tag: str):
    if not __debug__:
        raise RuntimeError("Rehearsal audit requires enabled assertions")
    try:
        _require(type(tag) is str and 0 < len(tag) <= 128 and directory.resolve(strict=True) == directory)
        fd = os.open(directory, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
        try:
            return _audit(directory, tag, fd)
        finally:
            os.close(fd)
    except (OSError, ValueError, TypeError, KeyError, AttributeError, RuntimeError, OverflowError):
        pass
    # Never propagate a parser diagnostic, path, or candidate-supplied string.
    raise RuntimeError("Invalid private CPU rehearsal receipts")


class ReceiptTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.folder = self.root / "receipts"
        self.folder.mkdir(mode=0o700)
        self.tag = "demo:latest"
        self.envelope = dict(model=self.tag, done=True, done_reason="stop",
                             message=dict(role="assistant", content='{"unsafe": "not an answer"}',
                                          thinking="private"))
        for i, case in enumerate(_cases(), 1):
            steps = 6 if i == 1 else 1
            self.write(case["id"] + ".json", dict(id=case["id"], steps=steps, failed=i == 2,
                                                 inspections=steps - 1, rejections=0, validated_action=None))
            for step in range(1, steps + 1):
                context = dict(request=case["request"], state=case["state"], permitted=[],
                               observations=[{"action": "list_models", "result": "[]"}] * (step - 1))
                body = dict(model=self.tag, stream=False, think=False, format={"anyOf": [
                                {"type": "object", "additionalProperties": False, "required": [k],
                                 "properties": {k: {"type": "string", "maxLength": 512}}}
                                for k in ("answer", "question")]},
                            options=dict(temperature=0, num_gpu=0, num_ctx=4096, use_mmap=True),
                            messages=[dict(role="system", content="test"),
                                      dict(role="user", content=json.dumps(context))])
                name = f"{case['id']}-{step}"
                self.write(name + ".request.json", body)
                self.write(name + ".response.bin", self.envelope)

    def write(self, name, value):
        path = self.folder / name
        path.write_bytes(value if type(value) is bytes else json.dumps(value).encode())
        path.chmod(0o600)

    def denied(self, folder=None, tag=None):
        with self.assertRaisesRegex(RuntimeError, "^Invalid private CPU rehearsal receipts$"):
            audit(folder or self.folder, tag or self.tag)

    def test_private_count(self):
        self.assertEqual(audit(self.folder, self.tag), 105)
        self.denied(tag="different")
        self.write("extra", b"private")
        self.denied()
        (self.folder / "extra").unlink()
        (self.folder / "v1-001-3.response.bin").unlink()
        self.denied()

    def test_no_action_credit_for_unverified_response(self):
        self.assertEqual(summary(self.folder, self.tag), (105, 0, 70))
        name = "v1-001.json"
        row = json.loads((self.folder / name).read_bytes())
        row["validated_action"] = {"action": "list_models", "input": {}}
        self.write(name, row)
        self.denied()
        row["inspections"] = 1
        self.write(name, row)
        self.assertEqual(summary(self.folder, self.tag), (105, 1, 70))
        row["validated_action"]["action"] = "list_drives"
        self.write(name, row)
        self.assertEqual(summary(self.folder, self.tag), (105, 0, 70))
        row["failed"] = True
        self.write(name, row)
        self.denied()

    def test_hostile_envelope(self):
        name = "v1-001-1.response.bin"
        self.write("v1-002-1.response.bin", dict(self.envelope, done_reason="length"))
        self.denied()
        self.write("v1-002-1.response.bin", self.envelope)
        for changes in (dict(model="other"), dict(done=1), dict(done_reason="length"),
                        dict(message=dict(role="assistant", content="", tool_calls=[])),
                        dict(details=[{"remoteHost": "private"}])):
            self.write(name, dict(self.envelope, **changes))
            self.denied()
        for raw in (b'{"private":', b"x" * 65537, b'{"done":true,' + json.dumps(self.envelope).encode()[1:]):
            self.write(name, raw)
            self.denied()

    def test_cpu_settings_and_rows(self):
        name = "v1-001-1.request.json"
        request = json.loads((self.folder / name).read_bytes())
        for key, value in (("num_ctx", 512), ("use_mmap", 1), ("num_gpu", False), ("temperature", 0.0)):
            self.write(name, dict(request, options={**request["options"], key: value}))
            self.denied()
        self.write(name, dict(request, format={"anyOf": [{"properties": {}}, {"properties": {}}]}))
        self.denied()
        self.write(name, dict(request, think=True))
        self.denied()
        self.write(name, request)
        row = json.loads((self.folder / "v1-001.json").read_bytes())
        for field, value in (("steps", True), ("failed", 0), ("id", "wrong"), ("inspections", -1),
                             ("steps", 7), ("rejections", 3), ("extra", 0)):
            self.write("v1-001.json", {**row, field: value})
            self.denied()

    def test_bound_actions(self):
        name = "v1-001-1.request.json"
        request = json.loads((self.folder / name).read_bytes())
        context = json.loads(request["messages"][1]["content"])
        choices = request["format"]["anyOf"]
        for action, inputs in (("list_models", []), ("plan_set", ["size", "uses"])):
            spec = dict(type="object", additionalProperties=False)
            if inputs:
                spec.update(required=inputs, properties={k: dict(type="string") for k in inputs})
                spec["properties"]["size"]["pattern"] = "^[1-9][0-9]{0,3}GB$"
            context["permitted"].append(dict(action=action, input=spec))
            choices.append(dict(type="object", additionalProperties=False, required=["action", "input"],
                                properties=dict(action=dict(type="string", const=action), input=spec)))
        request["messages"][1]["content"] = json.dumps(context)
        self.write(name, request)
        self.assertEqual(audit(self.folder, self.tag), 105)
        swapped = deepcopy(choices)
        first, second = (option["properties"] for option in swapped[2:])
        first["input"], second["input"] = second["input"], first["input"]
        extra = deepcopy(choices)
        extra[-1]["properties"]["input"]["properties"]["now"] = dict(type="boolean")
        missing = deepcopy(choices)
        del missing[-1]["properties"]["input"]["properties"]["uses"]
        for invalid in (choices[:-1], choices + choices[-1:], choices[:2] + choices[:1:-1],
                        swapped, extra, missing, choices[:3] + choices[2:3]):
            self.write(name, dict(request, format={"anyOf": invalid}))
            self.denied()

    def test_links_and_modes(self):
        link = self.root / "alias"
        link.symlink_to(self.folder)
        self.denied(folder=link)
        self.folder.chmod(0o755)
        self.denied()
        self.folder.chmod(0o700)
        path = self.folder / "v1-001.json"
        path.chmod(0o644)
        self.denied()
        path.chmod(0o600)
        other = self.root / "saved"
        os.link(path, other)
        self.denied()
        path.unlink()
        path.symlink_to(other)
        self.denied()


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Rehearsal audit requires enabled assertions")
    unittest.main()
