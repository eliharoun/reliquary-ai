"""Exercise the native storage guard on an existing writable noexec filesystem."""
import errno
import os
from pathlib import Path
import secrets
import stat
import subprocess
import sys


CASE = "fsx::directory::session_tree::lease::noexec_profile_permits_storage_only"
OPEN = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC


def roots(uid, runner_temp):
    # Use the standard per-user runtime location directly. Never walk a
    # caller-supplied XDG_RUNTIME_DIR, TMPDIR, or arbitrary runner path.
    places = ["/dev/shm", f"/run/user/{uid}"]
    if runner_temp == "/home/runner/work/_temp":
        places.append(runner_temp)
    return places + ["/tmp", "/var/tmp"]


def trusted(meta, uid, final):
    if meta.st_uid not in (0, uid):
        return False
    if not final:
        return not meta.st_mode & 0o022
    if meta.st_uid == uid:
        return meta.st_mode & 0o722 == 0o700
    return meta.st_mode & (stat.S_ISVTX | 0o003) == (stat.S_ISVTX | 0o003)


def eligible(flags, kind):
    # Same Linux filesystem families as Directory::supported_filesystem.
    return (bool(flags & os.ST_NOEXEC) and not flags & os.ST_RDONLY
            and kind in {b"tmpfs", b"ext2", b"ext3", b"ext4", b"overlay", b"xfs", b"btrfs"})


def supported(fd):
    flags = os.fstatvfs(fd).f_flag
    if not flags & os.ST_NOEXEC:
        return False
    # Match the open directory's mount ID, including separate bind mounts.
    with open(f"/proc/self/fdinfo/{fd}", "rb") as info:
        mount, = [line.split()[1] for line in info if line.startswith(b"mnt_id:")]
    with open("/proc/self/mountinfo", "rb") as info:
        for line in info:
            if line.startswith(mount + b" "):
                return eligible(flags, line.split(b" - ", 1)[1].split()[0])
    raise RuntimeError("Cannot identify the scratch filesystem")


def trial(folder):
    result = subprocess.run(
        ["cargo", "test", "--offline", "--locked", "-p", "rlq-vault", "--lib", "--",
         "--exact", "--ignored", CASE, "--color=never"],
        env=dict(os.environ, RLQ_TEST_NOEXEC=str(folder)), close_fds=True, timeout=600,
        text=True, stdout=subprocess.PIPE,
    )
    if result.returncode or result.stdout.splitlines().count(f"test {CASE} ... ok") != 1:
        raise RuntimeError("Native noexec profile test failed or missing exact execution evidence")


def attempt(root, path, parts, uid):
    fd = os.dup(root)
    try:
        for i, name in enumerate(parts):
            try:
                child = os.open(name, OPEN, dir_fd=fd)
            except OSError as error:
                if error.errno in (errno.ENOENT, errno.ENOTDIR, errno.EACCES, errno.ELOOP):
                    return False
                raise
            os.close(fd)
            fd = child
            if not trusted(os.fstat(fd), uid, i == len(parts) - 1):
                return False
        if not supported(fd) or not os.access(".", os.W_OK | os.X_OK, dir_fd=fd):
            return False
        name = "rlq-noexec-" + secrets.token_hex(16)
        os.mkdir(name, 0o700, dir_fd=fd)
        meta = os.stat(name, dir_fd=fd, follow_symlinks=False)
        try:
            folder = path / name
            if (meta.st_uid != uid or stat.S_IMODE(meta.st_mode) != 0o700
                    or not stat.S_ISDIR(meta.st_mode) or not os.path.samestat(meta, folder.lstat())):
                raise RuntimeError("Unexpected scratch profile identity")
            trial(folder)
            if not os.path.samestat(meta, folder.lstat()):
                raise RuntimeError("Scratch profile changed during test")
        finally:
            # Never recursively remove anything or follow a replacement.
            if not os.path.samestat(meta, os.stat(name, dir_fd=fd, follow_symlinks=False)):
                raise RuntimeError("Scratch profile replaced before cleanup")
            os.rmdir(name, dir_fd=fd)
        return True
    finally:
        os.close(fd)


def run():
    uid = os.getuid()
    fd = os.open("/", OPEN)
    try:
        for base in roots(uid, os.environ.get("RUNNER_TEMP")):
            path = Path(base)
            if attempt(fd, path, path.parts[1:], uid):
                print("Native noexec profile test passed")
                return
    finally:
        os.close(fd)
    print("::warning::SKIPPED noexec profile test. No suitable existing writable noexec scratch mount.")


if __name__ == "__main__":
    if (sys.platform != "linux" or not os.getuid() or os.getuid() != os.geteuid()
            or not os.getgid() or os.getgid() != os.getegid()):
        raise SystemExit("Requires an ordinary non-root Linux account")
    run()
