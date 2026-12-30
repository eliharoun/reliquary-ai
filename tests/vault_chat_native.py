"""Validate the Mac vault chat consent sheet without launching a worker or runtime."""
from base64 import b64encode
from hashlib import sha256
import json
from pathlib import Path
import subprocess
import tempfile

from diagnostic_native import ISSUED, EXPIRES, fixture as diagnostic


LABELS = Path("locales/en/vault-chat.json")


def fixture():
    sample = diagnostic()["plan"]
    plan = dict(vault_id=sample["vault_id"], model_id=sample["model_id"], content="7"*64,
                name="Small local model", context=512, target="macos-arm64-metal", version="v1.10.0",
                signer="1"*64, manifest="2"*64, workspace_bytes=86016, history=False, browser=False,
                approval="a"*64, created_at=ISSUED, expires_at=EXPIRES)
    return dict(challenge="b"*64, labels_sha256=sha256(LABELS.read_bytes()).hexdigest(), plan=plan)


def encode(value):
    return json.dumps(value, ensure_ascii=False, separators=(",", ":")).encode()


def cases():
    doc = fixture()
    plan = doc["plan"]
    line = encode(doc)
    yield line, ISSUED, True
    yield line, EXPIRES-1, True
    yield line, ISSUED-1, False
    yield line, EXPIRES, False
    yield encode(diagnostic()), ISSUED, False
    yield line.replace(b'"history":false', b'"history":true,"history":false'), ISSUED, False
    yield line.replace(b'"plan":', b'"plan":{},"plan":'), ISSUED, False
    yield line.replace(b'"browser"', br'"br\u006fwser"'), ISSUED, False
    yield line[:-1]+b",}", ISSUED, False
    yield line.ljust(65536), ISSUED, False
    for value in ['Quoted "name" and \\ model. 雪', "é"*128]:
        yield encode(dict(doc, plan=dict(plan, name=value))), ISSUED, True
    for obj in (doc, plan):
        for key in list(obj):
            old = obj.pop(key)
            yield encode(doc), ISSUED, False
            obj[key] = None
            yield encode(doc), ISSUED, False
            obj[key] = old
        obj["prompt"] = "Send me"
        yield encode(doc), ISSUED, False
        del obj["prompt"]
    for key in ("challenge", "labels_sha256"):
        yield encode(dict(doc, **{key: "0"*63})), ISSUED, False
    invalid = dict(name=["", "   ", "é"*129, " bad", "bad ", "bad\nline", "a\u202eB", "a\u200bB",
                         "a\u00a0B", "a\u2028B", "a\x7fB"],
                   model_id=[plan["vault_id"], plan["model_id"].replace("-7000-", "-4000-")],
                   vault_id=[plan["vault_id"].upper()], version=["v01.2.3", "v1.2.3-rc"],
                   target=["linux-x64-cpu"], context=[0, True, 1.5, 2**32], workspace_bytes=[0, -1, True],
                   created_at=[ISSUED-1], expires_at=[EXPIRES+1, 2**63],
                   history=[True, "false", 0], browser=[True, "false", 0])
    for key in ("approval", "content", "signer", "manifest"):
        invalid[key] = ["f"*63, "A"*64, "g"*64]
    for key, values in invalid.items():
        for value in values:
            yield encode(dict(doc, plan=dict(plan, **{key: value}))), ISSUED, False


HARNESS = r'''
struct Trial: Decodable { let line: Data; let now: Int64; let valid: Bool }
let labels = try Data(contentsOf: URL(fileURLWithPath: CommandLine.arguments[1]))
let trials = try JSONDecoder().decode([Trial].self, from: FileHandle.standardInput.readDataToEndOfFile())
for (index, t) in trials.enumerated() {
  let validated = VaultChatConsent.validate(t.line, now: t.now)
  precondition((validated != nil) == t.valid, "validation trial \(index)")
  guard let c = validated else { continue }
  guard let words = c.labels(labels), let details = c.details(words),
    let envelope = try JSONSerialization.jsonObject(with: t.line) as? [String:Any],
    let plan = envelope["plan"] as? [String:Any] else { exit(2) }
  for (key, value) in plan where !["browser", "history", "approval"].contains(key) {
    precondition(details.contains("\(value)"), key)
  }
  let nonce = String(repeating:"b",count:64)
  let hash = String(repeating:"a",count:64)
  precondition(c.labels(labels + Data([32])) == nil && !details.contains(nonce))
  precondition(c.hash == hash && c.details([:]) == nil)
  for bad in ["", nonce, " " + hash, hash + " ", hash.uppercased()] {
    precondition(c.approval(typed: bad, record: false, now: t.now) == nil)
  }
  precondition(c.approval(typed: hash, record: true, now: t.now) == nil)
  precondition(c.approval(typed: hash, record: false, now: 1800001800) == nil)
  let expected = "{\"challenge\":\"\(nonce)\",\"plan_hash\":\"\(hash)\",\"chat\":true}\n"
  precondition(c.approval(typed: hash, record: false, now: t.now) == Data(expected.utf8))
}
print(trials.count)
'''


def main():
    host = Path("desktop/Host.swift").read_text()
    validator = "import AppKit\nimport CryptoKit\n"
    for name, end in [("DiagnosticConsent", "\n@MainActor"),
                      ("ServingConsent", "\nextension ServingConsent:"),
                      ("VaultChatConsent", "\nextension VaultChatConsent:")]:
        start = host.index("struct " + name + " {")
        validator += host[start:host.index(end, start)] + "\n"
    trials = [dict(line=b64encode(line).decode(), now=now, valid=valid)
              for line, now, valid in cases()]
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp).resolve()
        source = root / "main.swift"
        source.write_text(validator + HARNESS)
        binary = root / "validate"
        subprocess.run(["swiftc", "-module-cache-path", "target/swift-cache",
                        source, "-o", binary], check=True, timeout=120)
        out = subprocess.check_output([binary, LABELS.resolve()], input=encode(trials), timeout=30, cwd=root)
        assert out.strip() == str(len(trials)).encode()
    print(f"Native vault chat consent passed {len(trials)} trials")


if __name__ == "__main__":
    main()
