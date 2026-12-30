"""Exercise the Mac consent parser and decision without opening a window or a vault."""
from base64 import b64encode
from copy import deepcopy
from hashlib import sha256
import json
from pathlib import Path
import subprocess
import tempfile


ISSUED = 1_800_000_000
EXPIRES = ISSUED + 1800
LABELS = Path("locales/en/diagnostic.json").read_bytes()


def fixture():
    runtime = dict(
        capabilities=dict(chat=False, comparison=False, codex=False, claude_code=False),
        qualification="matched", version="v1.10.0", commit="e" * 40,
        target="macos-arm64-metal", minimum_os="14.0", signer="1" * 64,
        manifest_sha256="2" * 64, source_manifest_sha256="3" * 64, server_sha256="4" * 64,
        pinned=True, cache_verified=True, cache_copy_bytes=0, cache_peak_bytes=0,
        cache_space_sufficient=True, library_count=3, required_library_count=2,
        code_bytes=32768, session_peak_bytes=65536, local_space_sufficient=True,
        generated_text=False, loader_verified=False, launch_authorized=False,
    )
    inputs = dict(context=512, weight_files=2, weight_bytes=65537,
                  inputs_sha256="5" * 64, template_sha256="6" * 64)
    plan = dict(
        version=1, action="diagnostic.chat-v1", caller="desktop", effect="costly",
        plan_id="0193a000-1111-7000-8000-1111ccdd1234", plan_hash="a" * 64,
        vault_id="0193a000-1111-7000-8000-2222ccdd1234",
        model_id="0193a000-1111-7000-8000-3333ccdd1234", content_id="7" * 64,
        isolation="mac_sandbox", created_at=ISSUED, expires_at=EXPIRES,
        offline=True, execution=True, network=False, history=False, record_measurement=True,
        reserve_bytes=2**31, state_budget_bytes=1048576 + 20480,
        profile_budget_bytes=69632, workspace_budget_bytes=16384, max_tokens=64,
        runtime=runtime, inputs=inputs,
    )
    return dict(challenge="b" * 64, labels_sha256=sha256(LABELS).hexdigest(), plan=plan)


def encode(value):
    return json.dumps(value, separators=(",", ":")).encode()


def cases():
    original = fixture()
    wire = encode(original)
    yield "valid", wire, ISSUED, True
    yield "last second", wire, EXPIRES - 1, True
    yield "clock rollback", wire, ISSUED - 1, False
    yield "expired", wire, EXPIRES, False
    yield "limit", wire.ljust(65535), ISSUED, True
    yield "oversized", wire.ljust(65536), ISSUED, False
    yield "truncated", wire[:-1], ISSUED, False
    yield "trailing object", wire + b"{}", ISSUED, False
    yield "trailing comma", wire[:-1] + b", }", ISSUED, False
    yield "escaped key", wire.replace(b'"caller"', br'"call\u0065r"'), ISSUED, False
    yield "duplicate", wire.replace(b'"history":false', b'"history":true,"history":false'), ISSUED, False
    yield "duplicate nested", wire.replace(b'"pinned":true', b'"pinned":true,"pinned":true'), ISSUED, False

    for bad in (None, {"comparison": 0}, {"extra": True}, {"chat": "yes"}):
        doc = deepcopy(original)
        caps = doc["plan"]["runtime"]["capabilities"]
        if bad is None:
            del caps["codex"]
        else:
            caps.update(bad)
        yield "invalid capabilities", encode(doc), ISSUED, False
    yield "duplicate grant", wire.replace(b'"chat":false', b'"chat":true,"chat":false'), ISSUED, False

    invalid = {
        "": dict(challenge="A" * 64, labels_sha256="0" * 63),
        "plan": dict(version=2, caller="cli", action="run", effect="change", isolation="namespace",
                     max_tokens=65, reserve_bytes=0, state_budget_bytes=1048576, profile_budget_bytes=65536,
                     workspace_budget_bytes=0, plan_id="bad", vault_id="0193a000-1111-4000-8000-2222ccdd1234",
                     model_id="0193a000-1111-7000-0000-3333ccdd1234", plan_hash="F" * 64,
                     content_id="7" * 63, created_at=ISSUED - 1, expires_at=EXPIRES + 1),
        "plan.inputs": dict(context=2**32, weight_files=0, weight_bytes=1,
                            inputs_sha256="z" * 64, template_sha256="6" * 65),
        "plan.runtime": dict(qualification="unqualified", target="macos-x64-metal",
                             version="v01.10.0", minimum_os="latest", commit="E" * 40,
                             library_count=1, required_library_count=4, code_bytes=0,
                             session_peak_bytes=32767, cache_copy_bytes=1, cache_peak_bytes=1,
                             signer="x" * 64, manifest_sha256="bad", source_manifest_sha256="bad",
                             server_sha256="bad"),
    }
    for path, changes in invalid.items():
        doc = deepcopy(original)
        obj = doc
        for part in path.split(".") if path else ():
            obj = obj[part]
        for key, value in list(obj.items()):
            del obj[key]
            yield f"missing {path}.{key}", encode(doc), ISSUED, False
            if isinstance(value, bool):
                for replacement in (not value, int(value)):
                    obj[key] = replacement
                    yield f"{path}.{key}={replacement}", encode(doc), ISSUED, False
            elif isinstance(value, int):
                obj[key] = float(value)
                yield f"float {path}.{key}", encode(doc), ISSUED, False
            obj[key] = value
        for key, value in changes.items():
            old = obj[key]
            obj[key] = value
            yield f"invalid {path}.{key}", encode(doc), ISSUED, False
            obj[key] = old
        obj["extra"] = "unknown"
        yield f"extra {path}", encode(doc), ISSUED, False

    history = deepcopy(original)
    runtime = history["plan"]["runtime"]
    runtime["generated_text"] = True
    old = dict(date="2026-12-20T12:30:00Z", visible_tokens=14, measured_millitokens_per_second=1200)
    runtime["previous_generation"] = old
    yield "history", encode(history), ISSUED, True
    old["chat_passed"] = False
    yield "history with outcome", encode(history), ISSUED, True
    for key, value in [("chat_passed", 1), ("visible_tokens", 0), ("date", "not a date"),
                       ("measured_millitokens_per_second", -1)]:
        bad = deepcopy(history)
        bad["plan"]["runtime"]["previous_generation"][key] = value
        yield f"history {key}", encode(bad), ISSUED, False
    runtime["generated_text"] = False
    yield "conflicting history", encode(history), ISSUED, False


