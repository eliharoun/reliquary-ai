"""Opt-in Linux qualification of the private worker. Local controls only."""
from contextlib import ExitStack
import os
from pathlib import Path
import re
import select
import socket
import stat
import struct
import subprocess
import sys
import tempfile


def trusted_tool(name):
    tool = Path("/usr/bin") / name
    for path in (tool, *tool.parents):
        meta = path.lstat()
        expected = stat.S_ISREG if path == tool else stat.S_ISDIR
        if (not expected(meta.st_mode) or meta.st_uid or meta.st_mode & 0o6022
                or not meta.st_mode & 1):
            raise RuntimeError("Untrusted namespace tool path")
    return str(tool)


def namespace_diagnostic(stderr):
    """Only fixed labels may reach CI. Diagnostic matches never authorize a skip."""
    if not stderr:
        return "silent"
    stages = {b"unshare: unshare failed": "unshare"}
    for leaf in ("uid_map", "gid_map", "setgroups"):
        for action in ("write failed", "cannot open", "cannot write", "failed to write"):
            stages[f"unshare: {action} /proc/self/{leaf}".encode()] = leaf
    prefix, _, reason = stderr.rpartition(b": ")
    errors = {b"Operation not permitted\n": "EPERM", b"Permission denied\n": "EACCES",
              b"Invalid argument\n": "EINVAL", b"No space left on device\n": "ENOSPC"}
    if prefix in stages and reason in errors:
        return f"{stages[prefix]} {errors[reason]}"
    return "unknown"


MAPPING_DENIED = "current user ID mapping denied"


def uid_map_refused(result):
    return (result.returncode == 1 and not result.stdout
            and result.stderr == b"unshare: write failed /proc/self/uid_map: Operation not permitted\n")


def namespace_blocker(abi, restricted=None):
    """CI capability selection only. A failed worker is never an unsupported host."""
    if abi < 3:
        return "Landlock ABI 3 required"
    helper = trusted_tool("setpriv")
    options = dict(env={"LC_ALL": "C"}, stdin=subprocess.DEVNULL, capture_output=True,
                   close_fds=True, timeout=5)
    result = subprocess.run([helper, "--help"], **options)
    if result.returncode or result.stderr:
        raise RuntimeError("Cannot inspect setpriv options")
    # util-linux prints the --nnp alias before --no-new-privs.
    names = re.findall(rb"^[ \t]*(?:(?:--nnp,|-[a-zA-Z],?)[ \t]+)?(--[a-z0-9-]+)(?=[ \t=]|$)",
                       result.stdout, re.MULTILINE)
    if names.count(b"--no-new-privs") != 1:
        raise RuntimeError("Unrecognized setpriv help")
    counts = [names.count(name) for name in (b"--landlock-access", b"--landlock-rule")]
    if counts == [0, 0]:
        return "setpriv lacks Landlock options"
    if counts != [1, 1]:
        raise RuntimeError("Ambiguous setpriv Landlock support")
    # This refusal requires file rules, but no user or network namespace.
    # A subsequent unshare denial must never mask a failed controller trial.
    if restricted is not None:
        restricted()
    trial = subprocess.run([trusted_tool("unshare"), "--user", "--map-current-user", "--net",
                            "--", helper, "--help"], **options)
    if (trial.returncode == 1 and not trial.stdout
            and trial.stderr == b"unshare: unshare failed: Operation not permitted\n"):
        return "user and network namespace creation denied"
    if uid_map_refused(trial):
        return MAPPING_DENIED
    if trial.returncode or trial.stderr or trial.stdout != result.stdout:
        output = "empty" if not trial.stdout else "matched" if trial.stdout == result.stdout else "changed"
        label = namespace_diagnostic(trial.stderr)
        raise RuntimeError(f"Namespace preflight failed (exit {trial.returncode}, stdout {output}, {label})")
    return None


