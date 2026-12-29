"""Exercise the native conversion decision and ticket without opening a model or a window."""
from base64 import b64encode
from copy import deepcopy
from hashlib import sha256
import json
from pathlib import Path
import subprocess
import tempfile


ISSUED = 1_800_000_000
LABELS = Path("locales/en/quantize.json").read_bytes()
KEY = bytes(range(32))


def fixture():
    sizing = dict(id="0193a000-1111-7000-8000-1111ccdd1234",
                  drive="0193a000-1111-7000-8000-2222ccdd1234",
                  model="0193a000-1111-7000-8000-3333ccdd1234",
                  content_id="c"*64, release="v1.2.3", target="macos-arm64-metal",
                  signer_sha256=sha256(KEY).hexdigest(), manifest_sha256="d"*64,
                  executable_sha256="e"*64, model_sha256="1"*64, imatrix_sha256="2"*64,
                  private_sha256="3"*64, private_bytes=12345, context=512,
                  target_bytes=1 << 30, temporary_bytes=65536, status="ready")
    plan = dict(sizing=sizing, status="ready", hash="a"*64, original_bytes=2 << 30,
                requantize=False, build="b123", temporary_bytes=(1 << 30) + 81920,
                vault_bytes=4 << 30, shared_volume=True)
    return dict(challenge="b"*64, plan=plan, created_at=ISSUED,
                labels_sha256=sha256(LABELS).hexdigest(), machine=None)


def encode(value):
    return json.dumps(value, separators=(",", ":")).encode()


def cases():
    envelope = fixture()
    wire = encode(envelope)
    yield "valid", wire, ISSUED, True
    yield "almost expired", wire, ISSUED + 299, True
    yield "expired", wire, ISSUED + 300, False
    yield "rollback", wire, ISSUED - 1, False
    yield "max", wire.ljust(65535), ISSUED, True
    yield "oversized", wire.ljust(65536), ISSUED, False
    yield "truncated", wire[:-1], ISSUED, False
    yield "extra", wire + b"{}", ISSUED, False
    yield "newline", wire + b"\n", ISSUED, False
    yield "trailing comma", wire[:-1] + b", }", ISSUED, False
    yield "escaped key", wire.replace(b'"hash"', br'"h\u0061sh"'), ISSUED, False
    yield "duplicate", wire.replace(b'"machine":', b'"machine":null,"machine":'), ISSUED, False
    yield "nested", wire.replace(b'"context":', b'"context":1,"context":'), ISSUED, False
    for path, changes in [
        ("", dict(created_at=2**63-1, challenge="B"*64, labels_sha256="a"*63, machine="/Users/me")),
        ("plan", dict(status="writer_unqualified", hash="A"*64, original_bytes=1 << 30,
                      build="b0123", temporary_bytes=(1 << 30) + 65536,
                      vault_bytes=3 << 30)),
        ("plan.sizing", dict(id="0193a000-1111-4000-8000-1111ccdd1234",
                             drive="0193a000-1111-7000-0000-1111ccdd1234", model="test",
                             content_id="c"*63, release="v01.2.3", target="linux-x64-cpu",
                             signer_sha256="F"*64, manifest_sha256="a"*65,
                             executable_sha256="x"*64, model_sha256="e"*63, imatrix_sha256="",
                             private_sha256="a"*63, private_bytes=(1 << 30) + 1,
                             temporary_bytes=12345, target_bytes=(64 << 20) - 1, status="blocked")),
    ]:
        doc = deepcopy(envelope)
        obj = doc
        for part in path.split(".") if path else ():
            obj = obj[part]
        for key, value in list(obj.items()):
            del obj[key]
            yield f"missing {path}.{key}", encode(doc), ISSUED, False
            bad = [None, 1] if isinstance(value, bool) else (
                [True, float(value), 0, -1, str(value), None] if isinstance(value, int) else [True, ""])
            for replacement in bad:
                obj[key] = replacement
                yield f"type {path}.{key}={replacement}", encode(doc), ISSUED, False
            obj[key] = value
        for key, replacement in changes.items():
            old = obj[key]
            obj[key] = replacement
            yield f"invalid {path}.{key}", encode(doc), ISSUED, False
            obj[key] = old
        obj["unexpected"] = 1
        yield f"extra {path}", encode(doc), ISSUED, False
    for change in [dict(build="b12345678901"), dict(vault_bytes=2**64 - 1),
                   dict(temporary_bytes=2**64 - 1)]:
        doc = deepcopy(envelope)
        doc["plan"].update(change)
        yield str(change), encode(doc), ISSUED, False
    for machine in ["16GB Mac", "RTX 4090 + 64GB", "8 GiB VRAM (3GB free) + 32GB PC"]:
        doc = dict(deepcopy(envelope), machine=machine)
        doc["plan"].update(shared_volume=False, requantize=True)
        yield machine, encode(doc), ISSUED, True


