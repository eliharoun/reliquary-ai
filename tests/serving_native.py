"""Use the real CLI routing previews in disposable Mac consent trials."""
from base64 import b64encode
from copy import deepcopy
from functools import cache
from hashlib import sha256
import json
from pathlib import Path
import subprocess
import tempfile

from diagnostic_native import ISSUED, EXPIRES, fixture as diagnostic
from fit import shard


def encode(obj):
    return json.dumps(obj, separators=(",", ":"), ensure_ascii=False).encode()


@cache
def route(client):
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp).resolve()
        sample = root / "sample"
        sample.mkdir()
        for i in range(2):
            (sample / f"model-0000{i+1}-of-00002.gguf").write_bytes(shard(i))

        def cli(*args):
            response = subprocess.run(["target/debug/rlq", "--json", "--vault", root / "vault", *args],
                                      env=dict(RELIQUARY_HOME=str(root / "local"), RELIQUARY_OFFLINE="1"),
                                      check=True, capture_output=True, timeout=30)
            return json.loads(response.stdout)["data"]

        cli("vault", "create", "--yes")
        cli("add", sample, "--yes")
        return cli("serve", "sample", "--for", client, "--context", "512",
                   "--port", "8642", "--dry-run")["routing"]


def fixture(client="codex"):
    doc = diagnostic()
    doc["labels_sha256"] = sha256(Path("locales/en/serving.json").read_bytes()).hexdigest()
    doc["prompt"] = "One local question?"
    plan = doc["plan"]
    for key in ("effect", "isolation", "network", "offline", "state_budget_bytes", "max_tokens"):
        del plan[key]
    if client == "codex":
        pin = dict(version="0.138.0", identifier="codex", team="2DC432GLL2", bytes=205539536,
                   sha256="708f8e554c28bc4bb4a01270cbaea99a5f683e02ebcb0b77511880d3d3a15c5a")
    else:
        pin = dict(version="2.1.358", identifier="com.anthropic.claude-code",
                   team="Q6L2SF6YDW", bytes=339743312,
                   sha256="82c0947e258f28cc8531d6d37fb367f06f2731c9bc06368a54038250c34b8d89")
    plan.update(action="serve.text-v1", model="sample", address="127.0.0.1", port=8642, turns=1,
                timeout_seconds=120, loopback_only=True, tools=False, record_measurement=False,
                workspace_budget_bytes=339808848, client_image=pin, routing=deepcopy(route(client)))
    return doc


def cases():
    for client in ("codex", "claude-code"):
        d = fixture(client)
        wire = encode(d)
        yield client, wire, ISSUED, True
        yield "last second", wire, EXPIRES-1, True
        yield "expired", wire, EXPIRES, False
        yield "rollback", wire, ISSUED-1, False
        yield "duplicate", wire.replace(b'"port":8642', b'"port":0,"port":8642'), ISSUED, False
        yield "trailing comma", wire[:-1]+b",}", ISSUED, False
        yield "oversize", wire.ljust(65536), ISSUED, False
        yield "escaped key", wire.replace(b'"port"', br'"p\u006frt"'), ISSUED, False
        for prompt in ['Quoted "text" and \\ backslash. 雪', "é"*2048]:
            yield "unicode", encode(dict(d, prompt=prompt)), ISSUED, True
        for prompt in ["", " ", "é"*2049, "a\u202eb", "a\nb", "a\x00b", "a\u2028b"]:
            yield "prompt", encode(dict(d, prompt=prompt)), ISSUED, False
        plan = d["plan"]
        routing = plan["routing"]
        for group in (d, plan, plan["runtime"], plan["inputs"], plan["client_image"], routing,
                      routing["child_environment"]):
            for key, value in list(group.items()):
                del group[key]
                yield "missing " + key, encode(d), ISSUED, False
                if isinstance(value, bool):
                    for bad in (int(value), not value):
                        group[key] = bad
                        yield "flag " + key, encode(d), ISSUED, False
                elif isinstance(value, int):
                    group[key] = float(value)
                    yield "float " + key, encode(d), ISSUED, False
                group[key] = value
            group["extra"] = True
            yield "extra", encode(d), ISSUED, False
            del group["extra"]
        for group, changes in [
            (plan, dict(port=1234, address="0.0.0.0", turns=2, timeout_seconds=600,
                        action="diagnostic.chat-v1", caller="cli", model="other")),
            (plan["runtime"], dict(qualification="unqualified")),
            (plan["client_image"], dict(team="1234567890", sha256="9"*64)),
            (routing, dict(credential_variable="OTHER", arguments=routing["arguments"]+["--help"],
                           child_environment={"ANTHROPIC_BASE_URL": "https://example.invalid"})),
        ]:
            for key, bad in changes.items():
                old = group[key]
                group[key] = bad
                yield "changed " + key, encode(d), ISSUED, False
                group[key] = old