def system_files():
    arch = os.uname().machine
    loader = {"x86_64": "/lib64/ld-linux-x86-64.so.2",
              "aarch64": "/lib/ld-linux-aarch64.so.1"}[arch]
    roots = [Path(p) for p in ("/usr/lib64", "/usr/lib", "/lib64", "/lib")]
    files = {Path(loader).resolve(strict=True): True}
    for folder in [Path(f"/usr/lib/{arch}-linux-gnu"), *roots]:
        for name in ("libc.so.6", "libpthread.so.0", "libm.so.6", "libdl.so.2",
                     "librt.so.1", "libgcc_s.so.1", "libstdc++.so.6"):
            try:
                path = (folder / name).resolve(strict=True)
            except FileNotFoundError:
                continue
            files.setdefault(path, False)
    for path in files:
        assert any(root in path.parents for root in roots)
        for entry in (path, *path.parents):
            meta = entry.lstat()
            expected = stat.S_ISREG if entry == path else stat.S_ISDIR
            assert expected(meta.st_mode) and not meta.st_uid and not meta.st_mode & 0o022
    return files


def namespace_tool(program, control):
    return [trusted_tool("unshare"), "--user", "--map-current-user", "--net", "--",
            *file_tool(program, control)]


def file_tool(program, control):
    args = [trusted_tool("setpriv"), "--no-new-privs", "--landlock-access",
            "fs:read-dir,read-file,execute,write-file,remove-dir,remove-file,make-char,make-dir,make-reg,make-sock,"
            "make-fifo,make-block,make-sym,refer,truncate",
            "--landlock-rule", "path-beneath:read-dir,read-file,write-file,remove-file,make-reg,make-sock,truncate:."]
    files = system_files()
    files[Path(program)] = True
    files[control] = False
    for path, execute in sorted(files.items()):
        rights = "read-file,execute" if execute else "read-file"
        args.extend(["--landlock-rule", f"path-beneath:{rights}:{path}"])
    for name in ("uid_map", "gid_map", "net/dev"):
        args.extend(["--landlock-rule", f"path-beneath:read-file:/proc/self/{name}"])
    args.extend(["--landlock-rule", "path-beneath:read-dir:/proc/self/fd"])
    return args + ["--"]


def controls(stack):
    listeners = []
    for family, host in [(socket.AF_INET, "127.0.0.1"), (socket.AF_INET6, "::1")]:
        for kind in (socket.SOCK_STREAM, socket.SOCK_DGRAM):
            listener = stack.enter_context(socket.socket(family, kind))
            listener.bind((host, 0))
            listener.settimeout(1)
            address = listener.getsockname()
            if address[1] < 32768:
                raise RuntimeError("Unsupported ephemeral port range")
            with socket.socket(family, kind) as sender:
                sender.settimeout(1)
                if kind == socket.SOCK_STREAM:
                    listener.listen()
                    sender.connect(address)
                    with listener.accept()[0] as peer:
                        assert peer.getpeername() == sender.getsockname()
                else:
                    sender.sendto(b"rlq", address)
                    data, peer = listener.recvfrom(4)
                    assert data == b"rlq" and peer[1] == sender.getsockname()[1]
            listeners.append(listener)
    return listeners


def expected_sibling_status():
    # Independently check both fixed local endpoints. No request is written.
    observations = []
    for path in ("/run/systemd/resolve/io.systemd.Resolve", "/var/run/nscd/socket"):
        try:
            entry = os.lstat(path)
        except OSError:
            observations.append("unknown")
            continue
        if not stat.S_ISSOCK(entry.st_mode) or entry.st_nlink != 1:
            observations.append("unknown")
            continue
        with socket.socket(socket.AF_UNIX) as probe:
            probe.setblocking(False)
            try:
                probe.connect(path)
                observations.append("reachable")
            except PermissionError:
                observations.append("denied")
            except OSError:
                observations.append("unknown")
    if "reachable" in observations:
        return 94
    if observations == ["denied", "denied"]:
        # Raw worker status only. Watcher requires positive controls too.
        return 84
    return 74


