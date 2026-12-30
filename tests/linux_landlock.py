"""Check the two native Landlock fixtures without enabling runtime launch."""
import ctypes
import errno
import os
from pathlib import Path
import re
import subprocess
import sys


CASES = (
    ("supervision::landlock::namespace_layers_refuse_replacement_after_first_grant", 3),
    ("supervision::tests::linux_landlock_launch", 4),
)


def kernel_abi():
    if (sys.platform != "linux" or os.uname().machine not in ("x86_64", "aarch64")
            or ctypes.sizeof(ctypes.c_void_p) != 8):
        raise RuntimeError("Expected a native 64-bit Linux x86_64 or aarch64 runner")
    if (not os.getuid() or not os.getgid() or os.getuid() != os.geteuid()
            or os.getgid() != os.getegid()):
        raise RuntimeError("Landlock fixtures require an ordinary non-root account")

    # Both supported Linux ABIs use __NR_landlock_create_ruleset = 444.
    # LANDLOCK_CREATE_RULESET_VERSION (1) queries support with no attributes.
    # No ruleset is created and no permissions or namespaces are changed.
    syscall = ctypes.CDLL(None, use_errno=True).syscall
    syscall.restype = ctypes.c_long
    syscall.argtypes = (ctypes.c_long,)
    result = syscall(444, ctypes.c_void_p(), ctypes.c_size_t(0), ctypes.c_uint(1))
    if result > 0:
        return result
    error = ctypes.get_errno()
    # A syscall filter can synthesize an unsupported result. Never turn a
    # blocked or ambiguous probe into a successful skip.
    if (result == -1 and error in (errno.ENOSYS, errno.EOPNOTSUPP)
            and re.findall(rb"^Seccomp:\s*(\d+)$", Path("/proc/self/status").read_bytes(),
                           re.MULTILINE) == [b"0"]):
        return 0
    raise RuntimeError(f"Cannot establish Landlock ABI (result {result}, errno {error})")


def failure_stage(output):
    # Nested watcher errors travel on stderr and libtest captures the
    # parent on stdout. Never emit paths, panic payloads or CI commands.
    stages = {b"preflight", b"worker-path", b"file-controls", b"worker-policy", b"socket-controls",
              b"worker-spawn", b"file-rules", b"network-rules", b"child-exec",
              b"worker-identity", b"worker-result", b"worker-descriptors", b"worker-controls",
              b"worker-directory", b"worker-peer", b"worker-request", b"worker-tcp", b"worker-udp",
              b"worker-ipc", b"socket-observation", b"probe-cleanup", b"server-review"}
    for line in reversed(output.splitlines()):
        stage = line.removeprefix(b'Error: "RLQ_LANDLOCK ').removesuffix(b'"')
        if line.startswith(b'Error: "RLQ_LANDLOCK ') and line.endswith(b'"') and stage in stages:
            return stage.decode("ascii")
    for marker, label in (
        (b"inherited descriptors:", "descriptor inventory"),
        (b"system file grants:", "system file grants"),
        (b"watcher launch:", "watcher launch"),
        (b"watcher exited before handshake:", "watcher handshake"),
        (b"watcher failed for landlock", "watcher shutdown"),
        (b"PermissionDenied", "permission denied"),
        (b"TimedOut", "timeout"),
        (b"... FAILED", "fixture assertion"),
        (b"running 0 tests", "missing case"),
        (b"could not compile", "compilation"),
    ):
        if marker in output:
            return label
    return "missing exact evidence"


def run_cases(abi, cases):
    failed = []
    for name, minimum in cases:
        if abi < minimum:
            print(f"::warning::SKIPPED {name} requires Landlock ABI {minimum}. "
                  "Qualification remains blocked.", flush=True)
            continue
        print(f"Running {name}", flush=True)
        trial = subprocess.run(
            ["cargo", "test", "--offline", "--locked", "-p", "rlq-engine",
             "--features", "gateway-http", "--lib", "--", "--ignored", "--exact",
             name, "--test-threads=1", "--color=never"],
            stdin=subprocess.DEVNULL, capture_output=True, close_fds=True, timeout=600,
        )
        lines = trial.stdout.splitlines()
        cases = [line for line in lines if line.startswith(b"test ") and not line.startswith(b"test result:")]
        summaries = [line for line in lines if line.startswith(b"test result:")]
        if (trial.returncode or cases != [f"test {name} ... ok".encode("ascii")]
                or lines.count(b"running 1 test") != 1
                or len(summaries) != 1
                or not summaries[0].startswith(b"test result: ok. 1 passed; 0 failed; 0 ignored;")):
            failed.append(name)
            stage = failure_stage((trial.stderr or b"") + b"\n" + trial.stdout)
            print(f"::error::{name} failed or missing exact execution evidence "
                  f"(Cargo exit {trial.returncode}, stage={stage})", flush=True)
        else:
            print(f"PASS {name}", flush=True)
    if failed:
        raise SystemExit("Landlock failures: " + ", ".join(failed))


def run(abi):
    print(f"Landlock ABI {abi}" if abi else "Kernel Landlock unavailable", flush=True)
    run_cases(abi, CASES)
    print("Fixture checks only. No runtime isolation rating or release approval.")


if __name__ == "__main__":
    run(kernel_abi())
