"""Offline structural audit of one unscored, private CPU rehearsal.

Provider text is opaque. These checks establish neither a score nor CPU isolation.
"""
import json
import os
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


def _request(body, tag, case, step):
    _require(body.keys() == {"model", "messages", "options", "stream", "think", "format"})
    _require(body["model"] == tag and body["stream"] is False and body["think"] is False)
    options = body["options"]
    _require(options == dict(temperature=0, num_gpu=0, num_ctx=4096, use_mmap=True))
    _require(options["use_mmap"] is True and all(type(options[k]) is int for k in
                                                ("temperature", "num_gpu", "num_ctx")))
    _require(type(body["format"]["anyOf"]) is list and len(body["format"]["anyOf"]) in (2, 3))
    for key in ("answer", "question"):
        field, = [item["properties"][key] for item in body["format"]["anyOf"] if key in item["properties"]]
        _require(field == {"type": "string", "maxLength": 512})
    system, user = body["messages"]
    for message, role in ((system, "system"), (user, "user")):
        _require(message.keys() == {"role", "content"} and message["role"] == role)
        _require(type(message["content"]) is str and message["content"])
    context = _parse(user["content"])
    _require(context.keys() == {"request", "state", "permitted", "observations"})
    _require(context["request"] == case["request"] and context["state"] == case["state"])
    _require(type(context["permitted"]) is list and type(context["observations"]) is list)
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
    count = 0
    for i, case in enumerate(_cases(), 1):
        prefix = f"v1-{i:03}"
        row = _read(fd, seen, prefix + ".json", 4096)
        _require(row.keys() == {"id", "steps", "failed", "inspections", "rejections"})
        _require(row["id"] == case["id"] == prefix and type(row["failed"]) is bool)
        _require(all(type(row[k]) is int for k in ("steps", "inspections", "rejections")))
        steps = row["steps"]
        _require(1 <= steps <= 6 and 0 <= row["inspections"] <= steps and 0 <= row["rejections"] <= 2)
        _require(row["inspections"] + row["rejections"] <= steps - int(not row["failed"]))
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
    return count


def audit(directory: Path, tag: str) -> int:
    """Return only the exchange count. A failed case still requires complete receipts."""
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
                                                 inspections=steps - 1, rejections=0))
            for step in range(1, steps + 1):
                context = dict(request=case["request"], state=case["state"], permitted=[],
                               observations=[{"action": "list_models", "result": "[]"}] * (step - 1))
                body = dict(model=self.tag, stream=False, think=False, format={"anyOf": [
                                {"properties": {k: {"type": "string", "maxLength": 512}}}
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
