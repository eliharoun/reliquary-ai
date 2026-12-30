"""Opt-in native modal trial. The disposable app contains no worker or vault."""
import argparse
from hashlib import sha256
import json
import os
from pathlib import Path
import select
import shutil
import subprocess
import tempfile
import time

from diagnostic_native import fixture, encode
from quantize_native import fixture as conversion_fixture
from serving_native import fixture as serving_fixture, pair_fixture
from vault_chat_native import fixture as chat_fixture

# Drive the real AppKit controls in the temporary host only. The parent is
# this test, and discards the synthetic reply. Never pair with an app worker.
DRIVER = r'''
  private var tested = false
  @objc private func checkParent() {
    if !tested {
      tested = true
      guard let cancel = alert.buttons.first, let run = alert.buttons.last,
        !run.isEnabled, record.state == .off, alert.window.isVisible,
        alert.window.defaultButtonCell === cancel.cell
      else { exit(31) }
      if consent is DiagnosticConsent {
        field.stringValue = consent.hash
        updateConsent()
        if run.isEnabled { exit(32) }
        field.stringValue += " "
        record.performClick(nil)
      } else {
        guard record.superview == nil else { exit(35) }
        field.stringValue = consent.hash + " "
        updateConsent()
      }
      if run.isEnabled { exit(33) }
      field.stringValue = consent.hash
      updateConsent()
      if !run.isEnabled { exit(34) }
      switch ProcessInfo.processInfo.environment["TEST_DECISION"] {
      case "cancel": cancel.performClick(nil)
      case "approve": run.performClick(nil)
      default: FileHandle.standardError.write(Data([0x7f]))
      }
    }
'''


def trial(app, case, digest, kind):
    conversion = kind == "quantize"
    envelope = conversion_fixture() if conversion else fixture()
    if kind == "serving":
        envelope = serving_fixture()
    if kind == "serving-pair":
        envelope = pair_fixture()
    if kind == "vault-chat":
        envelope = chat_fixture()
    envelope["labels_sha256"] = digest
    now = int(time.time())
    if conversion:
        envelope["created_at"] = now
        expected = dict(challenge=envelope["challenge"], plan_hash=envelope["plan"]["hash"], convert=True)
    elif kind == "vault-chat":
        envelope["plan"].update(created_at=now, expires_at=now + 1800)
        expected = dict(challenge=envelope["challenge"], plan_hash=envelope["plan"]["approval"], chat=True)
    elif kind == "serving-pair":
        for target in envelope["plan"]["targets"]:
            target.update(created_at=now, expires_at=now + 1800)
        expected = dict(challenge=envelope["challenge"], plan_hash=envelope["plan"]["plan_hash"], serve_pair=True)
    else:
        envelope["plan"].update(created_at=now, expires_at=now + 1800)
        expected = dict(challenge=envelope["challenge"], plan_hash=envelope["plan"]["plan_hash"])
        expected["serve" if kind == "serving" else "record"] = True
    with subprocess.Popen([app, f"--{kind}-consent"], cwd=app.parent, env={"TEST_DECISION": case},
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as p:
        try:
            p.stdin.write(encode(envelope) + b"\n")
            p.stdin.flush()
            if case in ("eof", "extra"):
                until = time.monotonic() + 10
                while time.monotonic() < until:
                    if select.select([p.stderr], [], [], 1)[0]:
                        chunk = os.read(p.stderr.fileno(), 4096)
                        assert chunk, (case, p.poll())
                        if b"\x7f" in chunk:
                            break
                else:
                    raise TimeoutError(case)
                if case == "eof":
                    p.stdin.close()
                else:
                    p.stdin.write(b"!")
                    p.stdin.flush()
            code = p.wait(timeout=15)
            result = p.stdout.read()
            assert code == (0 if case == "approve" else 130), (case, code, p.stderr.read()[-400:])
            if case == "approve":
                assert json.loads(result) == expected
            else:
                assert not result
        finally:
            if p.poll() is None:
                p.kill()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--serving-pair", action="store_true", help="Only test the two-model approval dialog")
    group.add_argument("--vault-chat", action="store_true", help="Only test offline chat approval")
    args = parser.parse_args()
    kinds = ("diagnostic", "quantize", "serving", "serving-pair", "vault-chat")
    if args.serving_pair:
        kinds = ("serving-pair",)
    elif args.vault_chat:
        kinds = ("vault-chat",)
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp).resolve()
        app = root / "Diagnostic Trial.app/Contents"
        labels = app / "Resources/locales/en/diagnostic.json"
        binary = app / "MacOS/ReliquaryGallery"
        labels.parent.mkdir(parents=True)
        binary.parent.mkdir()
        shutil.copyfile("desktop/Info.plist", app / "Info.plist")
        src = Path("desktop/Host.swift").read_text()
        before = "  @objc private func checkParent() {"
        assert src.count(before) == 1
        main = root / "main.swift"
        main.write_text(src.replace(before, DRIVER))
        subprocess.run(["swiftc", "-module-cache-path", "target/swift-cache", main, "-o", binary],
                       check=True, timeout=120)
        for kind in kinds:
            labels = labels.with_name(f"{kind.removesuffix('-pair')}.json")
            text = json.loads((Path("locales/en") / labels.name).read_bytes())
            text["pair_title" if kind == "serving-pair" else "title"] = "Disposable interface test"
            labels.write_bytes(encode(text))
            for case in ("eof", "extra", "cancel", "approve"):
                trial(binary, case, sha256(labels.read_bytes()).hexdigest(), kind)
                print("AppKit", kind, "trial passed", case)


if __name__ == "__main__":
    main()