HARNESS = r'''
struct Trial: Decodable {
  let name: String
  let line: Data
  let now: Int64
  let valid: Bool
}
func require(_ condition: Bool, _ name: String) {
  if !condition {
    FileHandle.standardError.write(Data(("Failed: " + name + "\n").utf8))
    exit(1)
  }
}
let labels = try Data(contentsOf: URL(fileURLWithPath: CommandLine.arguments[1]))
let decoder = JSONDecoder()
var count = 0
while let raw = readLine() {
  let test = try decoder.decode(Trial.self, from: Data(raw.utf8))
  let result = DiagnosticConsent.validate(test.line, now: test.now)
  require((result != nil) == test.valid, test.name)
  count += 1
  guard let consent = result else { continue }
  guard let words = consent.labels(labels), let details = consent.details(words),
        let previous = words["previous"] else { require(false, "labels"); break }
  require(consent.labels(labels + Data([32])) == nil, "modified label bytes")
  require(consent.details(words.filter { $0.key != "signer" }) == nil, "missing field label")
  require(details.contains(previous) == test.name.hasPrefix("history"), "historical notice")
  for key in ["effects", "vault_id", "model_id", "content_id", "plan_id", "created_at", "expires_at",
              "context", "weight_files", "weight_bytes", "inputs_sha256", "template_sha256", "version",
              "target", "minimum_os", "commit", "signer", "manifest_sha256", "source_manifest_sha256",
              "server_sha256", "library_count", "required_library_count", "code_bytes", "session_peak_bytes",
              "state_budget_bytes", "profile_budget_bytes", "workspace_budget_bytes", "reserve_bytes"] {
    require(words[key].map { !$0.isEmpty && details.contains($0) } == true, "display \(key)")
  }
  let hash = String(repeating: "a", count: 64)
  let challenge = String(repeating: "b", count: 64)
  require(consent.hash == hash && !details.contains(challenge), "private challenge")
  for bad in ["", hash.uppercased(), " " + hash, hash + "\n", challenge] {
    require(consent.approval(typed: bad, record: true, now: test.now) == nil, "typed hash")
  }
  require(consent.approval(typed: hash, record: false, now: test.now) == nil, "recording declined")
  for invalid in [Int64(1799999999), 1800001800] {
    require(consent.approval(typed: hash, record: true, now: invalid) == nil, "consent time")
  }
  let expected = "{\"challenge\":\"\(challenge)\",\"plan_hash\":\"\(hash)\",\"record\":true}\n"
  require(consent.approval(typed: hash, record: true, now: test.now) == Data(expected.utf8), "approval")
}
print(count)
'''


def main():
    host = Path("desktop/Host.swift").read_text()
    start = host.index("struct DiagnosticConsent {")
    end = host.index("\n@MainActor", start)
    validator = host[start:end]
    assert "NSApplication" not in validator and "NSAlert" not in validator
    trials = [encode(dict(name=name, line=b64encode(line).decode(), now=now, valid=valid))
              for name, line, now, valid in cases()]
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp).resolve()
        source = root / "main.swift"
        source.write_text("import AppKit\nimport CryptoKit\n" + validator + HARNESS)
        binary = root / "test-consent"
        subprocess.run(["swiftc", "-module-cache-path", "target/swift-cache",
                        source, "-o", binary], check=True, timeout=120)
        result = subprocess.run([binary, Path("locales/en/diagnostic.json").resolve()],
                                input=b"\n".join(trials), stdout=subprocess.PIPE,
                                cwd=root, check=True, timeout=30)
        assert result.stdout.strip() == str(len(trials)).encode()
    print(f"Native diagnostic validation passed {len(trials)} synthetic trials")


if __name__ == "__main__":
    main()
