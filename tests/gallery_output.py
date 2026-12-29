"""Read-only worker and renderer checks for disposable shrink candidates."""
from contextlib import contextmanager
import json
import subprocess


def fixture_key():
    from base64 import urlsafe_b64decode, b64encode
    private = subprocess.check_output(["node", "-e", """
        const {privateKey} = require("node:crypto").generateKeyPairSync("ed25519")
        process.stdout.write(JSON.stringify(privateKey.export({format:"jwk"})))
    """], timeout=15)

    def sign(raw):
        return subprocess.check_output(["node", "-e", """
            const {createPrivateKey, sign} = require("node:crypto")
            const bytes = require("node:fs").readFileSync(0)
            const separator = bytes.indexOf(10)
            const key = bytes.subarray(0, separator).toString()
            const record = bytes.subarray(separator + 1)
            const signer = createPrivateKey({key:JSON.parse(key), format:"jwk"})
            process.stdout.write(sign(null, record, signer))
        """], input=private + b"\n" + raw, timeout=15)

    jwk = json.loads(private)
    public = b64encode(urlsafe_b64decode(jwk["x"] + "=")).decode()
    return urlsafe_b64decode(jwk["d"] + "="), sign, "ed25519:" + public


@contextmanager
def gallery(root, request):
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root / "state"), RELIQUARY_OFFLINE="1")

    def snapshot():
        return {p: (s.st_ino, s.st_size, s.st_mtime_ns, s.st_mode)
                for p in root.rglob("*") for s in [p.lstat()]}

    with subprocess.Popen(["target/debug/examples/gallery"], env=env, text=True,
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as worker:
        def call(fields, error=None):
            before = snapshot()
            print(json.dumps(fields), file=worker.stdin, flush=True)
            line = worker.stdout.readline()
            assert snapshot() == before
            if fields["op"] != "list":
                assert str(root) not in line
            reply = json.loads(line)
            assert reply.get("error") == error, (fields["op"], reply.get("error"), error)
            if error:
                assert "result" not in reply
                return None
            return reply["result"]

        def send(error=None, *, omit=None, **changes):
            fields = dict(request, **changes)
            if omit:
                del fields[omit]
            return call(fields, error)

        send("NOT_FOUND")
        listing = call(dict(op="list", drive=request["drive"]))
        assert listing["offline"]
        assert listing.get("collection", {}).get("id") == request["drive"], listing.get("issue")
        for name in request.keys() - {"on", "context", "op"}:
            send("INVALID_INPUT", omit=name)
        for bad in (dict(drive="drive"), dict(model="parent"), dict(on=None), dict(on=123),
                    dict(context=True), dict(context="512"), dict(context=None),
                    dict(context=0), dict(context=4097), dict(output="x"), dict(execution=True),
                    dict(tool="quantizer"), dict(key="bad")):
            send("INVALID_INPUT", **bad)
        send("PLAN_CHANGED", drive=request["model"])
        yield send, call
        call(dict(op="approve", hash="0"*64), "PLAN_USED")
        worker.stdin.close()
        assert worker.wait(timeout=10) == 0


def matches(actual, cli, request, child=None):
    def stable(check):
        # Both processes take their own current capacity observation.
        assert check["budget_bytes"] == max(0, check["free_bytes"] - (2 << 30))
        assert check["candidate"]["peak_with_reserve_bytes"] <= check["free_bytes"]
        assert not check["execution"] and not check["candidate"]["measured"]
        assert not check["candidate"]["estimate"]["qualified"] and not check["quantizer_verified"]
        return {k: v for k, v in check.items() if k not in ("free_bytes", "budget_bytes")}

    assert stable(actual) == stable(cli)
    fields = dict(model=request["model"], content=cli["parent_content_id"],
                  on=request["on"], context=request["context"])
    if child is not None:
        fields.update(child=child["id"], childContent=child["content_id"], childBytes=child["total_bytes"])
    subprocess.run(["node", "--input-type=module", "-e", """
        import {shrinkOutputMatches} from './desktop/readiness.mjs'
        import {readFileSync} from 'node:fs'
        import {strictEqual} from 'node:assert'
        const [check, fields] = JSON.parse(readFileSync(0))
        strictEqual(shrinkOutputMatches(check, fields), true)
        strictEqual(shrinkOutputMatches(check, {...fields, content:'0'.repeat(64)}), false)
        strictEqual(shrinkOutputMatches({...check, execution:true}, fields), false)
        if (fields.child) {
          strictEqual(shrinkOutputMatches(check, {...fields, child:fields.model}), false)
          strictEqual(shrinkOutputMatches(check, {...fields, childContent:'0'.repeat(64)}), false)
        }
    """], input=json.dumps([actual, fields]), text=True, check=True, timeout=15)
