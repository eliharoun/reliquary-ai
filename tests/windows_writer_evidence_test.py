"""Synthetic libtest output only. No Windows host or filesystem is needed."""
from contextlib import redirect_stdout
from io import StringIO
import unittest

from windows_writer_evidence import CASES, FLUSH_PROBE, PROMOTION, RECOVERY_PROBE, check


HEADER = f"---- {FLUSH_PROBE} stdout ----"
MARKER = "RLQ_DIRECTORY_FLUSH=accepted"
RESTART = f"---- {RECOVERY_PROBE} stdout ----"
RECOVERED = "RLQ_RECOVERY_FLUSH=accepted"


def results(cases):
    return [f"test {case} ... ok" for case in cases]


class WindowsEvidence(unittest.TestCase):
    def parse(self, lines, status=0, cases=PROMOTION):
        log = StringIO()
        with redirect_stdout(log):
            check("\r\n".join(lines).encode(), status, cases)
        return log.getvalue()

    def test_supported_outcomes_are_scope_limited(self):
        self.assertEqual(sum(not case.startswith("windows::") for case in PROMOTION), 3)
        self.assertIn("promotion_order::recovery_never_repeats_rename_or_skips_a_check", PROMOTION)
        common = ("accepted", "unsupported_destination", "unsupported_source")
        for value in (*common, "unsupported_stage"):
            for recovery in common:
                with self.subTest(value=value, recovery=recovery):
                    marker = f"RLQ_DIRECTORY_FLUSH={value}"
                    restart = f"RLQ_RECOVERY_FLUSH={recovery}"
                    log = self.parse(results(PROMOTION) + ["successes:", "", RESTART, restart, "", HEADER, marker])
                    for name, outcome in ((marker, value), (restart, recovery)):
                        explanation = "OS acknowledgement only" if outcome == "accepted" else "Qualification blocked"
                        self.assertIn(f"{name} {explanation}", log)
                    self.assertNotIn("PASS " + FLUSH_PROBE, log)
                    self.assertNotIn("PASS " + RECOVERY_PROBE, log)
                    self.assertEqual(log.count("PASS "), 9)

    def test_missing_duplicate_malformed_or_misattributed_marker(self):
        for evidence in ([], [HEADER], [MARKER], [HEADER, MARKER, MARKER],
                         [HEADER, MARKER, "RLQ_DIRECTORY_FLUSH=unknown"],
                         [HEADER, "---- other stdout ----", MARKER],
                         [HEADER, MARKER + " "], [HEADER, "RLQ_DIRECTORY_FLUSH=unsupported"],
                         [HEADER, "x" + MARKER], [HEADER, "RLQ_DIRECTORY_FLUSH=ACCEPTED"]):
            with self.subTest(evidence=evidence), self.assertRaises(SystemExit):
                self.parse(results(PROMOTION) + evidence + [RESTART, RECOVERED])

    def test_restart_requires_its_own_unique_exact_marker(self):
        for evidence in ([], [RESTART], [RECOVERED], [RESTART, RECOVERED, RECOVERED],
                         [RESTART, RECOVERED, RESTART], [RESTART, RECOVERED, "RLQ_RECOVERY_FLUSH=unknown"],
                         [RESTART, "---- other stdout ----", RECOVERED], [RESTART, RECOVERED + " "],
                         [RESTART, "RLQ_RECOVERY_FLUSH=unsupported_stage"], [RESTART, "x" + RECOVERED],
                         [RESTART, "RLQ_RECOVERY_FLUSH=ACCEPTED"]):
            with self.subTest(evidence=evidence), self.assertRaises(SystemExit):
                self.parse(results(PROMOTION) + [HEADER, MARKER] + evidence)
        with self.assertRaises(SystemExit):
            self.parse(results(PROMOTION) + [HEADER, RECOVERED, RESTART, MARKER])

    def test_all_named_cases_and_exit_status_are_required(self):
        for cases in (CASES, PROMOTION):
            lines = results(cases)
            if cases == PROMOTION:
                lines += [HEADER, MARKER, RESTART, RECOVERED]
            for case in cases:
                row = f"test {case} ... ok"
                other = [line for line in lines if line != row]
                for extra in ([], [row, row], [row.replace(" ... ok", " ... ignored")]):
                    with self.subTest(case=case, extra=extra), self.assertRaises(SystemExit):
                        self.parse(other + extra, cases=cases)
            with self.assertRaises(SystemExit):
                self.parse(lines, status=101, cases=cases)

    def test_workspace_writer_results_need_no_marker_and_hide_other_output(self):
        log = self.parse(results(CASES) + ["private fixture details"], cases=CASES)
        self.assertEqual(log.count("PASS "), 6)
        self.assertNotIn("private fixture details", log)


if __name__ == "__main__":
    unittest.main()
