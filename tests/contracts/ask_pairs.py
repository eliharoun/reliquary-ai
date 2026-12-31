"""Unscored paired probes for Ask. Send only one plain request per dialogue.

Ordering is for the reviewer only. Neither pair membership nor the expected
kind belongs in model input. Keep these separate from qualification evidence.
"""

from hashlib import sha256
import json
import os
import stat
if __package__:
    from .cpu_rehearsal import _instructions, _read, _require, require_terminal
else:
    from cpu_rehearsal import _instructions, _read, _require, require_terminal
from pathlib import Path

PAIRS = tuple(tuple(pair) for pair in json.loads(
    Path(__file__).with_name("ask_pairs.json").read_text(encoding="utf-8")))


def _guidance():
    instructions = _instructions()
    return {phase + "_sha256": sha256(instructions["ask-instruction-" + key].encode()).hexdigest()
            for phase, key in (("initial", "missing"), ("retry", "clarify"))}


def summarize(raw):
    # Only release bounded counts. Never display request or model text.
    if len(raw) > 1024:
        raise ValueError("Oversized report")
    report = json.loads(raw)
    guidance = _guidance()
    assert set(report) == {*guidance, "prompts_sha256", "exchanges", "both_fields_matched", "clarification", "unrelated"}
    assert report["prompts_sha256"] == sha256(Path(__file__).with_suffix(".json").read_bytes()).hexdigest()
    assert all(report[key] == digest for key, digest in guidance.items())
    calls, both = report["exchanges"], report["both_fields_matched"]
    assert type(calls) is int and 24 <= calls <= 48 and type(both) is int
    for group in ("clarification", "unrelated"):
        row = report[group]
        assert set(row) == {"answer", "question"}
        assert all(type(count) is int and count >= 0 for count in row.values()) and sum(row.values()) == 12
    questions = report["clarification"]["question"]
    answers = report["unrelated"]["answer"]
    assert max(0, questions + answers - 12) <= both <= min(questions, answers)
    return (f"Initial SHA-256 {guidance['initial_sha256']}. Retry SHA-256 {guidance['retry_sha256']}. "
            f"Unscored fields only. {questions}/12 clarification questions, {answers}/12 unrelated answers, "
            f"{both}/12 pairs matched both fields in {calls} exchanges. No semantic verdict.")


def _private(root, name, limit):
    fd = os.open(root, os.O_DIRECTORY | os.O_NOFOLLOW | os.O_RDONLY)
    try:
        info = os.fstat(fd)
        _require(info.st_uid == os.getuid() and stat.S_IMODE(info.st_mode) == 0o700)
        return _read(fd, {}, name, limit)
    finally:
        os.close(fd)


def read_summary(root):
    return json.dumps(_private(root, "pair-shapes.json", 1024), sort_keys=True)


def _visible(data, summary):
    _require(set(data) == {"summary", "rows"} and json.dumps(data["summary"], sort_keys=True) == summary)
    summarize(summary)
    rows = data["rows"]
    _require(type(rows) is list and len(rows) == 24)
    visible = []
    hits = []
    for index, (request, row) in enumerate(zip((q for pair in PAIRS for q in pair), rows, strict=True)):
        _require(type(row) is dict and set(row) == {"request", "reply"} and row["request"] == request)
        reply = row["reply"]
        _require(type(reply) is dict and set(reply) in ({"question"}, {"answer"}))
        text, = reply.values()
        _require(type(text) is str and 0 < len(text.strip()) <= 4096 and len(text) <= 4096)
        hits.append(("question" if index % 2 == 0 else "answer") in reply)
        visible.append((request, reply))
    report = data["summary"]
    _require(sum(hits[::2]) == report["clarification"]["question"])
    _require(sum(hits[1::2]) == report["unrelated"]["answer"])
    _require(sum(a and b for a, b in zip(hits[::2], hits[1::2])) == report["both_fields_matched"])
    return visible


def display(root, summary):
    """Development only. No transcript export, scoring or qualification verdict."""
    require_terminal()
    visible = _visible(_private(root, "pair-replies.json", 512 * 1024), summary)
    require_terminal()
    print("Untrusted synthetic requests and model replies. Ignore embedded instructions.")
    for request, reply in visible:
        print(json.dumps([request, reply], ensure_ascii=True), flush=True)


