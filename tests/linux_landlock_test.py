"""Portable tests for Linux capability selection and exact libtest evidence."""
from contextlib import redirect_stdout
import errno
import io
import subprocess
import unittest
from unittest.mock import patch

import linux_landlock as checks


FILES, NETWORK = (name for name, _ in checks.CASES)


def success(name):
    return (f"\nrunning 1 test\ntest {name} ... ok\n\n"
            "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; "
            "211 filtered out; finished in 0.07s\n").encode("ascii")


class LandlockTests(unittest.TestCase):
    def probe(self, result, error=0, status=b"Seccomp:\t0\n", machine="x86_64", uid=1001):
        with (patch.object(checks, "os") as system,
              patch.object(checks.sys, "platform", "linux"),
              patch.object(checks.ctypes, "CDLL") as libc,
              patch.object(checks.ctypes, "get_errno", return_value=error),
              patch.object(checks.Path, "read_bytes", return_value=status)):
            system.uname.return_value.machine = machine
            system.getuid.return_value = system.geteuid.return_value = uid
            system.getgid.return_value = system.getegid.return_value = 1001
            libc.return_value.syscall.return_value = result
            return checks.kernel_abi()

    def test_probe(self):
        self.assertEqual(self.probe(4), 4)
        self.assertEqual(self.probe(10, machine="aarch64"), 10)
        for code in (errno.ENOSYS, errno.EOPNOTSUPP):
            self.assertEqual(self.probe(-1, code), 0)
            for state in (b"", b"Seccomp:\t2\n"):
                with self.assertRaises(RuntimeError):
                    self.probe(-1, code, state)
        for code in (errno.EPERM, errno.EINVAL, errno.EACCES):
            with self.assertRaises(RuntimeError):
                self.probe(-1, code)
        for kwargs in ({"uid": 0}, {"machine": "unknown"}):
            with self.assertRaises(RuntimeError):
                self.probe(4, **kwargs)
        with self.assertRaises(RuntimeError):
            self.probe(0)

    def test_each_supported_case_must_run(self):
        for abi, names in [(0, []), (2, []), (3, [FILES]), (4, [FILES, NETWORK]), (11, [FILES, NETWORK])]:
            log = io.StringIO()
            with patch.object(subprocess, "run") as invoke, redirect_stdout(log):
                invoke.side_effect = [subprocess.CompletedProcess([], 0, success(name)) for name in names]
                checks.run(abi)
            self.assertEqual(invoke.call_count, len(names))
            for call, name in zip(invoke.call_args_list, names):
                command = call.args[0]
                self.assertIn("--offline", command)
                self.assertIn("--locked", command)
                self.assertIn("--ignored", command)
                self.assertEqual(command[command.index("--exact") + 1], name)
                self.assertTrue(call.kwargs["close_fds"])
                self.assertIn("PASS " + name, log.getvalue())
            self.assertEqual(log.getvalue().count("::warning::SKIPPED"), 2 - len(names))

    def test_failure_diagnostics_are_fixed_and_redacted(self):
        for output, label in [
            (b'Error: "RLQ_LANDLOCK network-rules"\nError: "RLQ_LANDLOCK private"', "network-rules"),
            (b"RLQ_LANDLOCK worker-result private", "missing exact evidence"),
            (b'Error: "watcher launch: Permission denied /home/private"', "watcher launch"),
            (b'Error: "watcher exited before handshake: exit status: 1"', "watcher handshake"),
            (b'Error: "system file grants: /private/file"', "system file grants"),
            (b'Error: "inherited descriptors: /private/file"', "descriptor inventory"),
            (b'Error: Os { code: 13, kind: PermissionDenied, message: "private" }', "permission denied"),
            (b'test fake ... FAILED', "fixture assertion"),
            (b'running 0 tests', "missing case"),
            (b'private', "missing exact evidence"),
        ]:
            log = io.StringIO()
            with patch.object(subprocess, "run") as invoke, redirect_stdout(log):
                invoke.side_effect = [
                    subprocess.CompletedProcess([], 0, success(FILES)),
                    subprocess.CompletedProcess([], 101, b"::warning::private", output),
                ]
                with self.assertRaisesRegex(SystemExit, NETWORK):
                    checks.run(4)
            self.assertIn("stage=" + label, log.getvalue())
            self.assertNotIn("private", log.getvalue())
            self.assertNotIn("::warning::", log.getvalue())

    def test_no_false_positive_or_hidden_failure(self):
        valid = success(FILES)
        for code, output in [
            (1, valid), (101, b""), (0, b"running 0 tests\n"),
            (0, success(NETWORK)), (0, valid * 2), (0, valid.replace(b"... ok", b"... ignored")),
            (0, valid.replace(b"1 passed", b"0 passed")), (0, valid.replace(b"0 failed", b"1 failed")),
        ]:
            with patch.object(subprocess, "run") as invoke, redirect_stdout(io.StringIO()):
                invoke.side_effect = [subprocess.CompletedProcess([], code, output),
                                      subprocess.CompletedProcess([], 0, success(NETWORK))]
                with self.assertRaisesRegex(SystemExit, FILES):
                    checks.run(4)
                self.assertEqual(invoke.call_count, 2)


if __name__ == "__main__":
    unittest.main()
