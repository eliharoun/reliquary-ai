"""Exercise the offline server adapter reviewer with synthetic text only."""
from hashlib import sha256
import json
import os
from pathlib import Path
import subprocess
import tempfile


TOOL = Path("target/debug/examples/review_adapter" + (".exe" if os.name == "nt" else "")).resolve()
OPTIONS = {
    "--model": "PATH", "--host": "HOST", "--cors-origins": "ORIGINS",
    "--offline": "", "--no-ui": "", "--fit": "MODE", "--ctx-size": "N",
    "--alias": "NAME", "--api-key-file": "PATH",
}
CPU = "Available devices:\n"
METAL = CPU + "  Metal0: private-device-label (32768 MiB, 30000 MiB free)\n"


def help_text(omit=()):
    return "".join(
        flag + (" " + arg if arg else "") + "    private-help-sentinel\n"
        for flag, arg in OPTIONS.items() if flag not in omit
    )


def unique(pairs):
    result = dict(pairs)
    assert len(result) == len(pairs)
    return result


def exercise(root):
    env = dict(HOME=str(root), USERPROFILE=str(root), RELIQUARY_HOME=str(root / "profile"),
               RELIQUARY_OFFLINE="1")
    if os.name == "nt":
        env["SystemRoot"] = os.environ["SystemRoot"]

    def invoke(request, status=2, *args):
        raw = request if isinstance(request, bytes) else json.dumps(request).encode()
        result = subprocess.run([TOOL, *args], input=raw, capture_output=True, cwd=root,
                                env=env, timeout=15)
        assert result.returncode == status, (result.returncode, status, len(raw))
        assert not result.stderr and not list(root.iterdir())
        if status == 2:
            assert not result.stdout
            return
        assert 0 < len(result.stdout) < 1024
        assert b"private-" not in result.stdout and str(root).encode() not in result.stdout
        return json.loads(result.stdout, object_pairs_hook=unique)

    def review(help_output, devices=CPU, count=0, missing=()):
        report = invoke(dict(help=help_output, devices=devices), int(bool(missing)))
        assert report == dict(missing=list(missing), device_count=count, verified=False,
                              help_sha256=sha256(help_output.encode()).hexdigest(),
                              devices_sha256=sha256(devices.encode()).hexdigest())
        assert report["verified"] is False and type(report["device_count"]) is int
        return report

    complete = help_text()
    cpu = review(complete)
    review(complete, METAL, 1)
    review(complete.replace("\n", "\r\n"), METAL.replace("\n", "\r\n"), 1)
    rows = [f"  CUDA{i}: private-device-label (8192 MiB, {i} MiB free)\n" for i in range(33)]
    review(complete, CPU + "".join(rows[:32]), 32)
    full_help = complete.ljust(256 << 10, "\n")
    device_room = (16 << 10) - len(CPU)
    full_devices = CPU + "".join(
        row.replace("private-device-label", "x" * (
            device_room // 32 + int(i < device_room % 32) - len(row) + len("private-device-label")
        )) for i, row in enumerate(rows[:32])
    )
    assert len(full_devices.encode()) == 16 << 10
    review(full_help, full_devices, 32)
    for flag in OPTIONS:
        review(help_text([flag]), METAL, 1, [flag])
    absent = ["--host", "--offline", "--api-key-file"]
    review(help_text(absent) + "--host-name NAME    mentions --host --offline --api-key-file\n",
           missing=absent)

    valid = dict(help=complete, devices=CPU)
    # An advertised choice must include the literal argument sent at launch.
    # Aliases before and after a required switch use that same argument slot.
    choices = complete.replace("--fit MODE", "-f,    --fit [off|on]")
    choices = choices.replace("--cors-origins ORIGINS", "--cors-origins, -o [localhost|other]")
    review(choices)
    review(choices.replace("\n", "\r\n"), METAL, 1)
    review(complete.replace("--fit MODE", "--fit <mode>")
                   .replace("--cors-origins ORIGINS", "--cors-origins <origins>"))
    for slot, required, other in (("[off|on]", "on", "off"),
                                  ("[localhost|other]", "localhost", "other")):
        for bad in (f"[{other}|auto]", f"[{required.upper()}|{other}]",
                    f"[{other}|{required}-extra]", f"[{required}|{required}]",
                    f"[{required}|{other}|{other}]", f"[{required}|]",
                    f"[{required}||{other}]", f"[{required}|{other}"):
            # Even an exact mention in the description cannot fix a bad slot.
            invoke(dict(valid, help=choices.replace(slot, bad + "    " + required)))
    for flag, arg in OPTIONS.items():
        if arg and flag not in ("--fit", "--cors-origins"):
            invoke(dict(valid, help=complete.replace(f"{flag} {arg}", f"-x, {flag} [on|localhost]")))
    raw = json.dumps(valid).encode()
    invoke(valid, 2, "private-path")
    for bad in (b"", b"\xff", raw + raw, raw + b"x", b'{"help":"private-extra",' + raw[1:],
                [complete, CPU], {}, dict(help=complete), dict(devices=CPU),
                dict(valid, verified=True), dict(valid, help=None), dict(valid, devices=[CPU])):
        invoke(bad)
    for flag, arg in OPTIONS.items():
        invoke(dict(valid, help=complete + help_text(set(OPTIONS) - {flag})))
        wrong = flag + ("" if arg else " PATH") + "    private-help-sentinel\n"
        invoke(dict(valid, help=help_text([flag]) + wrong))
    for bad in ("", complete.rstrip(), complete + "\x1b[2J\n", complete + "\0\n",
                complete.replace("--model PATH", "--model path"),
                complete.replace("--model PATH", "--model PATH OTHER"),
                full_help + "\n"):
        invoke(dict(valid, help=bad))
    for bad in ("", CPU.rstrip(), METAL.rstrip(), "0, 8192, 4096\n",
                METAL.replace("30000", "32769"), METAL + METAL[len(CPU):],
                METAL + "private-invalid-device\n", CPU + "".join(rows),
                full_devices.replace("x", "xx", 1)):
        invoke(dict(valid, devices=bad))
    # Bound the complete input, independent of the two decoded field limits.
    padded = raw.ljust(1 << 20, b" ")
    assert invoke(padded, 0) == cpu
    invoke(padded + b" ")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Run with assertions enabled")
    with tempfile.TemporaryDirectory() as directory:
        exercise(Path(directory).resolve())
    print("Offline adapter review, exact switches, device bounds and redaction passed")
