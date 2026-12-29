"""Check native sizing approval against synthetic records without invoking a quantizer."""

from base64 import b64encode
from hashlib import sha256
import json
from pathlib import Path
import subprocess
import tempfile


def cases():
    key = bytes(range(32))
    req = dict(op="sizereview", drive="0193a000-1111-7000-8000-1111ccdd1234",
               model="0193a000-1111-7000-8000-2222ccdd1234", version="v1.2.3",
               target="macos-arm64-metal", key="ed25519:" + b64encode(key).decode(),
               manifest="d"*64, model_sha256="A"*64, imatrix_sha256="B"*64)
    row = dict(id="0193a000-1111-7000-8000-3333ccdd1234", drive=req["drive"],
               model=req["model"], release=req["version"], target=req["target"],
               content_id="c"*64, signer_sha256=sha256(key).hexdigest(),
               manifest_sha256=req["manifest"], executable_sha256="e"*64,
               model_sha256="a"*64, imatrix_sha256="b"*64, private_sha256="f"*64,
               private_bytes=12345, context=512, target_bytes=2097152,
               temporary_bytes=65536, status="ready")
    yield req, row, True
    yield dict(req, on="RTX 4090 + 64GB", context="512"), row, True
    yield dict(req, model_sha256="a"*64, imatrix_sha256="b"*64), row, True
    for name in req:
        yield {k:v for k,v in req.items() if k != name}, row, False
    for field, value in [
        ("op","sizeapprove"), ("drive",req["model"]), ("model",req["drive"]),
        ("manifest","D"*64), ("manifest","1"*64), ("model_sha256","b"*64),
        ("imatrix_sha256","b"*63), ("version","v01.2.3"), ("version","v1.2.4"),
        ("target","linux-x64-cpu"), ("key",req["key"]+"="),
        ("key","ed25519:"+b64encode(bytes(32)).decode()), ("context","0512"),
        ("context","513"), ("on","\n"), ("folder","/test"), ("file","/test"),
        ("confirmation",row["id"]), ("id",row["id"]),
    ]:
        yield {**req, field:value}, row, False
    yield dict(req, target="linux-x64-cpu"), dict(row, target="linux-x64-cpu"), False
    for name,value in row.items():
        yield req, {k:v for k,v in row.items() if k != name}, False
        for bad in ([True, float(value), 0, -1, str(value), None] if isinstance(value, int) else ["", None, True]):
            yield req, {**row, name:bad}, False
    for field, value in [
        ("id",row["id"].replace("-7000-", "-4000-")), ("drive",row["model"]),
        ("model",row["drive"]), ("content_id","C"*64), ("release","v1.2.4"),
        ("manifest_sha256","e"*64), ("executable_sha256","1"*63), ("signer_sha256","e"*64),
        ("model_sha256",row["imatrix_sha256"]), ("imatrix_sha256",row["private_sha256"]),
        ("private_sha256","F"*64), ("private_bytes",2**30+1),
        ("temporary_bytes",12344), ("temporary_bytes",2**64-1),
        ("status","unqualified"), ("folder","/private"),
    ]:
        yield req, {**row, field:value}, False


HARNESS = r'''
let words = try JSONDecoder().decode([String:String].self,
    from: Data(contentsOf: URL(fileURLWithPath: CommandLine.arguments.last ?? "")))
var count = 0
while let line = readLine() {
  count += 1
  guard let test = try JSONSerialization.jsonObject(with: Data(line.utf8)) as? [String:Any],
    let request = test["request"] as? [String:String], let row = test["row"] as? [String:Any],
    let valid = test["valid"] as? Bool else { fatalError("Bad test case") }
  let consent = SizingConsent.ready(row, request: request)
  precondition((consent != nil) == valid, "Case \(count)")
  guard let consent else { continue }
  guard let details = consent.details(words), let drive = request["drive"],
    let model = request["model"] else { fatalError("Missing labels or IDs") }
  for (key,value) in row where key != "status" && key != "id" {
    guard let label = words[key], details.contains("\(label)   \(value)") else { fatalError(key) }
  }
  for key in words.keys {
    precondition(consent.details(words.filter { $0.key != key }) == nil)
  }
  let id = consent.id
  let approval = ["op":"sizeapprove", "id":id, "drive":drive, "model":model]
  precondition(consent.matches(approval))
  for (key,value) in ["id":model, "model":drive, "drive":model, "op":"approve",
                      "confirmation":id, "folder":"/test"] {
    var bad = approval
    bad[key] = value
    precondition(!consent.matches(bad))
  }
  for text in ["",id.uppercased(),drive,model," "+id,id+"\n",String(id.dropLast())] {
    precondition(consent.approval(typed:text) == nil)
  }
  precondition(consent.approval(typed:id) == id)
}
print(count)
'''


def main():
    host = Path("desktop/Host.swift").read_text()
    start = host.index("struct SizingConsent {")
    validator = host[start:host.index("\n@MainActor", start)]
    trials = [json.dumps(dict(request=req, row=row, valid=valid)) for req,row,valid in cases()]
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp).resolve()
        source = root / "main.swift"
        source.write_text("import Foundation\nimport CryptoKit\n" + validator + HARNESS)
        binary = root / "test-sizing"
        subprocess.run(["swiftc", "-module-cache-path", "target/swift-cache", source, "-o", binary],
                       check=True, timeout=120)
        output = subprocess.check_output([binary, Path("locales/en/sizing.json").resolve()],
                                         input="\n".join(trials), text=True, cwd=root, timeout=30)
        assert output.strip() == str(len(trials))
    print(f"Native sizing approval validation passed {len(trials)} synthetic trials")


if __name__ == "__main__":
    main()
