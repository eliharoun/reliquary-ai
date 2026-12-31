"""Signed Mach-O and ELF fixtures for selection only. Never execute the programs."""
from base64 import b64encode, b64decode
from engine_add import FIX
from runtime_inventory import sha, OTHER
import io
import json
import os
from pathlib import Path
import shutil
import stat
import subprocess
import sys
import tarfile
from uuid import UUID


def sizing_reviews(root, vault, public, proof, parent_id, folder, sanitized, candidate, gallery, plain):
    # Exercise the shipping policy, before the engine tests enable synthetic pins.
    drive = json.loads((vault/".reliquary/vault.json").read_bytes())["vault_id"]
    original = (root/"parent/model.gguf").read_bytes()
    matrix = (folder/"imatrix.gguf").read_bytes()
    model_hash, matrix_hash = sha(original), sha(matrix)
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root/"state"))
    forbidden = (str(root), public, "secret-corpus", "cache_key", "imatrix.gguf")
    source = ["shrink", parent_id, "--on", "4GB", "--context", "512"]
    options = ["--size-with-matrix", folder, "--quantizer", proof["release"], "--target",
               proof["target"], "--verify-key", public, "--model-sha256", model_hash,
               "--imatrix-sha256", matrix_hash, "--manifest-sha256", proof["manifest_sha256"]]

    def cli(*args, code=0, action="shrink.sizing"):
        p = subprocess.run(["target/debug/reliquary", "--json", "--vault", vault, *source, *args],
                           stdin=subprocess.DEVNULL, capture_output=True, text=True, env=env, timeout=60)
        assert p.returncode == code, (p.returncode, code)
        reply = json.loads(p.stdout)
        assert reply["action"] == action and reply["ok"] == (code == 0)
        # The invalid-input hint names the required file, never its location.
        output = p.stdout.replace("containing only imatrix.gguf.", "") if code == 2 else p.stdout
        if code == 2 and action == "shrink":
            output = output.replace("containing only a matching imatrix.gguf.", "")
        assert all(s not in output+p.stderr for s in forbidden)
        if code:
            assert "data" not in reply
            return reply["error"]["code"]
        return reply["data"]

    static = cli("--offline", "--dry-run", "--check-imatrix", folder, action="shrink")
    budget = static["target"]
    # Static comparison has no verified calibration binding. The same tensor
    # layout is accepted without the additional calibration metadata.
    for name, code in (("ordinary", 0), ("calibrated", 2)):
        result = cli("--offline", "--dry-run", "--check-output", root/name, action="shrink", code=code)
        if code:
            assert result == "UNSUPPORTED"
        else:
            assert result["output_bytes"] < len(candidate) <= budget["weight_ceiling_bytes"]
    plan = cli("--offline", "--dry-run", *options)
    assert UUID(plan["id"]).version == 7
    assert plan["status"] == "unqualified"
    assert (plan["drive"], plan["model"], plan["content_id"]) == (drive, parent_id, static["parent_content_id"])
    assert plan["context"] == 512 and plan["target_bytes"] == budget["weight_ceiling_bytes"]
    assert budget["minimum_layout_bytes"] <= plan["target_bytes"] < len(original)
    for field in ("release", "target", "manifest_sha256", "executable_sha256"):
        assert plan[field] == proof[field]
    assert plan["signer_sha256"] == sha(b64decode(public.split(":")[1]))
    assert (plan["model_sha256"], plan["imatrix_sha256"]) == (model_hash, matrix_hash)
    assert (plan["private_sha256"], plan["private_bytes"]) == (sha(sanitized), len(sanitized))
    unit = os.statvfs(root/"state").f_frsize
    assert plan["temporary_bytes"] == proof["session_peak_bytes"] + unit * (1 + (len(sanitized)+unit-1)//unit)
    convert = ["--convert-with-matrix", *options[1:]]
    conversion = cli("--offline", "--dry-run", *convert, action="shrink.convert")
    assert conversion["status"] == "unqualified" and not conversion["hash"]
    assert conversion["original_bytes"] == len(original) and not conversion["requantize"]
    sizing = conversion["sizing"]
    assert sizing["id"] != plan["id"] and dict(sizing,id=plan["id"]) == plan
    shown = b" ".join(plain(*source, "--dry-run", *convert).split())
    assert b"Offline conversion review." in shown and b"No launch is authorized." in shown
    assert all(s.encode() not in shown for s in forbidden)
    assert cli("--offline", *convert, code=10, action="shrink.convert") == "SOURCE_RESTRICTED"
    # --apply-plan is a top-level option. The parser rejects it after shrink.
    assert cli("--offline","--apply-plan","-", *convert, code=2, action="cli") == "INVALID_INPUT"
    for bad in (["--dry-run"], ["--offline","--yes"]):
        assert cli(*bad, *convert, code=2, action="shrink.convert") == "INVALID_INPUT"
    for digest in (model_hash, matrix_hash, proof["manifest_sha256"]):
        changed = ["0"*64 if item == digest else item for item in convert]
        assert cli("--offline", "--dry-run", *changed, code=4, action="shrink.convert") == "PLAN_CHANGED"
    for executable in ("target/debug/reliquary","target/debug/examples/gallery"):
        denied = subprocess.run([executable,"--quantize-worker"],input=b"{}",env=env,
                                capture_output=True, timeout=10)
        assert denied.returncode != 0 and not denied.stdout and not denied.stderr
    shown = b" ".join(plain(*source, "--dry-run", *options).split())
    assert b"Offline sizing review." in shown and b"No launch is authorized." in shown
    assert all(s.encode() not in shown for s in forbidden)
    for name in ("model_sha256", "imatrix_sha256", "manifest_sha256", "private_sha256", "executable_sha256"):
        assert plan[name].encode() in shown
    assert cli("--dry-run", *options, code=2) == "INVALID_INPUT"
    assert cli("--offline", "--yes", *options, code=2) == "INVALID_INPUT"
    assert cli("--offline", *options, code=10) == "SOURCE_RESTRICTED"
    for digest in (model_hash, matrix_hash, proof["manifest_sha256"]):
        changed = ["0"*64 if item == digest else item for item in options]
        assert cli("--offline", "--dry-run", *changed, code=4) == "PLAN_CHANGED"
    if not gallery:
        return
    request = dict(op="sizereview", drive=drive, model=parent_id, folder=str(folder),
                   on="4GB", context=512, version=proof["release"], target=proof["target"],
                   key=public, manifest=proof["manifest_sha256"], model_sha256=model_hash,
                   imatrix_sha256=matrix_hash)
    with subprocess.Popen(["target/debug/examples/gallery"], text=True, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                          env=dict(env, RELIQUARY_OFFLINE="1")) as worker:
        def send(fields, error=None):
            print(json.dumps(fields), file=worker.stdin, flush=True)
            line = worker.stdout.readline()
            if fields["op"] != "list":
                assert all(s not in line for s in forbidden)
            reply = json.loads(line)
            if error:
                assert reply == {"error": error}, (fields["op"], reply.get("error"), error)
                return
            return reply["result"]

        assert send(dict(op="list", drive=drive))["offline"]
        for field in ("model_sha256", "imatrix_sha256", "manifest"):
            send(dict(request, **{field:"0"*64}), "PLAN_CHANGED")
        for injection in (dict(output=str(folder)), dict(execution=True), dict(id=plan["id"]),
                          dict(confirmation=plan["id"]), dict(status="ready")):
            send(dict(request, **injection), "INVALID_INPUT")
        def approve(ticket, **extra):
            return dict(op="sizeapprove", drive=drive, model=parent_id,
                        id=ticket, confirmation=ticket, **extra)
        send(approve(plan["id"]), "PLAN_CHANGED")
        checked = send(request)
        ticket = checked["id"]
        assert ticket != plan["id"] and UUID(ticket).version == 7
        assert checked == dict(plan, id=ticket)
        send(approve(ticket), "PLAN_CHANGED")
        send(approve(ticket), "PLAN_CHANGED")
        forged = send(request)["id"]
        assert forged != ticket
        send(approve(forged, folder=str(folder)), "INVALID_INPUT")
        send(approve(forged), "PLAN_CHANGED")
        # A conversion review never shares a ticket with the sizing dialog.
        convert_request = dict(request, op="convertreview")
        candidate_review = send(convert_request)
        conversion_id = candidate_review["sizing"]["id"]
        assert conversion_id not in (ticket, forged, sizing["id"])
        assert candidate_review == dict(conversion, sizing=dict(sizing, id=conversion_id))
        prompt = dict(op="convertapprove", drive=drive, model=parent_id, id=conversion_id)
        send(dict(prompt, folder=str(folder)), "INVALID_INPUT")
        send(dict(convert_request, id=conversion_id), "INVALID_INPUT")
        for extra in (dict(hash="a"*64), dict(confirmation="a"*64),
                      dict(output="model.gguf"), dict(convert=True), dict(target_bytes=64 << 20)):
            send(dict(prompt, **extra), "INVALID_INPUT")
            send(dict(convert_request, **extra), "INVALID_INPUT")
        for field in ("manifest", "model_sha256", "imatrix_sha256"):
            send(dict(convert_request, **{field: "0"*64}), "PLAN_CHANGED")
        for field in ("on", "context"):
            send(dict(convert_request, **{field: None}), "INVALID_INPUT")
        send(approve(conversion_id), "PLAN_CHANGED")
        send(dict(prompt, id=ticket), "PLAN_CHANGED")
        send(prompt, "PLAN_CHANGED")
        send(prompt, "PLAN_CHANGED")
        worker.stdin.close()
        assert worker.wait(timeout=10) == 0
        errors = worker.stderr.read()
        assert all(s not in errors for s in forbidden)


def mac_tools(root):
    def build(name, source, *imports):
        output=root/name
        flags=["-dynamiclib",f"-Wl,-install_name,@loader_path/{name}"] if name.endswith(".dylib") else []
        subprocess.run(["/usr/bin/clang","-target","arm64-apple-macos13.3",*flags,
                        *(root/lib for lib in imports),"-x","c","-","-o",output],
                       input=source,check=True,timeout=30)
        return output.read_bytes()
    data = {
        "leaf.dylib":build("leaf.dylib",b"int leaf(void){return 1;}"),
        "middle.dylib":build("middle.dylib",b"int leaf(void); int middle(void){return leaf();}", "leaf.dylib"),
        "tool.dylib":build("tool.dylib",b'const char marker[]="RLQ_INERT_DATA_A"; '
                           b"int leaf(void); int tool(void){return leaf()+1;}", "leaf.dylib"),
        "llama-server":build("llama-server",b"int middle(void); int main(void){return middle();}", "middle.dylib"),
        "llama-cli":build("llama-cli",b"int tool(void); int main(void){return tool();}", "tool.dylib"),
        "llama-quantize":build("llama-quantize",b"int tool(void); int main(void){return tool()+1;}", "tool.dylib"),
        "LICENSE":b"fixture",
    }
    roles={"llama-quantize":"quantizer","llama-server":"server","llama-cli":"cli","leaf.dylib":"library",
           "middle.dylib":"library","tool.dylib":"library","LICENSE":"notice"}
    return data, roles, "macos-arm64-metal", "macos-arm64"


def linux_tools(root, machine):
    # Same freestanding ELF layout as cross_inventory. Only the compiler
    # and linker run. No ldd, host loader or foreign sysroot is needed.
    libdir = subprocess.check_output(["rustc", "--print", "target-libdir"], text=True, timeout=15)
    lld = Path(libdir.strip()).parent / "bin/rust-lld"
    cpu, loader = {
        "x86_64": ("x64", "/lib64/ld-linux-x86-64.so.2"),
        "aarch64": ("arm64", "/lib/ld-linux-aarch64.so.1"),
    }[machine]

    def build(name, source, dependency=None):
        obj = root / (name + ".o")
        subprocess.run(["clang", f"--target={machine}-unknown-linux-gnu", "-x", "c", "-c", "-",
                        "-ffreestanding", "-fno-stack-protector", "-fPIC", "-o", obj],
                       input=source, check=True, timeout=25)
        command = [lld, "-flavor", "gnu", obj, "-o", name, "-rpath", "$ORIGIN"]
        if name.endswith(".so"):
            command.extend(["-shared", "-soname", name])
        else:
            command.extend(["-pie", "--dynamic-linker", loader, "-e", "start"])
        if dependency:
            command.append(dependency)
        subprocess.run(command, cwd=root, check=True, timeout=25)
        image = root / name
        image.chmod(0o600)
        return image.read_bytes()

    data = {
        "leaf.so": build("leaf.so", b"int leaf(void){return 1;}"),
        "middle.so": build("middle.so", b"int leaf(void); int middle(void){return leaf();}", "leaf.so"),
        "tool.so": build("tool.so", b"int leaf(void); int tool(void){return leaf()+1;}", "leaf.so"),
        "llama-server": build("llama-server", b"int middle(void); int start(void){return middle();}", "middle.so"),
        "llama-cli": build("llama-cli", b"int tool(void); int start(void){return tool();}", "tool.so"),
        "llama-quantize": build("llama-quantize", b"int tool(void); int start(void){return tool()+1;}", "tool.so"),
        "LICENSE": b"fixture",
    }
    roles = {"llama-server": "server", "llama-cli": "cli", "llama-quantize": "quantizer",
             "leaf.so": "library", "middle.so": "library", "tool.so": "library", "LICENSE": "notice"}
    return data, roles, f"linux-{cpu}-cpu", f"ubuntu-{cpu}"


def signed_tools(root, run, public, signature, *, linux_machine=None):
    data, roles, target, asset_platform = (
        linux_tools(root, linux_machine) if linux_machine else mac_tools(root)
    )

    def bundle(files):
        buf = io.BytesIO()
        with tarfile.open(fileobj=buf, mode="w:gz", format=tarfile.USTAR_FORMAT) as archive:
            for name, value in files.items():
                entry = tarfile.TarInfo(name)
                entry.size = len(value)
                entry.mode = 0o755 if name in ("llama-server","llama-cli","llama-quantize") else 0o644
                archive.addfile(entry, io.BytesIO(value))
        return buf.getvalue()
    original = bundle(data)

    def sign(path, record):
        raw = json.dumps(record, sort_keys=True).encode()
        path.write_bytes(raw)
        path.with_suffix(".json.sig").write_bytes(b64encode(signature(b"Reliquary-ai runtime inventory v1\n"+raw)))

    def install(version, minimum, *, files=data):
        body = original if files is data else bundle(files)
        source = root/version
        folder = source/target
        folder.mkdir(parents=True)
        metadata = json.loads((FIX/"source/source.json").read_bytes())
        sign(source/"source.json", dict(metadata, release=version))
        (source/"source.tar.gz").write_bytes((FIX/"source/source.tar.gz").read_bytes())
        record = json.loads((FIX/"stage/tar.json").read_bytes())
        asset = f"llama-{version}-bin-{asset_platform}.tar.gz"
        (folder/asset).write_bytes(body)
        record.update(release=version, asset=asset, target=target, minimum_os=minimum, asset_bytes=len(body),
                      publisher_sha256=sha(body), asset_sha256=sha(body),
                      files=[dict(path=k, role=roles[k], size=len(v),
                                  sha256=sha(v)) for k,v in files.items()])
        sign(folder/"engine.json", record)
        run("engines","add",version,"--target",target,"--from",source,"--verify-key",public,"--yes")

    return install, target, (data, roles)


def launch_refusals(root, vault, model, version, public):
    """A valid cache and signatures do not authorize any launch capability."""
    def snapshot():
        return {p:(s.st_ino, s.st_mode, s.st_size, s.st_mtime_ns)
                for p in root.rglob("*") for s in [p.lstat()]}

    before = snapshot()
    command = ["target/debug/reliquary", "--json", "--offline", "--vault", vault]
    fields = ["--context", "512", "--engine-version", version, "--verify-key", public]
    for action, request in (
        ("diagnostic.chat-v1", ["run", model, "--diagnostic", "--dry-run"]),
        ("serve.text-v1", ["serve", model, "--for", "codex", "--dry-run"]),
        ("serve.text-v1", ["serve", model, "--for", "claude-code", "--dry-run"]),
        ("run.chat", ["run", model, "--chat", "--no-history"]),
    ):
        result = subprocess.run([*command, *request, *fields], input=b"", capture_output=True,
                                env=dict(HOME=str(root), RELIQUARY_HOME=str(root/"state")), timeout=60)
        assert result.returncode == 10, (action, result.returncode)
        assert all(value.encode() not in result.stdout + result.stderr for value in (public, str(root)))
        reply = json.loads(result.stdout)
        assert reply["action"] == action and reply["ok"] is False and "data" not in reply
        assert reply["error"]["code"] == "SOURCE_RESTRICTED" and "plan" not in reply["error"]
        assert snapshot() == before


def exercise(root, vault, run, *, budget=False, generation=False, linux_selection=False):
    if linux_selection:
        assert sys.platform == "linux" and not generation and not budget
    machine = os.uname().machine if (generation or linux_selection) and sys.platform == "linux" else None
    if machine:
        from gallery_output import fixture_key
        _, sign, public = fixture_key()
    else:
        from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
        key = Ed25519PrivateKey.generate()
        public = "ed25519:" + b64encode(key.public_key().public_bytes_raw()).decode()
        sign = key.sign
    install, target, (data, roles) = signed_tools(root, run, public, sign, linux_machine=machine)

    def check(*opts, code=0, signer=public, where=vault):
        before = {p:p.lstat().st_mtime_ns for p in root.rglob("*")}
        result = run("run","sample","--dry-run","--verify-key",signer,*opts,code=code,where=where)
        assert before == {p:p.lstat().st_mtime_ns for p in root.rglob("*")}
        if code == 0:
            assert not result["execution"] and not result["history"]
            if "runtime" in result:
                assert result["runtime"]["qualification"] == "unqualified"
                assert result["runtime"]["capabilities"] == dict(chat=False, comparison=False, codex=False, claude_code=False)
                assert not result["runtime"]["launch_authorized"]
        return result

    def drill(*opts, signer=public, where=vault):
        before = {p:p.lstat().st_mtime_ns for p in root.rglob("*")}
        report = run("check","--drill","--verify-key",signer,*opts,code=6,where=where)
        assert before == {p:p.lstat().st_mtime_ns for p in root.rglob("*")}
        assert signer not in json.dumps(report)
        assert report["offline"] and not report["isolation_verified"] and report["capability_passes"]==0
        row, = report["outcomes"]
        assert not row["execution"] and not row["history"]
        if "runtime" in row:
            assert row["runtime"]["qualification"] == "unqualified"
            assert row["runtime"]["capabilities"] == dict(chat=False, comparison=False, codex=False, claude_code=False)
            assert not row["runtime"]["launch_authorized"]
        return row

    minimum = "22.04" if machine else "13.3"
    if generation:
        install("v1.9.0", minimum)
        install("v1.10.0", minimum)
        args=["engines","cache","v1.10.0",target,"--verify-key",public]
        cache=run(*args,"--dry-run")["destination"].split("/")[-1]
        run(*args,"--yes")
        assert check()["runtime"]["cache_verified"]
        return public,cache
    if budget:
        install("v1.10.0","13.3")
        def verify_cost(row,cached):
            assert row["status"]=="runtime_checks_pending" and not row["execution"]
            runtime=row["runtime"]
            read=row["drive_read"]
            assert runtime["cache_verified"]==cached
            assert (runtime["cache_peak_bytes"]==0)==cached
            assert read["runtime_peak_bytes"]==runtime["cache_peak_bytes"]+runtime["session_peak_bytes"]
            assert read["required_local_bytes"]==read["copy_peak_bytes"]+read["runtime_peak_bytes"]+(2<<30)
        verify_cost(check(),False)
        run("engines","cache","v1.10.0",target,"--verify-key",public,"--yes")
        before = {p:p.lstat().st_mtime_ns for p in root.rglob("*")}
        rows=run("check","--drill","--verify-key",public,code=6)["outcomes"]
        assert len(rows)==2
        for row in rows:
            verify_cost(row,True)
        assert before=={p:p.lstat().st_mtime_ns for p in root.rglob("*")}
        print("Signed runtime costs with and without a verified private cache passed")
        return

    assert check()["status"] == "missing_runtime"
    assert drill()["status"]=="missing_runtime"
    for version in ["v1.9.0","v1.10.0"]:
        install(version, minimum)
    install("v2.0.0", "99.0")
    versions = run("engines","list","--verify-key",public)["engine_versions"]
    assert len(versions)==3
    for version in versions:
        inventory, = version["inventories"]
        assert inventory["quantizer_sha256"] == sha(data["llama-quantize"])
        assert inventory["static_dependencies"] == "matched" and not inventory["execution"]
    auto = check()
    assert auto["status"] == "runtime_checks_pending", auto
    assert public not in json.dumps(auto)
    chosen = auto["runtime"]
    assert chosen["version"] == "v1.10.0" and chosen["target"] == target and not chosen["pinned"]
    assert not chosen["loader_verified"] and not chosen["launch_authorized"]
    assert chosen["server_sha256"]==sha(data["llama-server"])
    assert chosen["library_count"]==3 and chosen["required_library_count"]==2
    assert chosen["code_bytes"]==sum(len(data[name]) for name,role in roles.items() if role in ("server","library"))
    leaf = "leaf.so" if machine else "leaf.dylib"
    assert ".dylib" not in json.dumps(chosen) and leaf not in json.dumps(chosen)
    pin = check("--engine-version", "v1.9.0")["runtime"]
    if not machine:
        from generation_history import exercise as history_trial
        history_trial(root,vault,auto,pin,check,drill,public)
        # A matching runtime cannot stand in for the missing evaluated weights.
        from helper_fixture import observations
        from helper_evidence import domain, key as observer, public as observer_key
        evaluation = root/"evaluation"
        evaluation.mkdir(mode=0o700)
        observed = observations()
        for history in observed["candidates"]:
            for attempt in history["history"]:
                attempt["environment"]["runtime_digest"] = chosen["manifest_sha256"]
        raw = json.dumps(observed).encode()
        for name, record_bytes in [("evaluation.json",raw), ("evaluation.json.sig",b64encode(observer.sign(domain+raw)))]:
            file=evaluation/name
            file.write_bytes(record_bytes)
            file.chmod(0o600)
        def helper(version,code=0):
            before = {p:p.lstat().st_mtime_ns for p in root.rglob("*")}
            view=run("ask","test","--dry-run","--evaluation-from",evaluation,
                     "--verify-key",observer_key,"--evaluation-sha256",sha(raw),
                     "--runtime-key",public,"--engine-version",version,code=code)
            assert before == {p:p.lstat().st_mtime_ns for p in root.rglob("*")}
            if not code:
                assert not view["qualified"] and not view["execution"]
                assert not view["helper"]["selected"]
                local=view["helper"]["evaluation"]["local"]
                assert not local["pinned_entry_verified"] and not local["weight_verified_locally"]
                return local["runtime"]
        assert helper("v1.10.0")=="manifest_match"
        assert helper("v1.9.0")=="manifest_mismatch"
        assert helper("v2.0.0")=="missing"
    assert drill()==auto
    assert drill("--engine-version","v1.9.0")["runtime"]==pin
    assert drill("--engine-version","v2.0.0")["status"]=="missing_runtime"
    assert drill(signer=OTHER)["status"]=="runtime_verification_failed"
    run("check","--drill","--engine-version","v1.9.0",code=2)
    run("check","--drill","--verify-key",public,"--engine-version","v1.0.0-alpha",code=2)
    run("check","sample","--verify-key",public,code=2)
    assert pin["version"] == "v1.9.0" and pin["pinned"]
    for version in ["v1.0.0","v2.0.0"]:
        assert check("--engine-version",version)["status"] == "missing_runtime"
    check("--engine-version","v2.0.0-beta",code=2)
    check("--engine","ollama",code=2)
    check(signer=OTHER,code=4)
    run("run","sample","--engine-version","v1.9.0","--dry-run",code=2)
    run("run","sample","--verify-key",public,"--yes",code=6)
    cache_args = ["engines", "cache", chosen["version"], target, "--verify-key", public]
    plan = run(*cache_args, "--dry-run")
    assert not chosen["cache_verified"] and chosen["cache_space_sufficient"]
    assert chosen["cache_peak_bytes"] == plan["peak_bytes"] > 0
    assert chosen["session_peak_bytes"] > chosen["code_bytes"] and chosen["local_space_sufficient"]
    assert chosen["cache_copy_bytes"] == plan["copy_bytes"] > 0
    def plain(*args, code=0):
        before = {p:p.lstat().st_mtime_ns for p in root.rglob("*")}
        reply=subprocess.run(["target/debug/reliquary","--offline","--plain","--vault",vault,*args],
                             capture_output=True,timeout=30,
                             env=dict(HOME=str(root),RELIQUARY_HOME=str(root/"state")))
        assert before == {p:p.lstat().st_mtime_ns for p in root.rglob("*")}
        assert reply.returncode == code, reply.returncode
        output = reply.stdout + reply.stderr
        assert public.encode() not in output and str(root).encode() not in output
        return reply.stderr if code else reply.stdout

    blocked = b"Launch is blocked. Reliquary AI could not identify a single independently approved release"

    def human_cache(message):
        output = plain("run","sample","--verify-key",public,"--dry-run")
        assert message in output and blocked in output
        assert chosen["server_sha256"].encode() in output and leaf.encode() not in output
        assert b"Additional temporary space per session" in output
        assert b"Required server libraries  2" in output
        assert b"Signed libraries  3" in output and str(chosen["code_bytes"]).encode() in output
    human_cache(b"Estimated space for a private cache copy")
    run(*cache_args, "--yes")
    human_cache(b"Private cache data matches this signed inventory.")
    cached = check()["runtime"]
    assert cached == dict(chosen, cache_verified=True, cache_peak_bytes=0, cache_copy_bytes=0)
    assert drill()["runtime"] == cached
    if linux_selection:
        assert cached["minimum_os"] == minimum and not cached["generated_text"]
    launch_refusals(root, vault, auto["model_id"], chosen["version"], public)
    output = plain("check","--drill","--verify-key",public,"--engine-version",chosen["version"],code=6)
    assert blocked in output and b"Private cache data matches this signed inventory." in output
    cache = root/"state"/plan["destination"].split("/")[-1]
    payload = cache/"payload"/"llama-server"
    cached_lib=cache/"payload"/leaf
    original_lib=cached_lib.read_bytes()
    cached_lib.write_bytes(original_lib[::-1])
    check(code=6)
    assert drill()["status"]=="runtime_verification_failed"
    cached_lib.write_bytes(original_lib)
    assert check()["runtime"]==cached
    original_payload = payload.read_bytes()
    payload.write_bytes(original_payload[::-1])
    if not machine:
        helper("v1.10.0",code=6)
    check(code=6)
    assert drill()["status"]=="runtime_verification_failed"
    assert check("--engine-version","v1.9.0")["runtime"] == pin
    payload.write_bytes(original_payload)
    payload.chmod(0o700)
    check(code=6)
    payload.chmod(0o600)
    extra_file=cache/"payload"/"unexpected"
    extra_file.write_bytes(b"extra")
    check(code=6)
    extra_file.unlink()
    assert check()["runtime"] == cached
    selected = vault/"engines/llama.cpp/v1.10.0"
    source = selected/"source.tar.gz"
    original = source.read_bytes()
    source.write_bytes(b"replaced")
    check(code=6)
    assert drill()["status"]=="runtime_verification_failed"
    source.write_bytes(original)
    assert check()["runtime"] == cached
    server = selected/target/"payload/llama-server"
    server.write_bytes(b"replaced")
    check(code=6)
    assert drill()["status"]=="runtime_verification_failed"
    assert check("--engine-version","v1.9.0")["runtime"] == pin
    assert drill("--engine-version","v1.9.0")["runtime"]==pin
    extra = root/"archive"
    extra.mkdir()
    (extra/"notice.txt").write_text("fixture")
    run("add",extra,"--yes")
    tasks = root/"private.yaml"
    tasks.write_text("""name: Private
settings: {temperature: 0, seed: 42, max_tokens: 64}
tasks:
  - id: trial
    prompt: "private-sentinel"
    checks: [{valid_json: true}]
""")
    def compare(version,code=0):
        before = {p:p.lstat().st_mtime_ns for p in root.rglob("*")}
        result = run("compare",tasks,"--blind","--dry-run","--model","sample","--model","archive",
                     "--runtime-key",public,"--engine-version",version,code=code)
        assert before == {p:p.lstat().st_mtime_ns for p in root.rglob("*")}
        if not code:
            assert not result["execution"] and not result["runtime_verified"]
            assert result["eligible_count"]==1 and result["model_count"]==2
            assert all(value not in json.dumps(result) for value in
                       [public, str(root), "sample", "archive", "private-sentinel", pin["manifest_sha256"]])
            return result["inventory_match"]
    assert compare("v1.9.0") is True
    preview = plain("compare",tasks,"--blind","--dry-run","--model","sample","--model","archive",
                    "--runtime-key",public,"--engine-version","v1.9.0")
    assert b"This check alone does not authorize launch." in preview
    assert b"No prompts were sent." in preview and b"private-sentinel" not in preview
    assert pin["manifest_sha256"].encode() not in preview
    assert compare("v2.0.0") is False
    compare("v1.10.0",code=6)
    before = {p:p.lstat().st_mtime_ns for p in root.rglob("*")}
    mixed = run("check","--drill","--verify-key",public,code=6)
    assert sorted(row["status"] for row in mixed["outcomes"])==["archive_only","runtime_verification_failed"]
    assert all("runtime" not in row for row in mixed["outcomes"])
    mixed = run("check","--drill","--verify-key",public,"--engine-version","v1.9.0",code=6)
    assert sorted(row["status"] for row in mixed["outcomes"])==["archive_only","runtime_checks_pending"]
    assert [row["runtime"] for row in mixed["outcomes"] if "runtime" in row]==[pin]
    assert before == {p:p.lstat().st_mtime_ns for p in root.rglob("*")}
    if linux_selection:
        print(target, "signed offline selection, cache, blind comparison, mixed drill, tamper and launch refusals passed")
        return
    from shrink import calibrated_candidate, gguf
    parent = root/"parent"
    parent.mkdir()
    shape = (32, 64)
    (parent/"model.gguf").write_bytes(gguf("example", attention=True, shape=shape))
    (parent/"LICENSE").write_bytes(b"fixture licence\n")
    (parent/"README.md").write_bytes(b"fixture model card\n")
    (parent/"notes.txt").write_bytes(b"parent only\n")
    parent_id = run("add",parent,"--yes")["model_id"]
    opts = ["--dry-run","--quantizer","v1.9.0","--target",target,"--verify-key",public]
    def unqualified(preview):
        row = preview["quantizer"]
        assert row["qualification"] == "unqualified" and row["build"] is None
        assert preview["quantizer_verified"] is False and preview["execution"] is False
        return row

    def plain_quantizer(cache_message):
        shown = b" ".join(plain("shrink","parent",*opts).split())
        assert cache_message in shown
        assert (b"Reliquary AI has no independently approved quantizer release for this version "
                b"on this computer. No launch is authorized.") in shown

    before = {p:p.lstat().st_mtime_ns for p in root.rglob("*")}
    result = run("shrink","parent",*opts)
    proof = unqualified(result)
    assert proof["release"]=="v1.9.0" and proof["target"]==target
    # v1.10.0 already has a complete private copy, but it cannot satisfy v1.9.0.
    quantizer_args = ["engines","cache",proof["release"],target,"--verify-key",public]
    required = run(*quantizer_args,"--dry-run")
    private = root/"state"/required["destination"].split("/")[-1]
    assert private != cache and not private.exists()
    plain_quantizer(b"No private copy of this runtime was found.")
    assert proof["cache_verified"] is False
    assert type(proof["cache_peak_bytes"]) is int
    assert proof["cache_peak_bytes"] == required["peak_bytes"] >= required["copy_bytes"] > 0
    assert private.name not in json.dumps(result) and "cache_key" not in json.dumps(proof)
    startup = ("llama-quantize", "tool.dylib", "leaf.dylib")
    unit = os.statvfs(root/"state").f_frsize
    assert proof["startup_library_count"] == 2
    assert proof["startup_code_bytes"] == sum(len(data[k]) for k in startup)
    # Flat payload: one private staging directory plus separately rounded files.
    assert proof["session_peak_bytes"] == unit * (1 + sum((len(data[k])+unit-1)//unit for k in startup))
    assert proof["executable_sha256"]==sha(data["llama-quantize"])
    assert proof["manifest_sha256"]==pin["manifest_sha256"] and proof["imports_matched"]
    assert result["eligible_precision"]
    assert public not in json.dumps(result) and str(root) not in json.dumps(result)
    run("shrink","sample",*opts,code=2)
    run("shrink","parent",*opts[:-2],code=2)
    run("shrink","parent",*opts,"--convert-kit","v1.9.0",code=2)
    run("shrink","parent",*opts,"--check-output",parent,code=2)
    assert before == {p:p.lstat().st_mtime_ns for p in root.rglob("*")}
    gallery = os.environ.get("RLQ_GALLERY_SHRINK") == "1"
    if gallery:
        from gallery_conversion import compare_shrink
        drive = json.loads((vault/".reliquary/vault.json").read_bytes())["vault_id"]
        fields = dict(drive=drive, model=parent_id, tool="quantizer", target=target,
                      version="v1.9.0", key=public, on="3GB", context=512)

        def inspect_gallery(*requests):
            before = {p:p.lstat().st_mtime_ns for p in root.rglob("*")}
            sequence = [dict(op="list", drive=drive), *(dict(op="shrinktool", **r) for r in requests)]
            result = subprocess.run(["target/debug/examples/gallery"], check=True, timeout=60,
                env=dict(HOME=str(root), RELIQUARY_HOME=str(root/"state"), RELIQUARY_OFFLINE="1"),
                input="".join(json.dumps(r)+"\n" for r in sequence), text=True, capture_output=True)
            inventory, *lines = result.stdout.splitlines()
            assert len(lines) == len(requests)
            assert all(value not in "".join(lines)+result.stderr for value in
                       (str(root), public, OTHER, private.name, "cache_key"))
            assert before == {p:p.lstat().st_mtime_ns for p in root.rglob("*")}
            models = json.loads(inventory)["result"]["collection"]["models"]
            content = next(m["content_id"] for m in models if m["id"] == parent_id)
            return content, list(map(json.loads, lines))

        content, (checked, wrong, forged) = inspect_gallery(
            fields, dict(fields, model=auto["model_id"]), dict(fields, key=OTHER))
        assert wrong == {"error":"UNSUPPORTED"} and forged == {"error":"IDENTITY_UNCONFIRMED"}
        terminal = run("shrink",parent_id,*opts,"--on","3GB","--context","512")
        assert unqualified(terminal) == unqualified(checked["result"]) == proof
        assert terminal["target"]["hypothetical"]
        compare_shrink(checked["result"], terminal, fields, content)

    def snapshot():
        return {p:(s.st_ino,s.st_mode,s.st_size,s.st_mtime_ns)
                for p in root.rglob("*") for s in [p.lstat()]}

    def quantizer(expected=None):
        before = snapshot()
        preview = run("shrink",parent_id,*opts,"--on","3GB","--context","512",
                      code=6 if expected is None else 0)
        if expected is not None:
            assert unqualified(preview) == expected
            assert private.name not in json.dumps(preview)
        if gallery:
            content, (reply,) = inspect_gallery(fields)
            if expected is None:
                assert reply == {"error":"DAMAGED"}
            else:
                assert unqualified(reply["result"]) == expected
                compare_shrink(reply["result"], preview, fields, content)
        assert before == snapshot()

    installed = vault/"engines/llama.cpp"/proof["release"]/target/"payload"
    run(*quantizer_args,"--yes")
    ready = dict(proof, cache_verified=True, cache_peak_bytes=0)
    assert run(*quantizer_args,"--dry-run")["peak_bytes"] == 0
    plain_quantizer(b"Private cache data matches this signed inventory.")
    quantizer(ready)
    if os.environ.get("RLQ_QUANTIZER_STAGE") == "1":
        def inventory():
            # Staging may change the profile directory's timestamps. All
            # original files and the complete set of names must survive.
            entries = {}
            for tree in (vault, root/"state"):
                for path in (tree, *tree.rglob("*")):
                    s = path.lstat()
                    stamp = (s.st_dev, s.st_ino, s.st_mode, s.st_uid, s.st_gid, s.st_nlink)
                    if not stat.S_ISDIR(s.st_mode):
                        stamp += (s.st_size, s.st_mtime_ns, s.st_ctime_ns)
                    entries[path] = stamp
            return entries
        for slug, files in [
            ("splitsizing", {f"w-{i+1:05}-of-00002.gguf":gguf(str(i),1,i) for i in range(2)}),
            ("lowsizing", {"low.gguf":gguf("low",2)}),
        ]:
            source = root/slug
            source.mkdir()
            for name, body in files.items():
                (source/name).write_bytes(body)
            run("add",source,"--yes")
        from imatrix import matrix
        matrix_dir = root/"calibration"
        matrix_dir.mkdir()
        calibration = matrix_dir/"imatrix.gguf"
        chunks = 1
        original_matrix = matrix("example",width=shape[0],chunks=chunks,dataset="secret-corpus/"*20)
        sanitized = matrix("example",width=shape[0],chunks=chunks,dataset="x")
        assert len(sanitized) < len(original_matrix)
        calibration.write_bytes(original_matrix)
        ordinary = gguf("example", tag=2, attention=True, shape=shape)
        candidate = calibrated_candidate(ordinary, chunks)
        for name, contents in (("ordinary", ordinary), ("calibrated", candidate)):
            (root/name).mkdir(mode=0o700)
            (root/name/"model.gguf").write_bytes(contents)
        before_stage = inventory()
        previous = snapshot()
        sizing_reviews(root, vault, public, ready, parent_id, matrix_dir, sanitized, candidate, gallery, plain)
        assert snapshot() == previous and inventory() == before_stage
        # Synthetic pins are compiled only into the engine unit tests.
        output = subprocess.check_output([
            "cargo","test","--offline","--locked","-p","rlq-engine","--lib",
            "--no-run","--message-format=json"],timeout=300)
        binary, = (item["executable"] for item in map(json.loads,output.splitlines())
                   if item.get("reason")=="compiler-artifact" and item.get("executable")
                   and item["target"]["name"]=="rlq_engine")
        stage = [binary,"--exact","archive::stored::quantizer::fixture::signed_quantizer_stage",
                 "--ignored","--nocapture"]
        def stage_inputs(release, drive=vault, profile=root/"state", matrix_folder=matrix_dir):
            origin = root/release
            return json.dumps([str(drive.resolve(strict=True)), str(profile.resolve(strict=True)),
                               release, target, public, sha(b64decode(public.split(":")[1])),
                               sha((origin/"source.json").read_bytes()),
                               sha((origin/target/"engine.json").read_bytes()),
                               sha(data["llama-quantize"]), parent_id, str(matrix_folder.resolve(strict=True)),
                               sha((parent/"model.gguf").read_bytes()),sha(calibration.read_bytes()),
                               sha(sanitized),b64encode(sanitized).decode(),b64encode(candidate).decode()])
        env = dict(os.environ,RLQ_STAGE_INPUT=stage_inputs(proof["release"]))
        env.pop("RLQ_STAGE_CHANGE",None)
        assert b"1 passed" in subprocess.check_output(stage,env=env,timeout=60,close_fds=True)
        assert inventory() == before_stage
        assert list(matrix_dir.iterdir()) == [calibration] and calibration.read_bytes() == original_matrix
        # Only the separate disposable copy is allowed to publish a synthetic
        # child. Never register the clone or continue using its signing state.
        clone = root/"derived-fixture"
        clone.mkdir(mode=0o700)
        copied = shutil.copytree(vault, clone/"drive")
        profile = shutil.copytree(root/"state", clone/"profile")
        copied_matrix = shutil.copytree(matrix_dir, clone/"matrix")
        parent_copy, = (copied/"models/parent").iterdir()
        def parent_snapshot():
            return {path.relative_to(parent_copy): (path.stat().st_ino, path.stat().st_mtime_ns,
                    sha(path.read_bytes()) if path.is_file() else None)
                    for path in parent_copy.rglob("*")}
        original_parent = parent_snapshot()
        derive = dict(env, HOME=str(clone), RELIQUARY_HOME=str(profile), RLQ_STAGE_CHANGE="derive",
                      RLQ_STAGE_INPUT=stage_inputs(proof["release"], copied, profile, copied_matrix))
        assert b"1 passed" in subprocess.check_output(stage, env=derive, timeout=60, close_fds=True)
        child_copy, = (entry for entry in parent_copy.parent.iterdir() if entry != parent_copy)
        child = json.loads((child_copy/"model.json").read_bytes())
        # The copied catalogue is correctly bound to the original path.
        # Use a separate read-only reviewer with only the two actual pins.
        reviewer = clone/"reader"
        reviewer.mkdir(mode=0o700)
        for model in (parent_id, child["id"]):
            pin, = profile.glob("*-" + model + ".pin")
            shutil.copy2(pin, reviewer/pin.name)
        # Select by ID because both versions share the same parent slug.
        review = subprocess.run([
            "target/debug/rlq", "--json", "--vault", copied, "shrink", parent_id,
            "--check-derived", child["id"], "--context", "512", "--on", "4GB", "--dry-run",
        ], env=dict(HOME=str(clone), RELIQUARY_HOME=str(reviewer), RELIQUARY_OFFLINE="1"),
            timeout=30, capture_output=True)
        assert review.returncode == 0, (review.stdout[:400], review.stderr[:200])
        reviewed = json.loads(review.stdout)["data"]
        assert reviewed["candidate"]["derived_model_id"] == child["id"]
        assert reviewed["candidate"]["projected_content_id"] == child["content_id"]
        assert reviewed["candidate"]["sha256"] == sha(candidate)
        assert not reviewed["execution"] and not reviewed["candidate"]["measured"]
        assert original_parent == parent_snapshot()
        assert not list(profile.glob("session-*"))
        assert (copied_matrix/"imatrix.gguf").read_bytes() == original_matrix
        assert inventory() == before_stage
        # Replace an input with identical bytes under a new inode. A fresh
        # check succeeds, but the original reviewed identity must not survive.
        import select
        sealed, = (vault/"models/parent").glob("*/files/model.gguf")
        assert sealed.read_bytes() == (parent/"model.gguf").read_bytes()
        for mode, path in [("before", private/"payload/tool.dylib"),
                           ("after", installed/"leaf.dylib"),
                           ("parent", sealed), ("matrix", calibration)]:
            with subprocess.Popen(stage, stdin=subprocess.PIPE, stderr=subprocess.PIPE,
                                  env=dict(env,RLQ_STAGE_CHANGE=mode),close_fds=True) as child:
                try:
                    assert select.select([child.stderr], [], [], 60)[0]
                    assert child.stderr.readline() == b"ready\n"
                    replacement = root/"new-copy"
                    replacement.write_bytes(path.read_bytes())
                    replacement.chmod(stat.S_IMODE(path.stat().st_mode))
                    assert replacement.stat().st_ino != path.stat().st_ino
                    replacement.replace(path)
                    child.communicate(b"changed\n", timeout=60)
                    assert child.returncode == 0
                finally:
                    if child.poll() is None:
                        child.kill()
            assert not list((root/"state").glob("session-*"))
            assert list(matrix_dir.iterdir()) == [calibration] and calibration.read_bytes() == original_matrix
            quantizer(ready)
        # Change only inert data after platform signing and before inventory
        # signing. File digests and the startup dependency graph still match.
        release = "v1.8.0"
        lib = data["tool.dylib"]
        assert lib.count(b"RLQ_INERT_DATA_A") == 1
        altered = lib.replace(b"RLQ_INERT_DATA_A", b"RLQ_INERT_DATA_B")
        install(release, "13.3", files={**data, "tool.dylib":altered})
        changed = vault/"engines/llama.cpp"/release/target/"payload/tool.dylib"
        assert changed.read_bytes() == altered
        verify = ["/usr/bin/codesign","--verify"]
        subprocess.run([*verify, installed/"tool.dylib"],check=True,timeout=30)
        assert subprocess.run([*verify, changed],capture_output=True,timeout=30).returncode != 0
        run("engines","cache",release,target,"--verify-key",public,"--yes")
        negative = unqualified(run("shrink",parent_id,"--dry-run","--quantizer",release,
                                   "--target",target,"--verify-key",public))
        assert negative["imports_matched"] and negative["cache_verified"]
        assert negative["startup_library_count"] == 2
        assert negative["manifest_sha256"] == sha((root/release/target/"engine.json").read_bytes())
        before_invalid = inventory()
        invalid = dict(env,RLQ_STAGE_INPUT=stage_inputs(release),RLQ_STAGE_CHANGE="invalid-library")
        assert b"1 passed" in subprocess.check_output(stage,env=invalid,timeout=60,close_fds=True)
        assert inventory() == before_invalid
        quantizer(ready)
        print("Quantizer staging preserved the private profile and vault inventory")
    # Check both sides independently. A good private copy must never mask
    # changed installed files, and a damaged private copy is not a cache miss.
    for folder in (private/"payload", installed):
        for name in startup:
            member = folder/name
            assert member.read_bytes() == data[name] and not member.stat().st_mode & 0o111
            member.write_bytes(data[name][::-1])
            quantizer()
            member.write_bytes(data[name])
            quantizer(ready)
    clear = ["engines","clear-cache",*quantizer_args[2:]]
    removal = run(*clear,"--dry-run")
    assert removal["destination"] == required["destination"] and removal["permanent"]
    approval = root/"clear-quantizer-copy.json"
    approval.write_text(json.dumps(removal))
    run("--apply-plan",approval,"--yes","--permanently",*clear)
    assert not private.exists() and cache.is_dir()
    quantizer(proof)
    if gallery:
        print("Gallery quantizer cache checks, matching CLI evidence and tamper refusal passed")
    print("Signed quantizer binding, unchanged parent, tool separation and tamper refusal passed")
    print("Offline drill, native static selection, exact pin, numeric ordering, minimum OS, private cache, tamper refusal and no launch passed")
