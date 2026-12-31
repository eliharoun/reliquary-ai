"""Portable synthetic mount and libtest checks. No Cargo, mount, or privilege changes."""
from contextlib import redirect_stdout
import io
import os
from pathlib import Path
from types import SimpleNamespace
import tempfile
import unittest
from unittest.mock import patch

import linux_noexec as check


class NoexecTests(unittest.TestCase):
    def test_fixed_roots_only(self):
        for temp in (None, "/private/path", "/home/runner/work/_temp/../../other"):
            self.assertEqual(check.roots(1000, temp), [
                "/dev/shm", "/run/user/1000", "/tmp", "/var/tmp"])
        self.assertIn("/home/runner/work/_temp", check.roots(1000, "/home/runner/work/_temp"))

    def test_owner_and_sticky_permissions(self):
        for owner, mode, allowed in [(0, 0o1777, True), (0, 0o777, False), (0, 0o755, False),
                                     (1000, 0o700, True), (1000, 0o770, False),
                                     (1001, 0o700, False), (1001, 0o1777, False)]:
            m = SimpleNamespace(st_uid=owner, st_mode=mode)
            self.assertEqual(check.trusted(m, 1000, True), allowed)
        self.assertTrue(check.trusted(SimpleNamespace(st_uid=0, st_mode=0o755), 1000, False))
        self.assertFalse(check.trusted(SimpleNamespace(st_uid=0, st_mode=0o1777), 1000, False))

    def test_mount_eligibility(self):
        with patch.object(os, "ST_NOEXEC", 8, create=True):
            for kind in [b"tmpfs", b"ext4", b"overlay", b"xfs", b"btrfs"]:
                self.assertTrue(check.eligible(8, kind))
                self.assertFalse(check.eligible(8 | os.ST_RDONLY, kind))
                self.assertFalse(check.eligible(0, kind))
            self.assertFalse(check.eligible(8, b"nfs"))

    def test_matches_exact_held_mount(self):
        with (patch.object(os, "ST_NOEXEC", 8, create=True),
              patch.object(os, "fstatvfs", return_value=SimpleNamespace(f_flag=8)),
              patch("builtins.open") as opened):
            for identifier, expected in [(12, True), (123, False), (1, None)]:
                opened.side_effect = [
                    io.BytesIO(f"mnt_id:\t{identifier}\n".encode()),
                    io.BytesIO(b"123 1 0:1 / /first rw - nfs server rw\n"
                               b"12 1 0:2 / /second rw - tmpfs tmpfs rw\n"),
                ]
                if expected is None:
                    with self.assertRaises(RuntimeError):
                        check.supported(9)
                else:
                    self.assertEqual(check.supported(9), expected)

    def test_uses_only_a_new_empty_private_child(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            scratch = root / "private"
            scratch.mkdir(mode=0o700)
            (scratch / "keep").write_bytes(b"original")
            link = root / "link"
            link.symlink_to(scratch)
            def trial(folder):
                self.assertEqual(folder.parent, scratch)
                self.assertEqual(folder.stat().st_mode & 0o777, 0o700)
                self.assertEqual(list(folder.iterdir()), [])
                raise RuntimeError("trial failed")
            with (patch.object(check, "supported", return_value=True),
                  patch.object(check, "trial", side_effect=trial) as run):
                # Start at the held disposable parent so OS-specific temporary
                # directory aliases do not affect the path walk.
                fd = os.open(root, os.O_RDONLY | os.O_DIRECTORY)
                try:
                    self.assertFalse(check.attempt(fd, link, ["link"], os.getuid()))
                    run.assert_not_called()
                    with self.assertRaisesRegex(RuntimeError, "trial failed"):
                        check.attempt(fd, scratch, ["private"], os.getuid())
                    run.assert_called_once()
                    def swap(folder):
                        folder.rename(root / "detached")
                        folder.mkdir(mode=0o700)
                    run.side_effect = swap
                    with self.assertRaisesRegex(RuntimeError, "replaced before cleanup"):
                        check.attempt(fd, scratch, ["private"], os.getuid())
                    replacement = run.call_args.args[0]
                    self.assertTrue(replacement.is_dir())
                    replacement.rmdir()
                finally:
                    os.close(fd)
            self.assertEqual(list(scratch.iterdir()), [scratch / "keep"])
            self.assertEqual((scratch / "keep").read_bytes(), b"original")

    def test_exhaustion_and_fallback(self):
        for outcomes in ([False, False], [False, True]):
            with (patch.object(check, "roots", return_value=["/dev/shm", "/tmp"]),
                  patch.object(check, "attempt", side_effect=outcomes) as tried,
                  redirect_stdout(io.StringIO()) as output):
                check.run()
                self.assertEqual(tried.call_count, 2)
                self.assertEqual("SKIPPED" in output.getvalue(), not outcomes[-1])
                self.assertEqual("passed" in output.getvalue(), outcomes[-1])

    def test_named_case_must_actually_run(self):
        good = f"test {check.CASE} ... ok\n"
        with patch.object(check.subprocess, "run") as run:
            run.return_value = SimpleNamespace(returncode=0, stdout=good)
            check.trial(Path("/fixture"))
            self.assertEqual(run.call_args.kwargs["env"]["RLQ_TEST_NOEXEC"], "/fixture")
            self.assertTrue(run.call_args.kwargs["close_fds"])
            for code, text in [(1, good), (0, ""), (0, good * 2), (0, good.replace("ok", "ignored"))]:
                run.return_value = SimpleNamespace(returncode=code, stdout=text)
                with self.assertRaises(RuntimeError):
                    check.trial(Path("/fixture"))


if __name__ == "__main__":
    unittest.main()