HARNESS = r'''
let labels = try Data(contentsOf: URL(fileURLWithPath: CommandLine.arguments.last ?? ""))
struct Trial: Decodable {
  let name: String, line: Data, now: Int64, valid: Bool
}
var count = 0
while let line = readLine() {
  count += 1
  let trial = try JSONDecoder().decode(Trial.self, from: Data(line.utf8))
  let value = QuantizeConsent.validate(trial.line, now: trial.now)
  precondition((value != nil) == trial.valid, trial.name)
  guard let value else { continue }
  guard let words = value.labels(labels), let details = value.details(words),
    let doc = try JSONSerialization.jsonObject(with: trial.line) as? [String:Any],
    let plan = doc["plan"] as? [String:Any], let s = plan["sizing"] as? [String:Any]
  else { fatalError(trial.name) }
  precondition(value.labels(labels + Data(" ".utf8)) == nil)
  for key in words.keys {
    precondition(value.details(words.filter { $0.key != key }) == nil, key)
  }
  let hash = String(repeating: "a", count: 64), challenge = String(repeating: "b", count: 64)
  precondition(value.hash == hash && !details.contains(challenge))
  for (name, item) in s where name != "status" {
    guard let label = words[name == "temporary_bytes" ? "staged_bytes" : name],
      details.contains("\(label)   \(item)") else { fatalError(name) }
  }
  for key in ["original_bytes", "temporary_bytes", "vault_bytes", "build"] {
    guard let label = words[key], let item = plan[key],
      details.contains("\(label)   \(item)") else { fatalError(key) }
  }
  if let machine = doc["machine"] as? String { precondition(details.contains(machine)) }
  for key in [doc["machine"] is NSNull ? "local" : "machine",
              (plan["shared_volume"] as? Bool) == true ? "shared" : "separate",
              (plan["requantize"] as? Bool) == true ? "requantize" : "first"] {
    precondition(words[key].map { details.contains($0) } == true)
  }
  for bad in ["", hash.uppercased(), " " + hash, hash + "\n", challenge] {
    precondition(value.approval(typed: bad, record: false, now: trial.now) == nil)
  }
  for invalid: Int64 in [1799999999, 1800000300] {
    precondition(value.approval(typed: hash, record: false, now: invalid) == nil)
  }
  precondition(value.approval(typed: hash, record: true, now: trial.now) == nil)
  let expected = "{\"challenge\":\"\(challenge)\",\"plan_hash\":\"\(hash)\",\"convert\":true}\n"
  precondition(value.approval(typed: hash, record: false, now: trial.now) == Data(expected.utf8))
  guard let drive = s["drive"] as? String, let model = s["model"] as? String, let id = s["id"] as? String
  else { fatalError() }
  let request = ["op":"convertreview", "drive":drive, "model":model, "version":"v1.2.3",
                 "target":"macos-arm64-metal", "context":"512",
                 "key":"ed25519:" + Data(0...31).base64EncodedString(),
                 "manifest":String(repeating:"d", count:64),
                 "model_sha256":String(repeating:"1", count:64),
                 "imatrix_sha256":String(repeating:"2", count:64)]
  let ticket = ["op":"convertapprove", "id":id, "drive":drive, "model":model]
  precondition(QuantizeConsent.ticket(plan, request:request) == ticket)
  precondition(SizingConsent.ready(s, request:request) == nil)
  for (key,bad) in ["drive":model,"model":drive,"context":"513","op":"sizereview",
                    "manifest":hash,"key":hash,"version":"v1.2.4","hash":hash,
                    "model_sha256":hash,"imatrix_sha256":hash,"target":"linux-x64-cpu",
                    "folder":"/private","confirmation":hash,"id":id] {
    var altered = request
    altered[key] = bad
    precondition(QuantizeConsent.ticket(plan, request:altered) == nil, key)
  }
}
print(count)
'''


def main():
    host = Path("desktop/Host.swift").read_text()
    start = host.index("struct SizingConsent {")
    sizing = host[start:host.index("\n@MainActor", start)]
    start = host.index("struct QuantizeConsent {")
    validator = host[start:host.index("\nextension DiagnosticConsent:", start)]
    trials = [encode(dict(name=name, line=b64encode(line).decode(), now=now, valid=valid))
              for name, line, now, valid in cases()]
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp).resolve()
        source = root / "main.swift"
        source.write_text("import Foundation\nimport CryptoKit\n" + sizing + validator + HARNESS)
        binary = root / "test-quantize"
        subprocess.run(["swiftc", "-module-cache-path", "target/swift-cache",
                        source, "-o", binary], check=True, timeout=120)
        result = subprocess.check_output([binary, Path("locales/en/quantize.json").resolve()],
                                         input=b"\n".join(trials), cwd=root, timeout=30)
        assert result.strip() == str(len(trials)).encode()
    print(f"Native conversion validation passed {len(trials)} synthetic trials")


if __name__ == "__main__":
    main()
