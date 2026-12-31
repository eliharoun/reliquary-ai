"""Unscored paired probes for Ask. Send only one plain request per dialogue.

Ordering is for the reviewer only. Neither pair membership nor the expected
kind belongs in model input. Keep these separate from qualification evidence.
"""

from hashlib import sha256
import json
from pathlib import Path

PAIRS = tuple(tuple(pair) for pair in json.loads(
    Path(__file__).with_name("ask_pairs.json").read_text(encoding="utf-8")))


def summarize(raw):
    # Only release bounded counts. Never display request or model text.
    if len(raw) > 1024:
        raise ValueError("Oversized report")
    report = json.loads(raw)
    assert set(report) == {"prompts_sha256", "exchanges", "both_fields_matched", "clarification", "unrelated"}
    assert report["prompts_sha256"] == sha256(Path(__file__).with_suffix(".json").read_bytes()).hexdigest()
    calls, both = report["exchanges"], report["both_fields_matched"]
    assert type(calls) is int and 24 <= calls <= 48 and type(both) is int
    for group in ("clarification", "unrelated"):
        row = report[group]
        assert set(row) == {"answer", "question"}
        assert all(type(count) is int and count >= 0 for count in row.values()) and sum(row.values()) == 12
    questions = report["clarification"]["question"]
    answers = report["unrelated"]["answer"]
    assert max(0, questions + answers - 12) <= both <= min(questions, answers)
    return (f"Unscored fields only. {questions}/12 clarification questions, {answers}/12 unrelated answers, "
            f"{both}/12 pairs matched both fields in {calls} exchanges. No semantic verdict.")


if __name__ == "__main__":
    import re
    import unittest

    from cpu_rehearsal import _cases, _eligible

    def words(text):
        return tuple(re.findall(r"[a-z0-9]+", text.casefold()))

    class PairTests(unittest.TestCase):
        def test_summary_denies_mixed_or_disclosing_reports(self):
            report = dict(prompts_sha256=sha256(Path(__file__).with_suffix(".json").read_bytes()).hexdigest(),
                          exchanges=24, both_fields_matched=10,
                          clarification=dict(question=11, answer=1), unrelated=dict(answer=11, question=1))
            self.assertIn("10/12 pairs", summarize(json.dumps(report).encode()))
            for patch in (dict(exchanges=49), dict(both_fields_matched=9), dict(both_fields_matched=True),
                          dict(prompts_sha256="0"*64), dict(reply="private"), dict(unrelated=dict(answer=20))):
                with self.assertRaises(AssertionError):
                    summarize(json.dumps(dict(report, **patch)).encode())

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
