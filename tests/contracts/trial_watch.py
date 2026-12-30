"""Mac-only mutation detection for disposable CPU trial trees."""
from contextlib import contextmanager, ExitStack
import os
import select
import socket
import stat
import subprocess
from threading import Thread


def _stamp(s):
    return (s.st_dev, s.st_ino, s.st_mode, s.st_nlink, s.st_size, s.st_mtime_ns, s.st_ctime_ns)


def _arm(stack, queue, roots, mapped):
    notes = (select.KQ_NOTE_WRITE | select.KQ_NOTE_EXTEND | select.KQ_NOTE_ATTRIB |
             select.KQ_NOTE_LINK | select.KQ_NOTE_RENAME | select.KQ_NOTE_DELETE |
             select.KQ_NOTE_REVOKE)
    entries = {}
    mapping = {}

    def register(path, directory=False):
        meta = path.lstat()
        folder = stat.S_ISDIR(meta.st_mode)
        if not folder and (directory or not stat.S_ISREG(meta.st_mode)):
            raise RuntimeError("Unsupported trial entry")
        if len(entries) >= 4096 or path in entries:
            raise RuntimeError("Invalid trial tree")
        fd = os.open(path, os.O_EVTONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
        stack.callback(os.close, fd)
        entries[path] = _stamp(meta)
        if _stamp(os.fstat(fd)) != entries[path]:
            raise RuntimeError("Trial entry replaced")
        if path == mapped:
            if folder or meta.st_nlink != 1:
                raise RuntimeError("Invalid mapped weight")
            mapping[fd] = meta.st_atime_ns
        event = select.kevent(fd, filter=select.KQ_FILTER_VNODE,
                              flags=select.KQ_EV_ADD | select.KQ_EV_ENABLE | select.KQ_EV_CLEAR, fflags=notes)
        queue.control([event], 0, 0)
        if folder:
            for child in path.iterdir():
                register(child)

    for root in roots:
        if root.resolve(strict=True) != root:
            raise RuntimeError("Noncanonical trial tree")
        register(root, True)
    if not entries or (mapped is not None and not mapping):
        raise RuntimeError("Missing trial trees")
    return entries, mapping


@contextmanager
def watch(roots, *, mapped=None):
    """Arm before preload. Keep events latched through the final identity check."""
    with ExitStack() as stack:
        try:
            queue = select.kqueue()
            stack.callback(queue.close)
            entries, mapping = _arm(stack, queue, roots, mapped)
        except (OSError, ValueError, RuntimeError, RecursionError):
            raise RuntimeError("Could not arm trial file observation") from None

        failed = False

        def verify():
            nonlocal failed
            if failed:
                raise RuntimeError("Trial observation already failed")
            failed = True
            try:
                for event in queue.control(None, len(entries), 0):
                    # macOS reports a read-only mmap access-time update as
                    # ATTRIB. Only the pinned weight may advance atime, and
                    # even a restored chmod changes ctime and fails here.
                    if (event.ident not in mapping or event.fflags != select.KQ_NOTE_ATTRIB
                            or event.flags & (select.KQ_EV_ERROR | select.KQ_EV_EOF)):
                        raise RuntimeError("Trial files changed")
                    current = os.fstat(event.ident)
                    if (_stamp(current) != entries[mapped] or _stamp(mapped.lstat()) != entries[mapped]
                            or current.st_atime_ns <= mapping[event.ident]):
                        raise RuntimeError("Mapped weight changed")
                    mapping[event.ident] = current.st_atime_ns
            except (OSError, ValueError):
                raise RuntimeError("Trial observation lost") from None
            failed = False

        def boundary():
            try:
                if any(_stamp(p.lstat()) != stamp for p, stamp in entries.items()):
                    raise RuntimeError("Trial files changed")
            except OSError:
                raise RuntimeError("Trial files unavailable") from None
            verify()

        boundary()
        yield verify
        boundary()


def checked_run(command, env, timeout, verify):
    """Require a synchronous parent observation for every harness checkpoint."""
    parent, child = socket.socketpair()
    with parent, child:
        checks = 0
        complete = False

        def monitor():
            nonlocal checks, complete
            try:
                while True:
                    request = parent.recv(1)
                    if not request:
                        complete = True
                        return
                    if request != b"?":
                        return
                    verify()
                    parent.sendall(b"+")
                    checks += 1
            except (RuntimeError, OSError):
                return
            finally:
                parent.close()

        thread = Thread(target=monitor)
        thread.start()
        try:
            result = subprocess.run(command, env=env, stdin=child, text=True,
                                    capture_output=True, timeout=timeout)
        finally:
            child.close()
            thread.join(timeout=5)
            if thread.is_alive():
                parent.shutdown(socket.SHUT_RDWR)
                thread.join()
        if not complete or not checks:
            raise RuntimeError("Incomplete trial file observation")
        verify()
        return result
