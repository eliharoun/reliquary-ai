"""Portable checks for native namespace fixture prerequisites. No helper runs."""
from contextlib import redirect_stdout
import io
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch

import isolation_linux as checks


BASE = b"Usage: setpriv [options] <program>\n  --no-new-privs  disallow new privileges\n"
ACCESS = b"  --landlock-access <access>\n"
RULE = b"  --landlock-rule <rule>\n"
HELP = BASE + ACCESS + RULE
DENIED = b"unshare: unshare failed: Operation not permitted\n"
MAP_DENIED = b"unshare: write failed /proc/self/uid_map: Operation not permitted\n"
COMMANDS = [
    ["/usr/bin/setpriv", "--help"],
    ["/usr/bin/unshare", "--user", "--map-current-user", "--net", "--", "/usr/bin/setpriv", "--help"],
]


def result(stdout=HELP, code=0, stderr=b""):
    return subprocess.CompletedProcess([], code, stdout, stderr)


class NamespaceTests(unittest.TestCase):
    def probe(self, abi, *responses):
        with (patch.object(checks, "trusted_tool", side_effect=lambda name: "/usr/bin/" + name) as tool,
              patch.object(checks.subprocess, "run", side_effect=responses) as invoke):
            try:
                return checks.namespace_blocker(abi)
            finally:
                self.assertEqual(invoke.call_count, len(responses))
                for call, command in zip(invoke.call_args_list, COMMANDS):
                    self.assertEqual(list(call.args[0]), command)
                    self.assertTrue(call.kwargs["close_fds"])
                    self.assertFalse(call.kwargs.get("pass_fds"))
                    self.assertEqual(call.kwargs["env"]["LC_ALL"], "C")
                if responses:
                    tool.assert_any_call("setpriv")
                if len(responses) == 2:
                    tool.assert_any_call("unshare")

    def blocked(self, abi, *responses):
        reason = self.probe(abi, *responses)
        self.assertIsInstance(reason, str)
        self.assertTrue(reason.strip())

    def test_ci_calls_exact_watcher_only_after_capability_check(self):
        with (patch("linux_landlock.kernel_abi", return_value=4),
              patch("linux_landlock.run_cases") as run,
              patch.object(checks, "namespace_blocker") as probe,
              redirect_stdout(io.StringIO()) as output):
            confirm = Mock()
            probe.return_value = "fixture unsupported"
            self.assertFalse(checks.ci_namespace_ready(confirm))
            self.assertIn("::warning::SKIPPED", output.getvalue())
            run.assert_not_called()
            probe.return_value = None
            self.assertTrue(checks.ci_namespace_ready(confirm))
            run.assert_called_once_with(4, (("supervision::tests::linux_namespace_launch", 3),))
            run.side_effect = SystemExit("watcher failed")
            with self.assertRaises(SystemExit):
                checks.ci_namespace_ready(confirm)
            probe.side_effect = RuntimeError("unknown")
            with self.assertRaises(RuntimeError):
                checks.ci_namespace_ready(confirm)
            confirm.assert_not_called()

    def test_required_namespace_refuses_older_abis_and_policy_blocks(self):
        with (patch("linux_landlock.kernel_abi") as kernel,
              patch("linux_landlock.run_cases") as run,
              patch.object(checks, "namespace_blocker") as probe,
              redirect_stdout(io.StringIO()) as output):
            confirm = Mock()
            for abi in (0, 2, 3, 8):
                kernel.return_value = abi
                with self.subTest(abi=abi), self.assertRaisesRegex(RuntimeError, "ABI 9"):
                    checks.ci_namespace_ready(confirm, required=True)
            probe.assert_not_called()
            kernel.return_value = 9
            for reason in ("setpriv lacks Landlock options", "user and network namespace creation denied",
                           checks.MAPPING_DENIED):
                probe.return_value = reason
                with self.subTest(reason=reason), self.assertRaisesRegex(RuntimeError, reason):
                    checks.ci_namespace_ready(confirm, required=True)
            confirm.assert_called_once_with()
            run.assert_not_called()
            self.assertNotIn("SKIPPED", output.getvalue())

    def test_required_namespace_runs_all_fixtures_and_propagates_failure(self):
        cases = (("supervision::landlock::namespace_layers_refuse_replacement_after_first_grant", 3),
                 ("supervision::tests::linux_landlock_launch", 4),
                 ("supervision::tests::linux_namespace_launch", 3))
        with (patch("linux_landlock.kernel_abi", return_value=9),
              patch("linux_landlock.run_cases") as run,
              patch.object(checks, "namespace_blocker", return_value=None) as probe,
              redirect_stdout(io.StringIO())):
            restricted = Mock()
            self.assertTrue(checks.ci_namespace_ready(Mock(), restricted, required=True))
            probe.assert_called_once_with(9, restricted)
            run.assert_called_once_with(9, cases)
            run.side_effect = SystemExit("missing exact evidence")
            with self.assertRaisesRegex(SystemExit, "missing exact evidence"):
                checks.ci_namespace_ready(Mock(), restricted, required=True)

    def test_controller_requires_silent_refusal(self):
        with tempfile.TemporaryDirectory() as cwd:
            def check(code):
                checks.foreign_landlock_controller([sys.executable, "-B", "-c", code],
                                                   cwd, [], b"test")
            check("import os; os.read(0,4); raise SystemExit(1)")
            check("raise SystemExit(1)")
            for body in ("import os; os.read(0,4); os.write(0,b'x'); raise SystemExit(1)",
                         "print('unexpected'); raise SystemExit(1)", "raise SystemExit(0)"):
                with self.assertRaises(AssertionError):
                    check(body)

    def test_restricted_foreign_controller_before_mapping_denial(self):
        with (patch.object(checks, "trusted_tool", side_effect=lambda name: "/usr/bin/" + name),
              patch.object(checks.subprocess, "run", side_effect=[result(), result(b"", 1, MAP_DENIED)])):
            restricted = Mock()
            self.assertEqual(checks.namespace_blocker(8, restricted), checks.MAPPING_DENIED)
            restricted.assert_called_once_with()
        with (patch.object(checks, "trusted_tool", return_value="/usr/bin/setpriv"),
              patch.object(checks.subprocess, "run", return_value=result(BASE))):
            restricted = Mock()
            self.assertIsNotNone(checks.namespace_blocker(8, restricted))
            restricted.assert_not_called()

    def test_restricted_controller_sends_only_real_task_and_rejects_ack(self):
        with tempfile.TemporaryDirectory() as tmp:
            cwd = Path(tmp)
            control = cwd.parent / "write-control"
            program = ["/worker", "--runtime-network-probe"]
            with (patch.object(checks, "trusted_tool", side_effect=lambda name: "/usr/bin/" + name),
                  patch.object(checks, "system_files", return_value={}),
                  patch.object(checks, "foreign_landlock_controller") as controller):
                checks.restricted_controller(program, control, cwd, [])
                controller.assert_called_once()
                command, where, listeners, request = controller.call_args.args
                self.assertEqual(where, cwd)
                self.assertEqual(command[:3], ["/usr/bin/setpriv", "--no-new-privs", "--landlock-access"])
                self.assertIn(f"path-beneath:read-file:{control}", command)
                self.assertEqual(command[-3:], ["--", *program])
                self.assertEqual(request, struct.pack("!i", os.getpid()))
                self.assertEqual(len(listeners), 1)
            # Emulate a worker that incorrectly accepts this controller.
            script = ("import os,struct; assert os.read(0,5)==struct.pack('!i',os.getppid()); "
                      "raise SystemExit(1)")
            with patch.object(checks, "file_tool", return_value=[]):
                checks.restricted_controller([sys.executable, "-B", "-c", script], control, cwd, [])
                rogue = script.replace("raise", "os.write(0,b'\\x01'); raise")
                with self.assertRaises(AssertionError):
                    checks.restricted_controller([sys.executable, "-B", "-c", rogue], control, cwd, [])
            self.assertFalse(list(cwd.iterdir()))

    def test_unsupported_prerequisites(self):
        for abi in (0, 1, 2):
            self.blocked(abi)
        self.blocked(3, result(BASE))
        self.blocked(6, result(), result(b"", 1, DENIED))

    def test_aliases_in_util_linux_help(self):
        for text in (BASE, HELP):
            output = text.replace(b"--no-new-privs", b"--nnp, --no-new-privs")
            if text == BASE:
                self.blocked(3, result(output))
            else:
                self.assertIsNone(self.probe(3, result(output), result(output)))

    def test_matching_help_in_namespace(self):
        for abi, output in ((3, HELP), (8, HELP.replace(b"  --", b"--"))):
            self.assertIsNone(self.probe(abi, result(output), result(output)))

    def test_helper_errors_are_not_unsupported(self):
        for first in (
            result(b""), result(ACCESS + RULE), result(BASE + ACCESS), result(BASE + RULE),
            result(BASE + ACCESS + b"  --landlock-rule-extra\n"),
            result(BASE + RULE + b"description mentions --landlock-access\n"),
            result(code=1), result(stderr=b"warning\n"),
        ):
            with self.subTest(first=first), self.assertRaises(RuntimeError):
                self.probe(4, first)

    def test_failed_preflight_reports_only_fixed_labels(self):
        for diagnostic, label in (
            (b"unshare: write failed /proc/self/uid_map: Operation not permitted\n", "uid_map EPERM"),
            (b"unshare: unshare failed: Permission denied\n", "unshare EACCES"),
            (b"unshare: private/path: Permission denied\n", "unknown"),
            (DENIED + b"::warning::private\n", "unknown"),
            (b"", "silent"),
        ):
            with self.assertRaises(RuntimeError) as failure:
                self.probe(4, result(), result(b"private", 1, diagnostic))
            self.assertEqual(str(failure.exception),
                             f"Namespace preflight failed (exit 1, stdout changed, {label})")

    def test_mapping_denial_needs_an_identical_private_worker_refusal(self):
        refusal = result(b"", 1, MAP_DENIED)
        self.assertEqual(self.probe(8, result(), refusal), checks.MAPPING_DENIED)
        with tempfile.TemporaryDirectory() as tmp:
            cwd = Path(tmp)
            program = ["/worker", "--runtime-network-probe"]
            control = cwd.parent / "control"
            with (patch.object(checks, "namespace_tool", return_value=["/helper"]) as tool,
                  patch.object(checks.subprocess, "run", return_value=refusal) as run,
                  patch.object(checks.select, "select", return_value=([], [], [])) as observed):
                def verify():
                    checks.confirm_mapping_denial(program, control, cwd, [], b"ports")
                verify()
                tool.assert_called_once_with(program[0], control)
                self.assertEqual(run.call_args.args[0], ["/helper", *program])
                self.assertEqual(run.call_args.kwargs["input"], b"ports")
                self.assertEqual(run.call_args.kwargs["env"], {"LC_ALL": "C"})
                self.assertTrue(run.call_args.kwargs["close_fds"])
                for mismatch in (result(b""), result(b"", 1), result(b"", 1, DENIED),
                                 result(b"x", 1, MAP_DENIED), result(b"", 2, MAP_DENIED)):
                    run.return_value = mismatch
                    with self.assertRaises(RuntimeError):
                        verify()
                run.return_value = refusal
                observed.return_value = ([1], [], [])
                with self.assertRaises(RuntimeError):
                    verify()
                observed.return_value = ([], [], [])
                (cwd / "unexpected").touch()
                with self.assertRaises(RuntimeError):
                    verify()

    def test_ci_mapping_denial_requires_confirmation_before_warning(self):
        confirm = Mock(side_effect=RuntimeError("inconsistent"))
        with (patch("linux_landlock.kernel_abi", return_value=8),
              patch("linux_landlock.run_cases") as run,
              patch.object(checks, "namespace_blocker", return_value=checks.MAPPING_DENIED),
              redirect_stdout(io.StringIO()) as output):
            with self.assertRaises(RuntimeError):
                checks.ci_namespace_ready(confirm)
            self.assertEqual(output.getvalue(), "")
            confirm.side_effect = None
            self.assertFalse(checks.ci_namespace_ready(confirm))
            self.assertIn("::warning::SKIPPED", output.getvalue())
            self.assertEqual(confirm.call_count, 2)
            run.assert_called_once_with(8, (("supervision::tests::linux_namespace_refusal", 3),))
            output.truncate(0)
            output.seek(0)
            run.side_effect = SystemExit("watcher refusal failed")
            with self.assertRaisesRegex(SystemExit, "watcher refusal failed"):
                checks.ci_namespace_ready(confirm)
            self.assertEqual(output.getvalue(), "")

    def test_only_exact_policy_denial_can_skip(self):
        for second in (
            result(b""), result(HELP.rstrip()), result(BASE), result(stderr=b"warning\n"),
            result(b"", 1), result(b"", 2, DENIED), result(b"", 0, DENIED), result(HELP, 1, DENIED),
            result(b"", 1, DENIED.rstrip()), result(b"", 1, DENIED + b"another error\n"),
            result(b"", 2, MAP_DENIED), result(HELP, 1, MAP_DENIED),
            result(b"", 1, MAP_DENIED + b"warning\n"),
            result(b"", 1, MAP_DENIED.replace(b"uid_map", b"gid_map")),
            result(b"", 1, b"unshare: unshare failed: Permission denied\n"),
        ):
            with self.subTest(second=second), self.assertRaises(RuntimeError):
                self.probe(4, result(), second)


if __name__ == "__main__":
    unittest.main()