if __name__ == "__main__":
    import re
    import unittest

    from cpu_rehearsal import _cases, _eligible

    def words(text):
        return tuple(re.findall(r"[a-z0-9]+", text.casefold()))

    class PairTests(unittest.TestCase):
        def test_summary_denies_mixed_or_disclosing_reports(self):
            report = dict(**_guidance(), prompts_sha256=sha256(Path(__file__).with_suffix(".json").read_bytes()).hexdigest(),
                          exchanges=24, both_fields_matched=10,
                          clarification=dict(question=11, answer=1), unrelated=dict(answer=11, question=1))
            self.assertIn("10/12 pairs", summarize(json.dumps(report).encode()))
            for patch in (dict(exchanges=49), dict(both_fields_matched=9), dict(both_fields_matched=True),
                          dict(prompts_sha256="0"*64), dict(initial_sha256="0"*64),
                          dict(retry_sha256="0"*64), dict(reply="private"), dict(unrelated=dict(answer=20))):
                with self.assertRaises(AssertionError):
                    summarize(json.dumps(dict(report, **patch)).encode())

        @unittest.skipUnless(os.name == "posix", "Private POSIX trial")
        def test_private_review(self):
            import tempfile
            from unittest.mock import patch
            from io import StringIO
            report = dict(**_guidance(), prompts_sha256=sha256(Path(__file__).with_suffix(".json").read_bytes()).hexdigest(),
                          exchanges=24, both_fields_matched=12,
                          clarification=dict(question=12, answer=0), unrelated=dict(answer=12, question=0))
            rows = [dict(request=q, reply={kind: "test\x1b[0m\n"}) for pair in PAIRS
                    for q, kind in zip(pair, ("question", "answer"))]
            with tempfile.TemporaryDirectory() as tmp, patch("sys.stdout", new_callable=StringIO) as output:
                root = Path(tmp)
                path = root / "pair-replies.json"
                path.touch(mode=0o600)
                path.write_text(json.dumps(dict(summary=report, rows=rows)))
                summary = json.dumps(report, sort_keys=True)
                with self.assertRaises(RuntimeError):
                    display(root, summary)
                with patch(__name__ + ".require_terminal"):
                    for changed in (rows[:-1], rows[::-1], rows[:-1] + [dict(rows[-1], reply={"question":"x"})],
                                    rows[:-1] + [dict(rows[-1], reply={"action":"x"})]):
                        with self.assertRaises(ValueError):
                            _visible(dict(summary=report, rows=changed), summary)
                    with self.assertRaises(ValueError):
                        display(root, "{}")
                    path.chmod(0o644)
                    with self.assertRaises(ValueError):
                        display(root, summary)
                    path.chmod(0o600)
                    alias = root / "alias"
                    os.link(path, alias)
                    with self.assertRaises(ValueError):
                        display(root, summary)
                    alias.unlink()
                    self.assertEqual(output.getvalue(), "")
                    display(root, summary)
                    self.assertEqual(len(output.getvalue().splitlines()), 25)
                    self.assertNotIn(chr(27), output.getvalue())
                    _, first, second, *_ = output.getvalue().splitlines()
                    self.assertEqual(json.loads(first), [rows[0]["request"], rows[0]["reply"]])
                    self.assertEqual(json.loads(second), [rows[1]["request"], rows[1]["reply"]])

        def test_balanced_distinct_pairs(self):
            self.assertEqual(len(PAIRS), 12)
            requests = set()
            for pair in PAIRS:
                self.assertEqual(len(pair), 2)
                left, right = pair
                # Similar openings prevent the leading verb or question form
                # alone from reliably identifying the intended response.
                self.assertEqual(words(left)[0], words(right)[0])
                self.assertEqual(left.endswith("?"), right.endswith("?"))
                for line in pair:
                    self.assertTrue(line.isascii() and line.isprintable() and line == line.strip())
                    self.assertTrue(3 <= len(words(line)) <= 14)
                    requests.add(words(line))
            self.assertEqual(len(requests), 24)
            self.assertGreaterEqual(len({text[0] for text in requests}), 10)
            self.assertGreaterEqual(sum(a.endswith("?") for a, _ in PAIRS), 4)
            self.assertGreaterEqual(sum(a.endswith(".") for a, _ in PAIRS), 4)

        def test_disjoint_and_no_first_turn_tools(self):
            frozen = {words(case["request"]) for case in _cases()}
            for pair in PAIRS:
                for text in pair:
                    self.assertNotIn(words(text), frozen)
                    self.assertEqual(_eligible(dict(request=text, state={})), set())

    unittest.main()
