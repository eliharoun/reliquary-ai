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
    plan["runtime"]["capabilities"][client.replace("-", "_")] = True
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


def pair_fixture(client="codex"):
    doc = fixture(client)
    first = doc["plan"]
    second = deepcopy(first)
    second.update(model="sample-two", content_id="8"*64, plan_hash="c"*64,
                  model_id="0193a000-1111-7000-8000-4444ccdd1234",
                  plan_id="0193a000-1111-7000-8000-5555ccdd1234")
    second["inputs"]["inputs_sha256"] = "9"*64
    second["routing"] = json.loads(encode(first["routing"]).replace(b'"sample"', b'"sample-two"'))
    binding = ["offline-client-pair-v1", [first["plan_hash"], second["plan_hash"]]]
    doc["plan"] = dict(version=1, action="serve.pair-v1", turns=2, targets=[first, second],
                       plan_hash=sha256(encode(binding)).hexdigest())
    return doc


def pair_cases():
    for client in ("codex", "claude-code"):
        doc = pair_fixture(client)
        plan = doc["plan"]
        first, second = plan["targets"]
        wire = encode(doc)
        yield client, wire, ISSUED, True
        yield "valid final second", wire, EXPIRES-1, True
        yield "expired", wire, EXPIRES, False
        yield "rollback", wire, ISSUED-1, False
        yield "single mode", encode(fixture(client)), ISSUED, False
        yield "single typed hash", encode(dict(doc, plan=dict(plan, plan_hash=first["plan_hash"]))), ISSUED, False
        yield "duplicate pair key", wire.replace(b'"turns":2', b'"turns":1,"turns":2'), ISSUED, False
        yield "duplicate nested key", wire.replace(b'"tools":false', b'"tools":true,"tools":false'), ISSUED, False
        yield "escaped key", wire.replace(b'"turns"', br'"t\u0075rns"'), ISSUED, False
        yield "trailing comma", wire.replace(b'}]', b'},]'), ISSUED, False
        yield "oversize", wire.ljust(65536), ISSUED, False
        yield "quoted prompt", encode(dict(doc, prompt='Quoted "text" and \\ backslash. 雪')), ISSUED, True
        yield "prompt limit", encode(dict(doc, prompt="é"*2048)), ISSUED, True
        for prompt in [" ", "é"*2049, "x\ny", "\u202eX"]:
            yield "invalid prompt", encode(dict(doc, prompt=prompt)), ISSUED, False
        for targets in [[], [first], [second, first], [first, first], [first, second, first]]:
            yield "quantity or order", encode(dict(doc, plan=dict(plan, targets=targets))), ISSUED, False
        for obj in [doc, plan, first, second]:
            for key in list(obj):
                old = obj.pop(key)
                yield "missing " + key, encode(doc), ISSUED, False
                obj[key] = old
            obj["extra"] = True
            yield "added field", encode(doc), ISSUED, False
            del obj["extra"]
        other_client = "claude-code" if client == "codex" else "codex"
        other = pair_fixture(other_client)["plan"]["targets"][1]
        for index in (0, 1):
            bad = deepcopy(doc)
            bad["plan"]["targets"][index]["runtime"]["capabilities"] = other["runtime"]["capabilities"]
            yield "wrong client grant on one target", encode(bad), ISSUED, False
        mixed = dict(second, client_image=other["client_image"], routing=other["routing"])
        yield "mixed client", encode(dict(doc, plan=dict(plan, targets=[first, mixed]))), ISSUED, False
        renamed = dict(second, model=first["model"], routing=first["routing"])
        yield "duplicate name", encode(dict(doc, plan=dict(plan, targets=[first, renamed]))), ISSUED, False
        changed = dict(first, created_at=ISSUED-1, expires_at=EXPIRES-1)
        staggered = encode(dict(doc, plan=dict(plan, targets=[changed, second])))
        yield "staggered", staggered, ISSUED, True
        yield "one expired", staggered, EXPIRES-1, False
        for obj, changes in [
            (plan, dict(version=True, turns=2.0, action="serve.text-v1", plan_hash="f"*64)),
            (first, dict(execution=False, tools=True, caller="cli")),
            (second, dict(vault_id=first["plan_id"], model_id=first["model_id"],
                          content_id=first["content_id"], plan_id=first["plan_id"], history=True)),
            (second["inputs"], dict(context=513)),
            (second["runtime"], dict(signer="d"*64, manifest_sha256="d"*64, server_sha256="d"*64,
                                     version="v1.2.3", qualification="unqualified")),
        ]:
            for key, new in changes.items():
                old = obj[key]
                obj[key] = new
                yield "changed " + key, encode(doc), ISSUED, False
                obj[key] = old


def cases():
    yield "pair mode", encode(pair_fixture()), ISSUED, False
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
        caps = plan["runtime"]["capabilities"]
        selected = client.replace("-", "_")
        for invalid in (False, 1):
            caps[selected] = invalid
            yield "wrong grant", encode(d), ISSUED, False
        caps[selected] = True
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
struct Trial: Decodable { let name: String; let line: Data; let now: Int64; let valid: Bool; let pair: Bool }
func check(_ ok: Bool, _ name: String) {
  if !ok { FileHandle.standardError.write(Data(("Failed: " + name + "\n").utf8)); exit(1) }
}
let labels = try Data(contentsOf: URL(fileURLWithPath: CommandLine.arguments[1]))
var count = 0
while let raw = readLine() {
  let test = try JSONDecoder().decode(Trial.self, from: Data(raw.utf8))
  if test.pair {
    let result = ServingPairConsent.validate(test.line, now: test.now)
    check((result != nil) == test.valid, "pair " + test.name)
    count += 1
    guard let c = result else { continue }
    guard let words = c.labels(labels), let details = c.details(words),
          let envelope = try JSONSerialization.jsonObject(with: test.line) as? [String:Any],
          let prompt = envelope["prompt"] as? String, let plan = envelope["plan"] as? [String:Any],
          let hash = plan["plan_hash"] as? String else { exit(2) }
    check(c.labels(labels + Data([32])) == nil, "tampered labels")
    check(words["title"] == words["pair_title"] && words["approve"] == words["pair_approve"], "pair labels")
    let nonce = String(repeating: "b", count: 64)
    check(c.hash == hash && !details.contains(nonce), "pair challenge")
    check(details.contains(prompt) && details.contains("8642") && details.contains("sample-two"), "details")
    for token in ["a", "c"] {
      let single = String(repeating: token, count: 64)
      check(details.contains(single), "missing child hash")
      check(c.approval(typed: single, record: false, now: test.now) == nil, "child hash")
    }
    for bad in ["", " " + hash, hash.uppercased(), nonce] {
      check(c.approval(typed: bad, record: false, now: test.now) == nil, "pair hash")
    }
    check(c.approval(typed: hash, record: true, now: test.now) == nil, "wrong effect")
    check(c.approval(typed: hash, record: false, now: 1800001800) == nil, "expired approval")
    let expected = "{\"challenge\":\"\(nonce)\",\"plan_hash\":\"\(hash)\",\"serve_pair\":true}\n"
    check(c.approval(typed: hash, record: false, now: test.now) == Data(expected.utf8), "pair decision")
    continue
  }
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
    trials = [encode(dict(name=name, line=b64encode(line).decode(), now=now, valid=valid, pair=pair))
              for pair, group in [(False, cases()), (True, pair_cases())]
              for name, line, now, valid in group]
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
