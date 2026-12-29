"""Opt-in signed client launches against disposable, synthetic text gateways."""
import os
from pathlib import Path
import re
import signal
import socket
import subprocess
import tempfile

from claude_route import gateway


TEST = ["cargo", "test", "--offline", "--locked", "-p", "rlq-actions",
        "--features", "https", "signed_client_launch"]


def launch(root, name, port, token):
    if not (str(int(port)) == port and 0 < int(port) < 65536 and re.fullmatch("[0-9a-f]{64}", token)):
        raise RuntimeError("Invalid synthetic gateway handoff")
    path = root / "client"
    with socket.socket(socket.AF_UNIX) as channel:
        channel.bind(str(path))
        path.chmod(0o600)
        channel.listen(1)
        channel.settimeout(15)
        # Neither cargo arguments nor the test environment contain the key.
        # Capture even failure diagnostics without echoing any client output.
        env = dict(os.environ, RLQ_CLIENT_CHANNEL=str(path), CARGO_TERM_COLOR="never")
        with subprocess.Popen([*TEST, "--", "--ignored"], env=env, stdin=subprocess.DEVNULL,
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                              start_new_session=True) as process:
            try:
                connection, _ = channel.accept()
                with connection:
                    path.unlink()
                    connection.settimeout(5)
                    connection.sendall(f"{name} {port} {token}\n".encode("ascii"))
                output, _ = process.communicate(timeout=45)
            finally:
                if process.poll() is None:
                    try:
                        os.killpg(process.pid, signal.SIGKILL)
                    except ProcessLookupError:
                        pass
                    process.wait(timeout=5)
    if token.encode("ascii") in output:
        raise RuntimeError("The test process exposed the gateway key")
    passed = re.findall(rb"^test (?:\w+::)*signed_client_launch \.\.\. ok$", output, re.MULTILINE)
    if process.returncode != 0 or len(passed) != 1:
        raise RuntimeError(f"Expected one passing {name} launch test, exit {process.returncode}")


def main():
    if not __debug__:
        raise RuntimeError("Gateway checks require assertions")
    # Avoid spending the fixture's bounded listening window compiling clients.
    subprocess.run([*TEST, "--no-run"], check=True)
    subprocess.run(["cargo", "test", "--offline", "--locked", "-p", "rlq-engine",
                    "--features", "gateway-http", "--no-run"], check=True)
    qualified = subprocess.run(
        ["cargo", "test", "--offline", "--locked", "-p", "rlq-engine",
         "--features", "gateway-http", "--lib", "qualify_client_images", "--", "--ignored"],
        check=True, timeout=90, stdout=subprocess.PIPE,
        env=dict(os.environ, CARGO_TERM_COLOR="never"))
    if not re.search(rb"^test supervision::client::qualify_client_images \.\.\. ok$",
                     qualified.stdout, re.MULTILINE):
        raise RuntimeError("Missing publisher and image qualification")
    print("Both signed client images qualified", flush=True)
    for name in ("codex", "claude"):
        with tempfile.TemporaryDirectory(dir="/private/tmp") as tmp:
            root = Path(tmp)
            # The gateway context checks that its own test completed successfully.
            with gateway(root, name) as (port, token):
                launch(root, name, port, token)
        print(f"Signed {name} launcher and synthetic gateway passed", flush=True)


if __name__ == "__main__":
    main()
