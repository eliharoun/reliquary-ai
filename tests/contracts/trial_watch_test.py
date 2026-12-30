"""Disposable macOS contract tests for the independent trial observer."""
import fcntl
import os
from pathlib import Path
import sys
import tempfile
import unittest

from trial_watch import checked_run, watch


def descriptors():
    # listdir's own transient descriptor has closed by the time we query it.
    result = set()
    for name in os.listdir("/dev/fd"):
        fd = int(name)
        try:
            fcntl.fcntl(fd, fcntl.F_GETFD)
        except OSError:
            continue
        result.add(fd)
    return result


class TrialWatchTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.base = Path(tmp.name).resolve()
        self.first = self.base / "private-archive"
        self.second = self.base / "private-profile"
        self.roots = [self.first, self.second]
        self.nested = self.first / "private-group"
        self.first.mkdir(mode=0o700)
        self.nested.mkdir(mode=0o700)
        self.second.mkdir(mode=0o700)
        self.file = self.nested / "private-weight"
        self.file.write_bytes(b"original")
        self.pin = self.second / "private-pin"
        self.pin.write_bytes(b"confirmed")

    def rejected(self, action=None, *, automatic=False):
        before = descriptors()
        phase = "enter"
        with self.assertRaises(RuntimeError) as raised:
            with watch(self.roots) as verify:
                phase = "initial"
                verify()
                if action is not None:
                    action()
                    phase = "exit" if automatic else "verify"
                    if not automatic:
                        verify()
                        phase = "missed"
        expected = "exit" if automatic else "verify"
        self.assertEqual(phase, "enter" if action is None else expected)
        self.assertNotIn("private-", str(raised.exception))
        self.assertNotIn(str(self.base), str(raised.exception))
        self.assertEqual(before, descriptors())

    def test_child_checks_each_boundary(self):
        with watch(self.roots) as verify:
            code = "import os; os.write(0,b'?'); assert os.read(0,1)==b'+'"
            command = [sys.executable, "-B", "-c", code + "; " + code]
            calls = []

            def observe():
                calls.append(True)
                verify()

            result = checked_run(command, {}, 10, observe)
            self.assertEqual(result.returncode, 0)
            self.assertEqual(len(calls), 3)
            for invalid in ("pass", "import os; os.write(0,b'!')", code + "; os.write(0,b'!')"):
                with self.assertRaises(RuntimeError):
                    checked_run([*command[:-1], invalid], {}, 10, verify)

    def test_child_cannot_continue_after_change(self):
        marker = self.base / "continued"
        code = """
import os, sys
os.write(0, b"?")
assert os.read(0, 1) == b"+"
os.chmod(sys.argv[1], 0o400)
os.write(0, b"?")
if os.read(0, 1) == b"+":
    open(sys.argv[2], "w").close()
"""
        with self.assertRaises(RuntimeError):
            with watch(self.roots) as verify:
                checked_run([sys.executable, "-B", "-c", code, self.file, marker], {}, 10, verify)
        self.assertEqual(self.file.stat().st_mode & 0o777, 0o400)
        self.assertFalse(marker.exists())

    def test_clean_reads(self):
        before = descriptors()
        with watch(self.roots) as verify:
            verify()
            self.assertEqual(self.file.read_bytes(), b"original")
            self.assertEqual(self.pin.read_bytes(), b"confirmed")
            self.assertEqual(list(self.nested.iterdir()), [self.file])
            (self.base / "unrelated").write_bytes(b"outside")
            verify()
            verify()
        self.assertEqual(before, descriptors())

    def test_read_only_mapping_and_attribute_change(self):
        import mmap
        os.utime(self.file, ns=(1, self.file.stat().st_mtime_ns))
        with watch(self.roots, mapped=self.file) as verify:
            with self.file.open("rb") as f, mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ) as data:
                self.assertEqual(data[:], b"original")
            verify()
        with self.assertRaises(RuntimeError):
            with watch(self.roots, mapped=self.file) as verify:
                mode = self.file.stat().st_mode
                self.file.chmod(0o400)
                self.file.chmod(mode)
                verify()
        with self.assertRaises(RuntimeError):
            with watch(self.roots, mapped=self.base / "missing"):
                self.fail("Missing mapping accepted")

    def test_same_size_write_and_restore(self):
        def mutate():
            # Preserve the inode, byte count, contents and modification time.
            original = self.file.stat()
            with self.file.open("r+b", buffering=0) as fp:
                fp.write(b"tampered")
                fp.seek(0)
                fp.write(b"original")
            os.utime(self.file, ns=(original.st_atime_ns, original.st_mtime_ns))

        self.rejected(mutate)

    def test_create_then_delete(self):
        def mutate():
            item = self.nested / "private-ephemeral"
            item.write_bytes(b"temporary")
            item.unlink()

        self.rejected(mutate)

    def test_rename_then_restore(self):
        def mutate():
            moved = self.pin.rename(self.second / "private-moved")
            moved.rename(self.pin)

        self.rejected(mutate)

    def test_root_replacement(self):
        def mutate():
            self.second.rename(self.base / "private-old")
            self.second.mkdir(mode=0o700)
            self.pin.write_bytes(b"confirmed")

        self.rejected(mutate)

    def test_exit_verifies_without_explicit_final_call(self):
        self.rejected(lambda: self.pin.write_bytes(b"different"), automatic=True)

    def test_reject_preexisting_symlinks(self):
        link = self.second / "private-link"
        for target in (self.file, self.nested, self.base / "private-missing"):
            with self.subTest(target=target.name):
                link.symlink_to(target)
                self.rejected()
                link.unlink()
        link = self.base / "private-root-link"
        link.symlink_to(self.second)
        self.roots = [self.first, link]
        self.rejected()

    def test_reject_preexisting_fifo(self):
        os.mkfifo(self.second / "private-pipe", mode=0o600)
        self.rejected()

    def test_caller_exception_closes_descriptors(self):
        before = descriptors()
        with self.assertRaisesRegex(ValueError, "^observer stopped$"):
            with watch(self.roots) as verify:
                verify()
                raise ValueError("observer stopped")
        self.assertEqual(before, descriptors())


if __name__ == "__main__":
    unittest.main()