def foreign_landlock_controller(program, cwd, listeners, request):
    # The probe must not let a different executable use the socket channel
    # to cause datagrams on the host network.
    controller, worker = socket.socketpair()
    with controller, worker:
        controller.sendall(request)
        controller.shutdown(socket.SHUT_WR)
        controller.settimeout(1)
        result = subprocess.run(program, cwd=cwd, env={"LC_ALL": "C"}, stdin=worker,
                                capture_output=True, timeout=4)
        assert result.returncode == 1 and not result.stdout and not result.stderr
        # Drain any unread request before closing our copy. Otherwise a
        # reset on an early refusal could conceal a queued acknowledgement.
        worker.settimeout(1)
        while worker.recv(64):
            pass
        worker.close()
        assert controller.recv(1) == b""
        assert not select.select(listeners, [], [], 0.1)[0]


def restricted_controller(program, control, cwd, listeners):
    # Mirror the required file controls and sole sibling socket. The peer
    # is the true parent, but Python must never qualify as our watcher.
    # Send only the task ID, never a network mode or ports.
    command = file_tool(program[0], control) + program
    path = cwd / "other.sock"
    with socket.socket(socket.AF_UNIX) as sibling:
        sibling.bind(str(path))
        try:
            sibling.listen()
            foreign_landlock_controller(command, cwd, [*listeners, sibling],
                                        struct.pack("!i", os.getpid()))
        finally:
            path.unlink()
    assert not any(cwd.iterdir())


def confirm_mapping_denial(program, control, cwd, listeners, ports):
    # Exercise the full restricted invocation. An ordinary worker refusal
    # (exit 1 without the exact mapping diagnostic) is not sufficient.
    command = namespace_tool(program[0], control) + program
    result = subprocess.run(command, cwd=cwd, env={"LC_ALL": "C"}, input=ports,
                            capture_output=True, timeout=4, close_fds=True)
    if not uid_map_refused(result) or any(cwd.iterdir()) or select.select(listeners, [], [], 0.1)[0]:
        raise RuntimeError("Private worker did not confirm the namespace mapping denial")


def ci_namespace_ready(confirm, restricted=None, *, required=False):
    from linux_landlock import CASES, kernel_abi, run_cases
    abi = kernel_abi()
    # The required trial exercises pathname socket restrictions as well
    # as namespace isolation. A successful limited trial cannot substitute.
    if required and abi < 9:
        raise RuntimeError("Landlock ABI 9 or newer required for pathname socket restrictions")
    blocker = namespace_blocker(abi, restricted)
    if blocker == MAPPING_DENIED:
        confirm()
        if not required:
            # Exercise real watcher refusal and cleanup on restricted hosts.
            # A negative control cannot qualify a successful namespace launch.
            run_cases(abi, (("supervision::tests::linux_namespace_refusal", 3),))
    if blocker:
        if required:
            raise RuntimeError(f"Required Linux namespace trial blocked. {blocker}.")
        print(f"::warning::SKIPPED positive Linux namespace worker and watcher trials. {blocker}. "
              "Qualification remains blocked.", flush=True)
        return False
    cases = (("supervision::tests::linux_namespace_launch", 3),)
    if required:
        print(f"Landlock ABI {abi}. Namespace and direct fixtures required.", flush=True)
        cases = CASES + cases
        if any(abi < minimum for _, minimum in cases):
            raise RuntimeError("Required Linux trial cannot skip any Landlock fixture")
    run_cases(abi, cases)
    return True


