"""Live AppKit modal trials in an isolated test application with no worker."""
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import time

from comparison_native import fixture, LABELS
from diagnostic_dialog import DRIVER

RESULTS = r'''
  private var tested = false
  @objc private func checkOwner() {
    if !tested {
      tested = true
      guard alert.window.isVisible, let close = alert.buttons.first,
        alert.window.defaultButtonCell === close.cell,
        let scroll = alert.accessoryView?.subviews.first as? NSScrollView,
        let body = scroll.documentView as? NSTextView, !body.isEditable,
        !body.isRichText, body.string.contains("private task"),
        !body.string.contains("\u{202e}"), !body.string.contains("\u{1b}"),
        alert.buttons.count == (consent.blind ? 3 : 2)
      else { exit(51) }
      if let suggestion = ProcessInfo.processInfo.environment["TEST_SUGGESTION"] {
        guard body.string.contains(suggestion), body.string.contains("[1,2]"),
          field.stringValue.isEmpty else { exit(55) }
      }
      let action = ProcessInfo.processInfo.environment["TEST_DECISION"]
      if action == "cancel" { close.performClick(nil) }
      else if action == "rank" {
        guard consent.blind, let button = alert.buttons.last, !button.isEnabled else { exit(52) }
        field.stringValue = "2 2"
        controlTextDidChange(Notification(name:NSText.didChangeNotification))
        if button.isEnabled { exit(53) }
        field.stringValue = "2 1"
        controlTextDidChange(Notification(name:NSText.didChangeNotification))
        if !button.isEnabled { exit(54) }
        button.performClick(nil)
      } else if action == "eof" { FileHandle.standardError.write(Data([0x7f])) }
      else { alert.buttons[1].performClick(nil) }
    }
'''


def trial(binary, kind, action, blind=True, judged=False):
    request = fixture(kind, blind, judged)
    plan = request["plan"]
    if kind != "results":
        now = int(time.time())
        plan.update(created_at=now, expires_at=now + 1800)
    else:
        # Exercise the separate large-frame reader beyond the approval limit.
        for model in plan["report"]["models"]:
            model["tasks"][0]["runs"][0]["response"] += "x" * 40000
    command = [binary, f"--comparison-{kind}"]
    env = {"TEST_DECISION": action}
    if judged:
        env["TEST_SUGGESTION"] = json.loads(LABELS.read_bytes())["suggestion"]
    with subprocess.Popen(command, cwd=binary.parent, env=env,
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as child:
        try:
            child.stdin.write(json.dumps(request, separators=(",", ":")).encode() + b"\n")
            child.stdin.flush()
            if action == "eof":
                import os
                import select
                deadline = time.monotonic() + 15
                while time.monotonic() < deadline:
                    if select.select([child.stderr], [], [], 1)[0]:
                        chunk = os.read(child.stderr.fileno(), 4096)
                        assert chunk
                        if b"\x7f" in chunk:
                            break
                else:
                    raise TimeoutError(kind)
                child.stdin.close()
            status = child.wait(timeout=20)
            output = child.stdout.read()
            if action in ("cancel", "eof"):
                assert status == 130 and not output, (kind, action, status)
            else:
                assert status == 0, (kind, action, status, child.stderr.read()[-400:])
                decision = dict(challenge=request["challenge"], plan_hash=plan["plan_hash"])
                if kind == "results":
                    decision["ranking"] = [2, 1] if action == "rank" else []
                else:
                    decision["execute" if kind == "consent" else kind] = True
                assert json.loads(output) == decision
        finally:
            if child.poll() is None:
                child.kill()
    print("Passed", kind, action, "blind" if blind else "identified", flush=True)


def main():
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp).resolve()
        bundle = root / "Comparison Trial.app/Contents"
        binary = bundle / "MacOS/ReliquaryGallery"
        binary.parent.mkdir(parents=True)
        words = bundle / "Resources" / LABELS
        words.parent.mkdir(parents=True)
        shutil.copyfile(LABELS, words)
        shutil.copyfile("desktop/Info.plist", bundle / "Info.plist")
        for file, dest, marker, driver in [
            ("Host.swift", "main.swift", "checkParent", DRIVER),
            ("Comparison.swift", "Comparison.swift", "checkOwner", RESULTS),
        ]:
            source = (Path("desktop") / file).read_text()
            start = "  @objc private func " + marker + "() {"
            assert source.count(start) == 1
            (root / dest).write_text(source.replace(start, driver))
        subprocess.run(["swiftc", "-D", "RLQ_COMPARISON", "-module-cache-path", "target/swift-cache",
                        root / "main.swift", root / "Comparison.swift", "-o", binary],
                       check=True, timeout=120)
        for kind in ["consent", "results", "save", "judge"]:
            for action in ["cancel", "eof", "approve"]:
                trial(binary, kind, action)
        trial(binary, "results", "rank")
        trial(binary, "results", "approve", False)
        trial(binary, "save", "approve", False)
        trial(binary, "results", "rank", judged=True)
        trial(binary, "results", "approve", False, judged=True)


if __name__ == "__main__":
    main()