HARNESS = r'''
struct Trial: Decodable { let name: String; let line: Data; let now: Int64; let valid: Bool }
func check(_ ok: Bool, _ name: String) {
  if !ok { FileHandle.standardError.write(Data(("Failed: " + name + "\n").utf8)); exit(1) }
}
let labels = try Data(contentsOf: URL(fileURLWithPath: CommandLine.arguments[1]))
var count = 0
while let raw = readLine() {
  let test = try JSONDecoder().decode(Trial.self, from: Data(raw.utf8))
  let result = ServingConsent.validate(test.line, now: test.now)
  check((result != nil) == test.valid, test.name)
  count += 1
  guard let c = result else { continue }
  guard let words = c.labels(labels), let details = c.details(words),
        let envelope = try JSONSerialization.jsonObject(with: test.line) as? [String:Any],
        let prompt = envelope["prompt"] as? String else { exit(2) }
  check(c.labels(labels + Data([32])) == nil, "tampered labels")
  check(details.contains(prompt) && details.contains("8642") && details.contains("sample"), "details")
  let nonce = String(repeating: "b", count: 64)
  let hash = String(repeating: "a", count: 64)
  check(!details.contains(nonce) && c.hash == hash, "challenge")
  for bad in ["", " " + hash, hash.uppercased(), nonce] {
    check(c.approval(typed: bad, record: false, now: test.now) == nil, "hash")
  }
  check(c.approval(typed: hash, record: true, now: test.now) == nil, "wrong effect")
  check(c.approval(typed: hash, record: false, now: 1800001800) == nil, "expired")
  let expected = "{\"challenge\":\"\(nonce)\",\"plan_hash\":\"\(hash)\",\"serve\":true}\n"
  check(c.approval(typed: hash, record: false, now: test.now) == Data(expected.utf8), "decision")
}
print(count)
'''


def main():
    host = Path("desktop/Host.swift").read_text()
    start = host.index("struct DiagnosticConsent {")
    validator = host[start:host.index("\n@MainActor", start)]
    start = host.index("struct ServingConsent {")
    validator += host[start:host.index("\nextension ServingConsent:", start)]
    trials = [encode(dict(name=name, line=b64encode(line).decode(), now=now, valid=valid))
              for name, line, now, valid in cases()]
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp).resolve()
        source = root / "main.swift"
        source.write_text("import AppKit\nimport CryptoKit\n" + validator + HARNESS)
        binary = root / "validate"
        subprocess.run(["swiftc", "-module-cache-path", "target/swift-cache",
                        source, "-o", binary], check=True, timeout=120)
        out = subprocess.check_output([binary, Path("locales/en/serving.json").resolve()],
                                      input=b"\n".join(trials), timeout=30, cwd=root)
        assert out.strip() == str(len(trials)).encode()
    print(f"Native serving validation passed {len(trials)} trials")


if __name__ == "__main__":
    main()
