"""Synthetic libtest output only. No Windows host or filesystem is needed."""
from contextlib import redirect_stdout
from io import StringIO
import unittest

from windows_writer_evidence import (
    CASES, FLUSH_PROBE, JOURNAL_PROBE, METADATA_PROBE, PROMOTION, RECOVERY_PROBE, check,
)


HEADER = f"---- {FLUSH_PROBE} stdout ----"
MARKER = "RLQ_DIRECTORY_FLUSH=accepted"
RESTART = f"---- {RECOVERY_PROBE} stdout ----"
RECOVERED = "RLQ_RECOVERY_FLUSH=accepted"
METADATA = f"---- {METADATA_PROBE} stdout ----"
SYNCED = "RLQ_METADATA_FLUSH=accepted"
BLOCKED = "RLQ_METADATA_FLUSH=unsupported"
JOURNAL = f"---- {JOURNAL_PROBE} stdout ----"
APPENDED = "RLQ_JOURNAL_FLUSH=accepted"
UNSUPPORTED = "RLQ_JOURNAL_FLUSH=unsupported"


def results(cases):
    return [f"test {case} ... ok" for case in cases]


class WindowsEvidence(unittest.TestCase):
    def parse(self, lines, status=0, cases=PROMOTION, require_flush=False):
        log = StringIO()
        with redirect_stdout(log):
            check("\r\n".join(lines).encode(), status, cases, require_flush=require_flush)
        return log.getvalue()

    def failed(self, lines):
        log = StringIO()
        with redirect_stdout(log), self.assertRaisesRegex(SystemExit, "evidence incomplete"):
            check("\r\n".join(lines).encode(), 101, (JOURNAL_PROBE,))
        return log.getvalue()

    def test_only_first_known_phase_and_fixed_error_kind_from_failed_case(self):
        failed = f"test {JOURNAL_PROBE} ... FAILED"
        output = self.failed([
            failed, HEADER, "RLQ_STEP=root", JOURNAL, "RLQ_STEP=private-host",
            "RLQ_STEP=writer", "RLQ_STEP=exercise", "private path and ACL",
            "Error: Failure(PermissionDenied, None, Some(987654))",
            RESTART, "RLQ_STEP=cleanup", "Error: Failure(Other)",
        ])
        self.assertEqual(output, f"FAILED, skipped or missing {JOURNAL_PROBE} "
                         "RLQ_STEP=writer Error: Failure(PermissionDenied)\n")
        for error in ("Error: Failure(InvalidData)", "Error: Failure(InvalidData, None, None)"):
            self.assertIn("Error: Failure(InvalidData)", self.failed([failed, JOURNAL, error]))
        owner = "Some(WriterInfo(..))"
        output = self.failed([failed, JOURNAL, f"Error: Failure(WouldBlock, {owner}, Some(32))"])
        self.assertEqual(output, f"FAILED, skipped or missing {JOURNAL_PROBE} Error: Failure(WouldBlock)\n")

    def test_private_access_phases_are_exact_and_do_not_include_descriptors(self):
        failed = f"test {JOURNAL_PROBE} ... FAILED"
        for step in ("parent_acl", "file_acl", "file_owner"):
            label = f"RLQ_STEP={step}"
            self.assertEqual(self.failed([failed, JOURNAL, label + "/private", label, "RLQ_STEP=exercise"]),
                             f"FAILED, skipped or missing {JOURNAL_PROBE} {label}\n")

    def test_no_diagnostics_for_ambiguous_skipped_or_unrecognized_output(self):
        failed = f"test {JOURNAL_PROBE} ... FAILED"
        details = [JOURNAL, "RLQ_STEP=acl", "Error: Failure(Other)"]
        for lines in [
            details, [failed, failed, *details], [failed.replace("FAILED", "ignored"), *details],
            [failed, *details, JOURNAL], [failed, JOURNAL, HEADER, *details[1:]],
            [failed, JOURNAL + " ", *details[1:]],
            [failed, JOURNAL, "RLQ_STEP=root ", "RLQ_STEP=acl/secret", "RLQ_STEP=private",
             "Error: Failure(Secret)", "Error: Failure(Other) private", "Error: Failure(Other, secret)"],
        ]:
            with self.subTest(lines=lines):
                self.assertEqual(self.failed(lines), f"FAILED, skipped or missing {JOURNAL_PROBE}\n")
        log = self.parse(results(CASES) + [JOURNAL, APPENDED, *details[1:]], cases=CASES)
        self.assertNotIn("RLQ_STEP=", log)
        self.assertNotIn("Error:", log)

    def test_qualification_requires_every_flush_in_the_selected_suite(self):
        for cases, evidence, failures in (
            (CASES, [JOURNAL, APPENDED], [UNSUPPORTED]),
            (PROMOTION, [HEADER, MARKER, RESTART, RECOVERED, METADATA, SYNCED],
             [BLOCKED, "RLQ_DIRECTORY_FLUSH=unsupported_stage",
              "RLQ_DIRECTORY_FLUSH=unsupported_destination", "RLQ_DIRECTORY_FLUSH=unsupported_source",
              "RLQ_RECOVERY_FLUSH=unsupported_destination", "RLQ_RECOVERY_FLUSH=unsupported_source"]),
        ):
            lines = results(cases) + evidence
            log = self.parse(lines, cases=cases, require_flush=True)
            self.assertIn("Power-loss durability remains unverified", log)
            for failure in failures:
                with self.subTest(failure=failure):
                    refused = lines.copy()
                    refused[lines.index(failure.split("=")[0] + "=accepted")] = failure
                    self.assertIn("Qualification blocked", self.parse(refused, cases=cases))
                    with self.assertRaisesRegex(SystemExit, "unsupported flush"):
                        self.parse(refused, cases=cases, require_flush=True)

    def test_supported_outcomes_are_scope_limited(self):
        self.assertEqual(sum(not case.startswith("windows::") for case in PROMOTION), 7)
        self.assertIn("promotion_order::recovery_never_repeats_rename_or_skips_a_check", PROMOTION)
        common = ("accepted", "unsupported_destination", "unsupported_source")
        for value in (*common, "unsupported_stage"):
            for recovery in common:
                with self.subTest(value=value, recovery=recovery):
                    marker = f"RLQ_DIRECTORY_FLUSH={value}"
                    restart = f"RLQ_RECOVERY_FLUSH={recovery}"
                    log = self.parse(results(PROMOTION) + [
                        "successes:", "", RESTART, restart, "", HEADER, marker, "", METADATA, SYNCED,
                    ])
                    for name, outcome in ((marker, value), (restart, recovery)):
                        explanation = "OS acknowledgement only" if outcome == "accepted" else "Qualification blocked"
                        self.assertIn(f"{name} {explanation}", log)
                    self.assertNotIn("PASS " + FLUSH_PROBE, log)
                    self.assertNotIn("PASS " + RECOVERY_PROBE, log)
                    self.assertEqual(log.count("PASS "), 21)

    def test_promotion_requires_all_metadata_publication_cases(self):
        self.assertIn("windows::metadata::restore::restart_sealed_restore", PROMOTION)
        self.assertIn("windows_acl::exact_private_descriptors_only", PROMOTION)
        self.assertIn("metadata_order::publication_requires_stable_review_and_readback", PROMOTION)
        self.assertIn("metadata_order::restart_requires_exact_records", PROMOTION)
        self.assertIn("metadata_order::sync_requires_both_observations", PROMOTION)
        for name in ("create_and_collision", "replace_reviewed_file", "changed_review", "lost_response",
                     "exit_before_metadata", "exit_after_metadata", "changed_private_access", "writer_contention"):
            self.assertIn("windows::metadata::" + name, PROMOTION)

    def test_only_after_metadata_reports_a_single_exact_flush_outcome(self):
        self.assertEqual(METADATA_PROBE, "windows::metadata::exit_after_metadata")
        other = METADATA.replace("exit_after_metadata", "exit_before_metadata")
        base = results(PROMOTION) + [HEADER, MARKER, RESTART, RECOVERED]
        for marker, scope in [(SYNCED, "OS acknowledgement only"), (BLOCKED, "Qualification blocked")]:
            log = self.parse(base + [METADATA, marker])
            self.assertIn(marker + " " + scope, log)
            self.assertNotIn("PASS " + METADATA_PROBE, log)
        for evidence in ([], [METADATA], [SYNCED], [other, SYNCED], [METADATA, other, SYNCED],
                         [METADATA, SYNCED, METADATA], [METADATA, SYNCED, SYNCED],
                         [METADATA, BLOCKED, other, SYNCED], [METADATA, SYNCED + " "],
                         [METADATA, "x" + SYNCED], [METADATA, "RLQ_METADATA_FLUSH=ACCEPTED"],
                         [METADATA, BLOCKED + "_destination"], [METADATA, APPENDED]):
            with self.subTest(evidence=evidence), self.assertRaises(SystemExit):
                self.parse(base + evidence)

    def test_missing_duplicate_malformed_or_misattributed_marker(self):
        for evidence in ([], [HEADER], [MARKER], [HEADER, MARKER, MARKER],
                         [HEADER, MARKER, "RLQ_DIRECTORY_FLUSH=unknown"],
                         [HEADER, "---- other stdout ----", MARKER],
                         [HEADER, MARKER + " "], [HEADER, "RLQ_DIRECTORY_FLUSH=unsupported"],
                         [HEADER, "x" + MARKER], [HEADER, "RLQ_DIRECTORY_FLUSH=ACCEPTED"]):
            with self.subTest(evidence=evidence), self.assertRaises(SystemExit):
                self.parse(results(PROMOTION) + evidence + [RESTART, RECOVERED, METADATA, SYNCED])

    def test_restart_requires_its_own_unique_exact_marker(self):
        for evidence in ([], [RESTART], [RECOVERED], [RESTART, RECOVERED, RECOVERED],
                         [RESTART, RECOVERED, RESTART], [RESTART, RECOVERED, "RLQ_RECOVERY_FLUSH=unknown"],
                         [RESTART, "---- other stdout ----", RECOVERED], [RESTART, RECOVERED + " "],
                         [RESTART, "RLQ_RECOVERY_FLUSH=unsupported_stage"], [RESTART, "x" + RECOVERED],
                         [RESTART, "RLQ_RECOVERY_FLUSH=ACCEPTED"]):
            with self.subTest(evidence=evidence), self.assertRaises(SystemExit):
                self.parse(results(PROMOTION) + [HEADER, MARKER, METADATA, SYNCED] + evidence)
        with self.assertRaises(SystemExit):
            self.parse(results(PROMOTION) + [HEADER, RECOVERED, RESTART, MARKER, METADATA, SYNCED])

    def test_all_named_cases_and_exit_status_are_required(self):
        for cases in (CASES, PROMOTION):
            lines = results(cases)
            if cases == PROMOTION:
                lines += [HEADER, MARKER, RESTART, RECOVERED, METADATA, SYNCED]
            else:
                lines += [JOURNAL, APPENDED]
            for case in cases:
                row = f"test {case} ... ok"
                other = [line for line in lines if line != row]
                for extra in ([], [row, row], [row.replace(" ... ok", " ... ignored")]):
                    with self.subTest(case=case, extra=extra), self.assertRaises(SystemExit):
                        self.parse(other + extra, cases=cases)
            with self.assertRaises(SystemExit):
                self.parse(lines, status=101, cases=cases)

    def test_workspace_journal_outcomes_hide_other_output(self):
        prefix = "fsx::windows_read::writer_tests::profile::journal::"
        self.assertEqual(JOURNAL_PROBE, prefix + "windows_locked_append")
        self.assertIn(prefix + "windows_torn_refusal", CASES)
        self.assertIn(prefix + "windows_replaced_lock", CASES)
        self.assertIn(prefix + "windows_lock_owner_changed", CASES)
        self.assertIn(prefix + "windows_lock_reacquired", CASES)
        for marker, outcome in [(APPENDED, "OS acknowledgement only"), (UNSUPPORTED, "Qualification blocked")]:
            with self.subTest(marker=marker):
                lines = results(CASES) + ["successes:", "", JOURNAL, marker, "private fixture details"]
                log = self.parse(lines, cases=CASES)
                self.assertIn(marker + " " + outcome, log)
                self.assertEqual(log.count("PASS "), 19)
                self.assertNotIn("PASS " + JOURNAL_PROBE, log)
                self.assertNotIn("private fixture details", log)

    def test_workspace_requires_unpublished_restore_checks(self):
        prefix = "fsx::windows_read::writer_tests::profile::restore::windows_stage_"
        for name in ("reconstructed_payload", "bad_ranges", "interrupted",
                     "wrong_identity", "changed_permissions"):
            self.assertIn(prefix + name, CASES)

    def test_workspace_requires_all_metadata_tests(self):
        prefix = "fsx::windows_read::writer_tests::profile::metadata::"
        for name in ("windows_metadata_private_staging", "windows_metadata_changed_bytes",
                     "windows_metadata_substituted_name"):
            self.assertIn(prefix + name, CASES)

    def test_contender_output_cannot_replace_lock_lifetime_result(self):
        prefix = "fsx::windows_read::writer_tests::"
        lifetime = prefix + "windows_lock_lifetime"
        self.assertIn(lifetime, CASES)
        lines = results(CASES) + [JOURNAL, APPENDED]
        lines.remove(f"test {lifetime} ... ok")
        nested = [f"test {lifetime} ... running 1 test", f"test {prefix}contender ... ok", "ok"]
        with self.assertRaises(SystemExit):
            self.parse(lines + nested, cases=CASES)

    def test_journal_marker_requires_locked_append_and_exact_unique_result(self):
        other = JOURNAL.replace("windows_locked_append", "windows_torn_refusal")
        for evidence in ([], [JOURNAL], [APPENDED], [other, APPENDED], [JOURNAL, other, APPENDED],
                         [JOURNAL, APPENDED, JOURNAL], [JOURNAL, APPENDED, APPENDED],
                         [JOURNAL, APPENDED, other, UNSUPPORTED], [JOURNAL, APPENDED + " "],
                         [JOURNAL, "x" + APPENDED], [JOURNAL, "RLQ_JOURNAL_FLUSH=ACCEPTED"],
                         [JOURNAL, UNSUPPORTED + "_destination"], [JOURNAL, MARKER]):
            with self.subTest(evidence=evidence), self.assertRaises(SystemExit):
                self.parse(results(CASES) + evidence, cases=CASES)


if __name__ == "__main__":
    unittest.main()