def main(*, ci=False, required=False):
    if (not __debug__ or sys.platform != "linux" or not os.geteuid() or not os.getegid()
            or os.getuid() != os.geteuid() or os.getgid() != os.getegid()):
        raise RuntimeError("Requires normal Python assertions and a non-root Linux account")
    program = [str(Path("target/debug/rlq").resolve(strict=True)), "--runtime-network-probe"]
    with ExitStack() as stack:
        root = Path(stack.enter_context(tempfile.TemporaryDirectory()))
        cwd = root / "private"
        cwd.mkdir(mode=0o700)
        keys = root / "keys"
        keys.mkdir(mode=0o700)
        control = keys / "write-control"
        private = keys / "read-control"
        for marker in (control, private):
            marker.write_bytes(b"0" * 64)
            marker.chmod(0o600)
        listeners = controls(stack)
        ports = struct.pack("!4H", *(s.getsockname()[1] for s in listeners))

        def trial(prefix, request, expected, passed=()):
            result = subprocess.run(prefix + program, cwd=cwd, env={"LC_ALL": "C"},
                                    input=request, capture_output=True, timeout=4,
                                    pass_fds=passed)
            assert result.returncode == expected and not result.stdout and not result.stderr
            assert not select.select(listeners, [], [], 0.1)[0]

        # Missing and substituted sockets cannot establish a denial.
        # The current handshake expects the parent task ID before it accepts
        # a mode and ports. Neither a foreign parent nor an unsolicited
        # datagram request may receive an acknowledgement.
        foreign_landlock_controller(program, cwd, listeners, struct.pack("!i", os.getpid()))
        foreign_landlock_controller(program, cwd, listeners, bytes([0]) + ports)
        trial([], ports, 1)
        print("Unrestricted pipe and foreign controller refused. Loopback controls quiet.", flush=True)
        def restricted():
            restricted_controller(program, control, cwd, listeners)
            print("File-restricted foreign controller refused. Controls quiet.", flush=True)

        if ci or required:
            if not ci_namespace_ready(
                    lambda: confirm_mapping_denial(program, control, cwd, listeners, ports),
                    restricted, required=required):
                return
        else:
            restricted()
        tool = namespace_tool(program[0], control)
        trial(tool, ports, 1)
        path = Path(cwd) / "other.sock"
        path.touch()
        trial(tool, ports, 1)
        path.unlink()
        sibling = stack.enter_context(socket.socket(socket.AF_UNIX))
        sibling.bind(str(path))
        sibling.listen()
        sibling.settimeout(3)

        def sibling_trial(ack, expected):
            with subprocess.Popen(tool + program, cwd=cwd, env={"LC_ALL": "C"},
                                  stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                  stderr=subprocess.PIPE) as child:
                try:
                    child.stdin.write(ports)
                    child.stdin.close()
                    with sibling.accept()[0] as peer:
                        peer.settimeout(1)
                        creds = peer.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED,
                                                struct.calcsize("3i"))
                        assert struct.unpack("3i", creds) == (child.pid, os.geteuid(), os.getegid())
                        peer.sendall(ack)
                    assert child.wait(timeout=3) == expected
                    assert not child.stdout.read() and not child.stderr.read()
                finally:
                    if child.poll() is None:
                        child.kill()
            assert not select.select(listeners + [sibling], [], [], 0.1)[0]

        # Even with separate namespaces and no-new-privileges, a worker
        # that can open the disposable control for write must refuse.
        trial(tool[:7] + ["--"], ports, 1)
        # A worker with an extra read grant must fail before socket contact.
        trial(tool[:-1] + ["--landlock-rule", f"path-beneath:read-file:{private}", "--"],
              ports, 1)
        # Listing the credentials must fail even if both file controls work.
        assert sorted(p.name for p in keys.iterdir()) == ["read-control", "write-control"]
        trial(tool[:-1] + ["--landlock-rule", f"path-beneath:read-dir:{keys}", "--"],
              ports, 1)
        assert not select.select([sibling], [], [], 0.1)[0]
        sibling_trial(b"p", expected_sibling_status())
        sibling_trial(b"x", 1)
        trial(tool, ports[:-1], 1)
        trial(tool, ports + b"x", 1)
        trial(tool, bytes(8), 1)
        left, right = socket.socketpair()
        with left, right:
            left.settimeout(1)
            right.settimeout(1)
            left.sendall(b"ok")
            assert right.recv(2) == b"ok"
            trial(tool, ports, 1, (left.fileno(),))
        sibling_trial(b"p", expected_sibling_status())
        for marker in (control, private):
            with marker.open("r+b") as check:
                assert check.read() == b"0" * 64
    print("Linux loopback controls passed. Sibling socket reachable. DNS untested.")


if __name__ == "__main__":
    if sys.argv[1:] not in ([], ["--ci"], ["--require-namespace"]):
        raise SystemExit("Expected no arguments, --ci or --require-namespace")
    main(ci=sys.argv[1:] == ["--ci"], required=sys.argv[1:] == ["--require-namespace"])
