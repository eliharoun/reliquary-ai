"""One semantic question on each local surface in a caller-owned Ollama sandbox."""
import json
import os
import pty
import re
import select
import subprocess
import termios
import time

from contracts.switch_gallery import ADDRESS, LIMIT, SwitchingGallery


QUESTION = "What is the capital of France? Reply with just the city name."
ANSWER = re.compile(r"\bParis\b", re.IGNORECASE)


def streamed_question(gallery):
    """Use the real worker but allow a variable number of visible answer deltas."""
    gallery.check()
    chat = gallery._send("ollamachat", **gallery.binding, id=gallery.offer, confirmation=ADDRESS)
    assert chat == dict(**gallery.status, id=gallery._fresh(chat["id"]), turn=0)
    gallery.own(gallery.server)
    worker = gallery.worker
    packet = (json.dumps(dict(op="ollamaturn", **gallery.binding, id=chat["id"],
                              prompt=QUESTION)) + "\n").encode()
    assert select.select([], [worker.stdin], [], 5)[1]
    assert worker.stdin.write(packet) == len(packet)
    deadline = time.monotonic() + 120
    pending = bytearray()
    answer = []
    total = 0
    while True:
        while b"\n" not in pending:
            remaining = deadline - time.monotonic()
            if remaining <= 0 or not select.select([worker.stdout], [], [], remaining)[0]:
                raise TimeoutError("Qwen gallery generation")
            chunk = os.read(worker.stdout.fileno(), 65536)
            total += len(chunk)
            assert chunk and total <= LIMIT and gallery.server.poll() is None
            pending.extend(chunk)
        line, _, pending = pending.partition(b"\n")
        frame = json.loads(line)
        if "delta" not in frame:
            assert not pending and set(frame) == {"result"}
            turn = frame["result"]
            assert turn == dict(**gallery.status, id=gallery._fresh(turn["id"]), turn=1)
            break
        text = frame["delta"]["text"]
        assert isinstance(text, str) and text and len(answer) < 65536
        assert frame == {"delta": dict(id=chat["id"], text=text)}
        answer.append(text)
    end = gallery._send("ollamaend", **gallery.binding, id=turn["id"])
    assert end == dict(**gallery.status, id=turn["id"], inquiry=end["inquiry"])
    gallery.offer = gallery._inquiry(end)
    gallery.check()
    return bool(answer and ANSWER.search("".join(answer)))


def terminal(gallery, item):
    model = gallery.binding["model"]
    command = ["target/debug/rlq", "--vault", gallery.vault, "run", model, "--engine", "ollama",
               "--provider-folder", gallery.models, "--provider-item", item,
               "--context", "512", "--no-history"]
    env = dict(HOME=str(gallery.root), RELIQUARY_HOME=str(gallery.state), TERM="dumb", NO_COLOR="1")
    gallery.check()
    master, slave = pty.openpty()
    try:
        mode = termios.tcgetattr(slave)
        mode[3] &= ~(termios.ECHO | termios.ECHONL)
        termios.tcsetattr(slave, termios.TCSANOW, mode)
        with subprocess.Popen(command, env=env, stdin=slave, stdout=slave, stderr=slave) as child:
            try:
                deadline = time.monotonic() + 180

                def until(marker):
                    output = bytearray()
                    while marker not in output:
                        assert gallery.server.poll() is None and len(output) < LIMIT
                        if time.monotonic() >= deadline:
                            raise TimeoutError("Qwen terminal chat")
                        if select.select([master], [], [], .1)[0]:
                            chunk = os.read(master, 4096)
                            assert chunk and len(output) + len(chunk) <= LIMIT
                            output.extend(chunk)
                        elif child.poll() is not None:
                            raise RuntimeError("Terminal chat exited before completing the exchange")
                    return bytes(output)

                review = until(b"press Enter to cancel.")
                assert f"{model}  {gallery.tag}  {ADDRESS}".encode() in review
                assert b"History is off." in review and str(gallery.models).encode() not in review
                gallery.own(gallery.server)
                os.write(master, (ADDRESS + "\n").encode())
                assert b"History is off." in until(b"\n> ")
                gallery.own(gallery.server)
                os.write(master, (QUESTION + "\n").encode())
                answer = until(b"\n> ").partition(b"\n> ")[0]
                os.write(master, b"/quit\n")
                until(b"Chat closed.")
                assert child.wait(timeout=10) == 0
                assert QUESTION.encode() not in answer
                return bool(ANSWER.search(answer.decode()))
            finally:
                if child.poll() is None:
                    child.kill()
                    child.wait(timeout=5)
    finally:
        os.close(master)
        os.close(slave)


def ask(gallery):
    command = ["target/debug/rlq", "--vault", gallery.vault, "--json", "ask", QUESTION,
               "--with", "ollama", "--local-model", gallery.tag, "--disclose-to", ADDRESS]
    for preview in (True, False):
        gallery.check()
        result = subprocess.run(command + (["--dry-run"] if preview else []),
                                env=dict(HOME=str(gallery.root), RELIQUARY_HOME=str(gallery.state)),
                                stdin=subprocess.DEVNULL, capture_output=True, timeout=120)
        assert result.returncode == 0, (preview, result.returncode, json.loads(result.stdout)["error"]["code"])
        report = json.loads(result.stdout)["data"]
        assert report["model"] == gallery.tag and report["provider"] == "ollama"
        assert report["untrusted"] and not report["qualified"]
        assert not report["inventory"] and report["permitted"] == []
        assert report["execution"] is not preview and report["disclosed"] is not preview
        if not preview:
            assert not report["step_limit"] and report["inspections"] == []
            assert set(report["reply"]) == {"answer"} and ANSWER.search(report["reply"]["answer"])
    print("Qwen answered a scoped Ask request without inventory access")


def exercise(root, vault, models, model, item, server, own):
    if not __debug__ or server.poll() is not None or ANSWER.search(QUESTION):
        raise RuntimeError("Expected an isolated live server and independent answer check")
    with SwitchingGallery(root, vault, models, server, own) as gallery:
        def snapshot():
            return {path: (s.st_ino, s.st_size, s.st_mode, s.st_mtime_ns)
                    for base in (gallery.state, vault, models) for path in base.rglob("*")
                    for s in [path.lstat()]}

        before = snapshot()
        gallery.load(model, item)
        gallery_ok = streamed_question(gallery)
        try:
            cli_ok = terminal(gallery, item)
            if os.environ.get("RLQ_LIVE_BROWSER") == "1":
                from contracts.live_browser import session
                gallery.check()
                command = ["target/debug/rlq", "--vault", vault, "run", model, "--engine", "ollama",
                           "--provider-folder", models, "--provider-item", item, "--context", "512",
                           "--browser", "--no-history"]
                session(root, command, server, False, qwen=True)
                gallery.check()
                assert snapshot() == before
                print("Private browser answered before and after clearing and closed without history")
            ask(gallery)
        finally:
            gallery.unload()
        assert gallery_ok, "Expected city absent from the gallery stream"
        assert cli_ok, "Expected city absent from the terminal reply"
    own(server)
    assert snapshot() == before
    print("Qwen answered the capital question in the gallery and CLI, then unloaded without history")
    assert gallery._inventory("/api/ps") == []
    own(server)
    subprocess.run([root / "preview", root, "--ollama-qwen", models, model],
                   env=dict(HOME=str(root), RELIQUARY_HOME=str(gallery.state)),
                   stdin=subprocess.DEVNULL, check=True, timeout=300)
    assert gallery._inventory("/api/ps") == [] and snapshot() == before
    print("Qwen answered in the native WebKit window, cleared the transcript and unloaded")
