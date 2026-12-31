"""Verify the same signed v1 sample on each OS with only the standalone binary.

The CLI imported 65,537 zero bytes as sample/files/payload and exported
recovery evidence with the index. Only public records were retained.
"""
import argparse
from base64 import b64decode
from hashlib import sha256
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

IDENTITY = "67d483bcd5d8f3ae394454da141a1ff2cc35392b0f84f3ad097c00f834c3db39"


def sample(root):
    data = json.loads(Path("tests/contracts/recovery-v1.json").read_bytes())
    proof = root / "proof"
    vault = root / "vault"
    model = vault / "models/sample/5fdf66750b75-original"
    for folder in [proof, vault / ".reliquary", model / "files", model / "repair"]:
        folder.mkdir(parents=True)
    (vault / ".reliquary/vault.json").write_bytes(data["vault"].encode())
    (model / "README.txt").write_bytes(data["guide"].encode())
    (model / "files/payload").write_bytes(bytes(65537))
    (model / "repair/recovery.bin").write_bytes(bytes(131072))
    for name in ["identity.json", "model.json", "model.json.sig", "README.txt", "SHA256SUMS"]:
        (proof / name).write_bytes(data[name].encode())
    for name in ["model.json", "model.json.sig", "SHA256SUMS"]:
        shutil.copyfile(proof / name, model / name)
        if name != "SHA256SUMS":
            shutil.copyfile(proof / name, model / "repair" / (name + ".copy"))
    for index in [proof / "index.bin", model / "repair/index.bin", model / "repair/index.copy.bin"]:
        index.write_bytes(bytes.fromhex(data["index"]))
    assert sha256((proof / "identity.json").read_bytes()).hexdigest() == IDENTITY
    return model, proof


def windows_kits(root, build, env, snapshot):
    # Detached fixture signature over five inert bytes. No test signing key is stored.
    fixture = json.loads(Path("tests/contracts/kit-v1.json").read_bytes())
    vault = root/"vault"
    folder = vault/"recovery"/("kit-"+fixture["id"])
    folder.mkdir(parents=True)
    for name in ("kit.json", "kit.sig"):
        (folder/name).write_bytes(fixture[name].encode())
    archive = folder/"kit.tar.gz"
    for alias in ("rlq.exe", "reliquary.exe"):
        def check(*flags, code=0):
            before = snapshot()
            proc = subprocess.run([(build/alias).resolve(), "--json", "--vault", vault,
                                   "vault", "kits", *flags], cwd=root, env=env,
                                  capture_output=True, stdin=subprocess.DEVNULL, timeout=30)
            assert proc.returncode == code, (code,proc.returncode,proc.stdout[:200])
            assert snapshot() == before and fixture["key"].encode() not in proc.stdout+proc.stderr
            result = json.loads(proc.stdout)
            assert result["action"] == "vault.kits"
            if not code:
                assert result["warnings"]
                row, = result["data"]["recovery_kits"]
                assert row["id"] == fixture["id"]
                return row
        archive.write_bytes(b"inert")
        assert not check()["verified"]
        flags = ["--verify-key",fixture["key"]]
        row = check(*flags)
        assert row == check(*flags,"--id",fixture["id"])
        assert row["verified"] and not row["execution"] and not row["qualified"]
        assert row["archive_sha256"] == sha256(b"inert").hexdigest()
        assert row["archive_bytes"] == 5 and len(row["missing"]) == 4
        for flag in ("--yes","--dry-run","--permanently"):
            check(*flags,flag,code=2)
        check("--verify-key","bad",code=4)
        archive.write_bytes(b"other")
        check(*flags,code=4)
        assert not check()["verified"]


def windows_engines(root, build, env, snapshot):
    from runtime_inventory import KEY, OTHER, SIG, fixture

    # The CLI can run under emulation. Use its PE machine field, not Python's CPU.
    with (build / "rlq.exe").open("rb") as executable:
        executable.seek(0x3C)
        executable.seek(int.from_bytes(executable.read(4), "little"))
        assert executable.read(4) == b"PE\0\0"
        machine = int.from_bytes(executable.read(2), "little")
    cpu = {0x8664: "x64", 0xAA64: "arm64"}.get(machine)
    platform_text = {
        "same_platform": "Same OS and CPU architecture as this CLI.",
        "different_os": "Different OS from this CLI.",
        "different_arch": "Different CPU architecture from this CLI.",
        "unknown": "Platform match unknown.",
    }
    engine_text = {
        "same_platform": "An engine matches this CLI’s OS and CPU architecture.",
        "absent": "No engine matches this CLI’s OS and CPU architecture.",
        "unknown": "This CLI’s platform is unknown.",
    }

    # Use only inert names and bytes. Runtime discovery must not depend on
    # the model tree or treat any adjacent record as proof of installation.
    vault = root / "private_runtime_drive"
    (vault / ".reliquary").mkdir(parents=True)
    shutil.copyfile(root / "vault/.reliquary/vault.json", vault / ".reliquary/vault.json")
    (vault / "models").write_bytes(b"private_unreadable_tree")
    engines = vault / "engines/llama.cpp"
    release = engines / "v1.2.3"

    def listing(*flags, code=0, plain=False, selected=True):
        before = snapshot()
        signed = "--verify-key" in flags
        for alias in ("rlq.exe", "reliquary.exe"):
            args = [(build / alias).resolve(), "--plain" if plain else "--json"]
            if selected:
                args.extend(["--vault", vault])
            proc = subprocess.run([*args, "engines", "list", *flags], cwd=root,
                                  env=dict(env, HF_TOKEN="private_unused"), stdin=subprocess.DEVNULL,
                                  capture_output=True, timeout=30)
            assert snapshot() == before and not (root / "unused").exists()
            assert b"private_" not in proc.stdout + proc.stderr
            if signed:
                assert flags[flags.index("--verify-key") + 1].encode() not in proc.stdout + proc.stderr
            assert proc.returncode == code, (alias, flags, proc.returncode)
            if plain:
                if signed:
                    assert b"Payload matches the inventory signed by the supplied key." in proc.stdout
                    assert b"No execution is authorized." in proc.stdout
                    assert b"Platform matching does not check the OS version, GPU or drivers." in proc.stdout
                    for version in verified_rows:
                        assert engine_text[version["platform_engine"]].encode() in proc.stdout
                        for entry in version["inventories"]:
                            assert platform_text[entry["platform_match"]].encode() in proc.stdout
                            assert b"Minimum OS  " + entry["minimum_os"].encode() in proc.stdout
                    companions = sum(entry["runtime_companion"] for version in verified_rows
                                     for entry in version["inventories"])
                    assert proc.stdout.count(b"Companion files only.") == companions
                    sets = sum(len(row["inventories"]) + int(row["source_present"]) for row in verified_rows)
                    assert proc.stdout.count(b"Recovery data is absent.") == sets
                    assert (b"The program or its declared dependencies could not be verified for this target. "
                            b"Do not run it.") in proc.stdout
                    assert b"Folder names only" not in proc.stdout
                else:
                    assert b"These engine folders have not been verified for execution." in proc.stdout
                    assert b"Folder names only. No files were verified or run." in proc.stdout
                    assert b"Minimum OS" not in proc.stdout
                    assert not any(line.encode() in proc.stdout for line in engine_text.values())
                for row in rows:
                    for name in [row["version"], *row["directories"]]:
                        assert name.encode() in proc.stdout
                continue
            reply = json.loads(proc.stdout)
            assert reply["action"] == "engines.list" and reply["ok"] is (code == 0)
            if code:
                assert "data" not in reply
                if code == 4:
                    assert reply["error"]["code"] == "IDENTITY_UNCONFIRMED"
                if code == 6:
                    assert reply["error"]["code"] == "DAMAGED"
            else:
                assert reply["data"] == dict(engine_versions=verified_rows if signed else rows,
                                             checked_online=False, metadata_only=not signed,
                                             execution=False)

    def readiness(key, versions, code=0):
        # Reuse the signed split model and the exact engine packages. The
        # engine-only fixture above deliberately has an unreadable model tree.
        with tempfile.TemporaryDirectory(dir=root) as tmp:
            combined = Path(tmp) / "combined"
            shutil.copytree(root / "fit", combined)
            if engines.exists():
                shutil.copytree(engines, combined / "engines/llama.cpp")
            before = snapshot()
            for alias in ("rlq.exe", "reliquary.exe"):
                for output in ("--json", "--plain"):
                    result = subprocess.run([(build / alias).resolve(), output, "open", "--vault", combined,
                                             "--dry-run", "--verify-key", key, "--offline"],
                                            cwd=root, env=env, stdin=subprocess.DEVNULL, capture_output=True, timeout=30)
                    assert result.returncode == code and snapshot() == before
                    assert not (root / "unused").exists()
                    assert key.encode() not in result.stdout + result.stderr
                    assert b"private_" not in result.stdout + result.stderr
                    if code:
                        assert b"estimates" not in result.stdout and b"Memory estimates" not in result.stderr
                        continue
                    if output == "--plain":
                        assert b"The model identity is unconfirmed." in result.stdout
                        assert b"No execution is authorized." in result.stdout
                        assert b"Chat is unavailable." in result.stdout
                        for version in versions:
                            assert engine_text[version["platform_engine"]].encode() in result.stdout
                            for entry in version["inventories"]:
                                assert entry["target"].encode() in result.stdout
                        continue
                    reply = json.loads(result.stdout)
                    assert reply["action"] == "open" and reply["ok"]
                    data = reply["data"]
                    model, = data["estimates"]
                    assert model["chat_input"] == "unconfirmed" and not data["execution"]
                    assert data["runtime_inventory"] == dict(engine_versions=versions, checked_online=False,
                                                           metadata_only=False, execution=False)

    readiness(KEY, [])
    rows = []
    listing()
    listing(selected=False, code=2)
    engines.mkdir(parents=True)
    listing()
    for target in ("windows-x64-vulkan", "windows-x64-cpu"):
        (release / target).mkdir(parents=True)
        (release / target / "engine.json").write_bytes(b"private_unverified")
    rows.append(dict(version="v1.2.3", directories=["windows-x64-cpu", "windows-x64-vulkan"],
                     source_present=False, verified=False))
    listing()
    (release / "source.json").write_bytes(b"private_source")
    rows[0]["source_present"] = True
    (engines / "v1.2.4/linux-arm64-cpu").mkdir(parents=True)
    rows.append(dict(version="v1.2.4", directories=["linux-arm64-cpu"], source_present=False, verified=False))
    listing("--offline")
    listing(plain=True)
    for flags in [("--check",), ("--check", "--verify-key", KEY), ("--yes",), ("--dry-run",),
                  ("--permanently",), ("--kit", "private_kit", "--kit-key", "private_key")]:
        listing(*flags, code=2)
    for bad in (engines / "v1.2.4-beta", release / "private_unknown", release / "source.tar.gz"):
        bad.mkdir()
        listing(code=6)
        bad.rmdir()
    listing()

    # Keep the previous incomplete targets out of the signed inspection.
    engines.rename(vault / "private_unverified_targets")
    target = release / "macos-arm64-metal"
    files, raw = fixture()
    for name, (_, data) in files.items():
        path = target / "payload" / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
    record = target / "engine.json"
    signature = target / "engine.json.sig"
    record.write_bytes(raw)
    signature.write_bytes(SIG)
    rows = [dict(version="v1.2.3", directories=[target.name], source_present=False, verified=False)]
    inventory = dict(target=target.name, manifest_sha256=sha256(raw).hexdigest(), commit="a"*40,
                     files=len(files), publisher_digest=False, execution=False, recovery_verified=False,
                     static_dependencies="unresolved", minimum_os=json.loads(raw)["minimum_os"],
                     platform_match="different_os" if cpu else "unknown", runtime_companion=False)
    verified_rows = [dict(rows[0], inventories=[inventory], source=None,
                          platform_engine="absent" if cpu else "unknown")]
    flags = ("--verify-key", KEY, "--offline")
    listing()
    listing(*flags)
    listing(*flags, plain=True)
    readiness(flags[1], verified_rows)
    listing("--verify-key", OTHER, code=4)
    readiness(OTHER, [], code=4)
    for path, original in [(signature, SIG), (record, raw)]:
        path.unlink()
        listing(*flags, code=4)
        path.write_bytes(original)
    notice = target / "payload/LICENSE"
    notice.write_bytes(b"changed notice")
    listing(*flags, code=6)
    listing()
    notice.write_bytes(files["LICENSE"][1])
    extra = target / "payload/bin/private_extra"
    extra.write_bytes(b"inert")
    listing(*flags, code=6)
    extra.unlink()
    unknown = release / "private_unknown"
    unknown.mkdir()
    listing(*flags, code=6)
    unknown.rmdir()
    listing(*flags)

    # A signed, same-platform CUDA library alone is never a runnable engine.
    # Only the disposable public key and detached test signature are retained.
    target.rename(vault / "private_held_target")
    target = release / "windows-x64-cudart"
    (target / "payload").mkdir(parents=True)
    companion_files = {"cudart64_13.dll": b"inert", "LICENSE": b"fixture notice"}
    for name, data in companion_files.items():
        (target / "payload" / name).write_bytes(data)
    fixture_data = json.loads((Path(__file__).parent / "contracts/portable-companion.json").read_text())
    raw = fixture_data["manifest"].encode()
    (target / "engine.json").write_bytes(raw)
    (target / "engine.json.sig").write_bytes(fixture_data["signature"].encode())
    flags = ("--verify-key", fixture_data["key"], "--offline")
    companion = dict(inventory, target=target.name, files=2, minimum_os="10", runtime_companion=True,
                     platform_match={"x64":"same_platform", "arm64":"different_arch"}.get(cpu,"unknown"),
                     manifest_sha256=sha256(raw).hexdigest())
    rows = [dict(version="v1.2.3", directories=[target.name], source_present=False, verified=False)]
    verified_rows = [dict(rows[0], inventories=[companion], source=None,
                          platform_engine="absent" if cpu else "unknown")]
    listing(*flags)
    listing(*flags, plain=True)
    readiness(flags[1], verified_rows)
    listing("--verify-key", OTHER, code=4)
    readiness(OTHER, [], code=4)

    # The Windows archive contains only repeated fixture text and a notice.
    target.rename(vault / "private_held_companion")
    target = release / "windows-x64-cpu"
    (target / "payload/bin").mkdir(parents=True)
    (target / "payload/bin/llama-server.exe").write_bytes(b"inert test payload " * 4200)
    (target / "payload/LICENSE").write_bytes(b"fixture only")
    stored = Path("crates/rlq-engine/src/archive/stored")
    raw = (stored / "stage/zip.json").read_bytes()
    (target / "engine.json").write_bytes(raw)
    (target / "engine.json.sig").write_bytes((stored / "source/zip.sig").read_bytes())
    for name in ("source.json", "source.tar.gz"):
        shutil.copyfile(stored / "source" / name, release / name)
    flags = ("--verify-key", "ed25519:rpiELS7o7vDCYbcic0caIWZD51vd/p6rpl64r3lPjjc=", "--offline")
    listing(*flags, code=4)
    shutil.copyfile(stored / "source/source.json.sig", release / "source.json.sig")
    archive = release / "source.tar.gz"
    source = dict(manifest_sha256=sha256((release / "source.json").read_bytes()).hexdigest(),
                  asset_sha256=sha256(archive.read_bytes()).hexdigest(), asset_bytes=archive.stat().st_size,
                  commit="a"*40, publisher_digest=False, execution=False, recovery_verified=False)
    windows = dict(inventory, target=target.name, files=2, publisher_digest=True,
                   minimum_os=json.loads(raw)["minimum_os"],
                   platform_match={"x64":"same_platform", "arm64":"different_arch"}.get(cpu,"unknown"),
                   manifest_sha256=sha256(raw).hexdigest())
    rows = [dict(version="v1.2.3", directories=[target.name], source_present=True, verified=False)]
    verified_rows = [dict(rows[0], inventories=[windows], source=source,
                          platform_engine={"x64":"same_platform", "arm64":"absent"}.get(cpu,"unknown"))]
    listing(*flags)
    listing(*flags, plain=True)
    readiness(flags[1], verified_rows)
    for directory in (release, target):
        repair = directory / "repair"
        sums = directory / "SHA256SUMS"
        repair.mkdir()
        listing(*flags, code=6)
        sums.write_bytes(b"private_invalid")
        for name in ("index.bin", "index.copy.bin", "recovery.bin"):
            (repair / name).write_bytes(b"private_invalid")
        listing(*flags, code=6)
        for name in ("index.bin", "index.copy.bin", "recovery.bin"):
            (repair / name).unlink()
        repair.rmdir()
        listing(*flags, code=6)
        sums.unlink()
    listing(*flags)
    archive.write_bytes(bytes(source["asset_bytes"]))
    readiness(flags[1], [], code=6)
    listing(*flags, code=6)
    listing()


def windows_fit(root, build, env, snapshot):
    # The signed metadata and two inert GGUF shards come from tests/fit.py.
    fixture = json.loads(Path("tests/contracts/fit-v1.json").read_bytes())
    model_id = json.loads(fixture["model"])["id"]
    vault = root / "fit"
    model = vault / "models/sample/archive"
    (vault / ".reliquary").mkdir(parents=True)
    (model / "files").mkdir(parents=True)
    (vault / ".reliquary/vault.json").write_bytes(fixture["vault"].encode())
    (model / "model.json").write_bytes(fixture["model"].encode())
    (model / "model.json.sig").write_bytes(fixture["sig"].encode())
    for i in (1, 2):
        name = f"model-0000{i}-of-00002.gguf"
        (model / "files" / name).write_bytes(bytes.fromhex(fixture["files"][name]))
    before = snapshot()
    listing = b"2, 8192, 4096\n"
    for alias in ("rlq.exe", "reliquary.exe"):
        def invoke(*args, data=b"", status=0):
            result = subprocess.run([(build / alias).resolve(), "--json", "fit", *args],
                                    cwd=root, env=env, input=data, capture_output=True, timeout=30)
            assert result.returncode == status, (result.returncode, result.stdout[:400])
            assert snapshot() == before
            return json.loads(result.stdout).get("data")
        assert invoke("--list-devices-stdin", data=listing)["devices"][0]["id"] == "nvidia2"
        args = ["--vault", vault, "sample", "--context", "512"]
        for report in (invoke(*args), invoke(*args, "--on", "16GB Mac")):
            row, = report["estimates"]
            assert row["chat_input"] == "unconfirmed" and not report["measured"]
            assert row["weight_files"] == 2 and row["estimate"]["weights_bytes"] == 712
            assert row["estimate"]["context"] == 512
        devices = ["--device-stdin", "nvidia2", "--device-memory", "dedicated"]
        report = invoke(*args, *devices, data=listing)
        assert report["hypothetical"] and report["supplied_device"] == "nvidia2"
        invoke(*args, "--yes", status=2)
        invoke("--remember", "--vault", vault, status=2)

        def open_vault(*flags, status):
            result = subprocess.run([(build / alias).resolve(), "--json", *flags, "open", "--vault", vault],
                                    cwd=root, env=env, stdin=subprocess.DEVNULL, capture_output=True, timeout=30)
            assert result.returncode == status, (alias, status, result.returncode, result.stdout[:300])
            assert snapshot() == before and not (root / "unused").exists()
            response = json.loads(result.stdout)
            assert response["ok"] is (status == 0)
            if status == 2:
                assert response["error"]["code"] == "INVALID_INPUT"
                return
            assert response["action"] == "open"
            if not status:
                return response["data"]
            assert response["error"]["code"] == "NO_VERIFIED_RUNTIME"
            return response["error"]["inspection"]

        def checked(report):
            # Every process samples live RAM. Check that sample and its exact
            # budget independently, then compare all stable report fields.
            assert not report["measured"] and not report["hypothetical"]
            row, = report["estimates"]
            assert row["model_id"] == model_id
            assert row["chat_input"] == "unconfirmed" and row["weight_files"] == 2
            hardware = report["hardware"]
            total = hardware["total_bytes"]
            available = hardware.pop("available_bytes")
            assert 0 <= available <= total and total > 0
            budget = min(available, max(0, total - max(2 << 30, (total + 9) // 10)))
            estimate = row["estimate"]
            assert estimate.pop("usable_system_bytes") == budget and estimate["usable_graphics_bytes"] == 0
            minimum = estimate["minimum_bytes"]
            assert estimate.pop("shortfall_bytes") == max(0, minimum - budget)
            assert estimate.pop("rating") == ("too_large" if budget < minimum else "system")
            # A memory-pressure change can also alter the smaller context suggestion.
            per_token = 2 * 8 * 128 * 4  # two layers, eight KV heads, F16 key and value
            assert estimate["kv_bytes"] == estimate["context"] * per_token
            capacity = (budget - (minimum - estimate["kv_bytes"])) // per_token
            assert estimate.pop("shorter_context") == (capacity if 0 < capacity < estimate["context"] else None)
            return report

        expected = checked(invoke("--vault", vault))
        assert checked(open_vault("--dry-run", status=0)) == expected
        assert checked(open_vault(status=6)) == expected
        # The launcher uses plain open. Its full ID must also select that copy
        # by itself, without a profile or a verified runtime.
        for command, status in [(("open",), 6), (("open", "--dry-run"), 0),
                                (("fit", model_id), 0)]:
            result = subprocess.run([(build / alias).resolve(), "--plain", *command, "--vault", vault],
                                    cwd=root, env=env, stdin=subprocess.DEVNULL, capture_output=True, timeout=30)
            assert result.returncode == status, (alias, command, result.returncode)
            assert snapshot() == before and not (root / "unused").exists()
            output = result.stderr if status else result.stdout
            assert output.splitlines().count(f"Model ID  {model_id}".encode()) == 1
            assert b"The model identity is unconfirmed." in output
            assert b"Memory estimates only. No model was run or timed." in output
            if command[0] == "open":
                assert b"Chat is unavailable. No model was started." in output
                assert (b"NO_VERIFIED_RUNTIME" in output) == (status == 6)
                assert b"rlq open --vault DRIVE --dry-run --verify-key KEY --offline" in output
        for flags in [("--yes",), ("--permanently",), ("--yes", "--apply-plan", "missing.json"),
                      ("--kit", root / "absent", "--kit-key", "invalid")]:
            open_vault(*flags, status=2)


def windows_full_checks(root, build, env, snapshot, status, fault):
    vault = root / "vault"
    for alias in ("rlq.exe", "reliquary.exe"):
        def check(*args, code=status):
            before = snapshot()
            result = subprocess.run([(build / alias).resolve(), "--vault", vault, "--json",
                                     "check", "--no-repair", *args], cwd=root, env=env,
                                    capture_output=True, stdin=subprocess.DEVNULL, timeout=30)
            assert result.returncode == code, (args, result.returncode, result.stdout[:400])
            assert snapshot() == before and b"private_" not in result.stdout + result.stderr
            response = json.loads(result.stdout)
            assert not response["ok"] and response["action"] == "check"
            return response["error"]

        error = check()
        assert error["code"] == fault
        if status == 3:
            assert "inspection" not in error
            continue
        row, = error["inspection"]["checks"]
        assert row == check("sample")["inspection"]
        assert row == check(row["model"]["id"])["inspection"]
        assert not row["intact"] and not row["model"]["confirmed"] and not row["repair_candidate"]
        assert row["integrity_matches"] == (status == 4)
        if status == 4:
            for flag in ("--yes", "--dry-run", "--permanently"):
                check(flag, code=2)
        else:
            assert row["damaged_blocks"] == 1 and row["repair_blocks_damaged"] == 2


def conflicting_file_digest(root, run):
    # Detached signature from a disposable test signer. Keep the real block
    # index and parity, but sign a contradictory SHA-256 for the final file.
    model, proof = sample(root)
    key = "M8mciKdLnFsQXyf39LowujbTAhgoBvINuoZjfpcicyQ="
    signature = (b"expaQdihD2mxHzd212S8aKR5FNCm5isUbw0laxTzukPy"
                 b"l/ZeD9tV4Ess27ds02ic+cGgKRUuy7pDCPt9ldplAg==")
    record = json.loads((proof / "model.json").read_bytes())
    sums = b"0" * 64 + b"  files/payload\n"
    record["files"][0]["sha256"] = "0" * 64
    record["content_id"] = sha256(sums).hexdigest()
    raw = json.dumps(record, sort_keys=True, separators=(",", ":")).encode()
    for folder in (proof, model):
        (folder / "model.json").write_bytes(raw)
        (folder / "model.json.sig").write_bytes(signature)
        (folder / "SHA256SUMS").write_bytes(sums)
    (model / "repair/model.json.copy").write_bytes(raw)
    (model / "repair/model.json.sig.copy").write_bytes(signature)
    (model / "files/payload").write_bytes(bytes(65536))
    identity = json.loads((proof / "identity.json").read_bytes())
    identity["public_key"] = "ed25519:" + key
    identity["pin"].update(record=sha256(raw).hexdigest(), content=record["content_id"],
                           fingerprint=sha256(b64decode(key)).hexdigest())
    evidence = json.dumps(identity, sort_keys=True, separators=(",", ":")).encode()
    (proof / "identity.json").write_bytes(evidence)
    args = ["verify", model, "--evidence", proof, "--identity-sha256", sha256(evidence).hexdigest()]
    scan = run(*args, code=6)["inspection"]
    assert not scan["altered"] and scan["damaged_blocks"] == 1 and scan["deficit"] == 0
    trial = run(*args, "--test-recovery", code=6)
    assert trial["code"] == "DAMAGED" and "inspection" not in trial


def donor_checks(root, run):
    model, proof = sample(root)
    left = shutil.copytree(model, root / "private_left")
    right = shutil.copytree(model, root / "private_right")
    args = [model, "--evidence", proof, "--identity-sha256", IDENTITY]

    def coverage(primary, *donors, missing=0, plain=False):
        flags = [flag for donor in donors for flag in ("--from", donor)]
        status = 0 if primary["intact"] else 6
        result = run("verify", *args, *flags, code=status)
        if status:
            assert result["code"] == "DAMAGED"
            result = result["inspection"]
        windows = [dict(window=0, blocks=missing)] if missing else []
        assert result == dict(primary, donor_coverage=dict(
            donors=len(donors), missing_blocks=missing, deficit_windows=windows))
        trial = run("verify", *args, *flags, "--test-recovery", code=status)
        if status:
            assert trial["code"] == "DAMAGED"
            trial = trial["inspection"]
        assert trial == dict(result, recovery_test=dict(
            blocks_verified=not missing, reconstructed_blocks=None if missing else 0))
        if plain:
            text = run("verify", *args, *flags, code=status, plain=True)
            assert f"Donor copies checked  {len(donors)}".encode() in text
            assert f"Missing blocks after combining copies  {missing}".encode() in text
            assert b"Coverage is an estimate. No files were repaired." in text
            assert b"private_" not in text
            if status:
                assert b"Additional distinct blocks needed  2" in text
                assert b"Window 0  Missing blocks 2" in text
                assert (b"Window 0  Missing blocks 1" in text) == (missing == 1)

    def refused(*selection, code=2):
        error = run("verify", *selection, code=code)
        assert "inspection" not in error and "private_" not in json.dumps(error)

    clean = run("verify", *args)
    assert clean["intact"] and "donor_coverage" not in clean
    vault = root / "vault"
    model_id = clean["pin"]["model"]
    selected = [model_id, "--vault", vault, *args[1:]]
    assert run("verify", *selected) == clean
    assert run("verify", *selected, plain=True) == run("verify", *args, plain=True)
    # Select a separate vault by the signed UUID even at a different location.
    backup = shutil.copytree(vault, root / "private_backup")
    moved = backup / "models/other/moved"
    moved.parent.mkdir()
    (backup / model.relative_to(vault)).rename(moved)
    descriptor = backup / ".reliquary/vault.json"
    descriptor.write_bytes(descriptor.read_bytes().replace(
        clean["pin"]["vault"].encode(), b"01957efe-3b88-7111-8a4e-5a439f1d5181"))
    peer = ["--from-vault", backup]
    assert run("verify", *selected, *peer) == run("verify", *selected, "--from", moved)
    refused(*args, *peer)
    refused(*selected, "--from-vault", vault)
    refused(*selected, *peer, *peer)
    refused(*selected, *peer, "--from", moved)
    refused(*selected, *peer, "--from-vault", moved)
    refused(*selected, "--from-vault", backup.name)
    refused(*selected, *peer, *(flag for n in range(32) for flag in ("--from", root / str(n))))
    refused(*selected, *peer, "--yes")
    run("restore", *selected, *peer, "--to", root / "unwanted", code=2)
    original = descriptor.read_bytes()
    signer = json.loads(original)["public_key"]
    wrong = json.loads(Path("tests/contracts/kit-v1.json").read_bytes())["key"]
    assert signer != wrong
    descriptor.write_bytes(original.replace(signer.encode(), wrong.encode()))
    refused(*selected, *peer, code=6)
    descriptor.write_bytes(original)
    moved.rename(backup / "missing")
    refused(*selected, *peer, code=3)
    (backup / "missing").rename(moved)
    ambiguous = shutil.copytree(moved, moved.parent / "duplicate")
    refused(*selected, *peer, code=6)
    shutil.rmtree(ambiguous)
    replica = moved / "repair/model.json.sig.copy"
    original = replica.read_bytes()
    replica.write_bytes(b"broken")
    refused(*selected, *peer, code=6)
    replica.write_bytes(original)
    refused(model_id, "--vault", vault)
    refused(model_id, "--vault", vault, "--evidence", proof)
    for invalid in ("sample", model, model_id.upper(), model_id[:8]):
        refused(invalid, *selected[1:])
    refused(clean["pin"]["vault"], *selected[1:], code=3)
    refused(*selected[:-1], "0" * 64, code=6)
    refused(*selected, "--from", model)
    inside = shutil.copytree(proof, vault / "evidence")
    refused(model_id, "--vault", vault, "--evidence", inside, "--identity-sha256", IDENTITY)
    refused(*selected, "--yes")
    run("restore", *selected, "--to", root / "unwanted", code=2)
    # A second link in the catalogue to the same model UUID is ambiguous.
    duplicate = shutil.copytree(model, model.parent / "duplicate")
    refused(*selected, code=6)
    shutil.rmtree(duplicate)
    # A changed vault UUID must not be authenticated by the original export.
    descriptor = vault / ".reliquary/vault.json"
    before = descriptor.read_bytes()
    descriptor.write_bytes(before.replace(clean["pin"]["vault"].encode(), model_id.encode()))
    refused(*selected, code=6)
    descriptor.write_bytes(before)
    assert run("verify", *args, "--test-recovery") == dict(
        clean, recovery_test=dict(blocks_verified=True, reconstructed_blocks=0))
    refused(model, "--test-recovery")
    refused(model, "--evidence", proof, "--test-recovery")
    refused(*args[:-1], "0" * 64, "--test-recovery", code=6)
    run("restore", *args, "--test-recovery", "--to", root / "unwanted", code=2)
    coverage(clean, left, plain=True)
    # Even when the primary has no shortage, do not accept a donor with
    # conflicting or missing signed metadata.
    signature = left / "repair/model.json.sig.copy"
    saved = signature.read_bytes()
    signature.write_bytes(b"other")
    refused(*args, "--test-recovery", "--from", left, code=6)
    refused(*args, "--from", left, code=6)
    signature.unlink()
    refused(*args, "--from", left, code=6)
    signature.write_bytes(saved)
    refused(model, "--from", left)
    refused(model, "--evidence", proof, "--from", left)
    refused(*args[:-1], "invalid", "--from", left)
    refused(*args[:-1], "0" * 64, "--from", left, code=6)
    for bad in (model, model.parent, model / "files", proof, left.name, left / ".." / right.name):
        refused(*args, "--from", bad)
    for duplicate in (left, left / "repair"):
        refused(*args, "--from", left, "--from", duplicate)
    for flags in (["--yes"], ["--dry-run"], ["--to", root / "unwanted"]):
        refused(*args, "--from", left, *flags)
    refused(*args, *(flag for n in range(33) for flag in ("--from", root / str(n))))

    # Neither donor alone supplies both missing positions. Duplicate good
    # positions in different folders must not count as distinct blocks.
    for folder in (model, left, right):
        (folder / "repair/recovery.bin").write_bytes(b"x" * 131072)
    (model / "files/payload").write_bytes(b"x" * 65537)
    (left / "files/payload").write_bytes(bytes(65536) + b"x")
    (right / "files/payload").write_bytes(b"x" * 65536 + bytes(1))
    shutil.copyfile(left / "files/payload", moved / "files/payload")
    shutil.copyfile(left / "repair/recovery.bin", moved / "repair/recovery.bin")
    second = shutil.copytree(vault, root / "private_second")
    shutil.copyfile(right / "files/payload", second / model.relative_to(vault) / "files/payload")
    for flags in ([], ["--test-recovery"]):
        assert run("verify", *selected, *peer, *flags, code=6) == run(
            "verify", *selected, "--from", left, *flags, code=6)
        complete = run("verify", *selected, "--from", left, "--from", right, *flags, code=6)
        for extra in (["--from", right], ["--from-vault", second]):
            assert run("verify", *selected, *peer, *extra, *flags, code=6) == complete
    assert run("verify", *selected, *peer, code=6, plain=True) == run(
        "verify", *selected, "--from", left, code=6, plain=True)
    same = shutil.copytree(left, root / "private_same")
    damaged = run("verify", *args, code=6)["inspection"]
    assert run("verify", *selected, code=6)["inspection"] == damaged
    for flags in [[], ["--test-recovery"]]:
        copies = ["--from", left, "--from", right, *flags]
        assert run("verify", *selected, *copies, code=6) == run("verify", *args, *copies, code=6)
    assert damaged["deficit"] == damaged["damaged_blocks"] == 2
    blocked = run("verify", *args, "--test-recovery", code=6)
    assert blocked["inspection"] == dict(
        damaged, recovery_test=dict(blocks_verified=False, reconstructed_blocks=None))
    assert b"Not enough distinct blocks" in run(
        "verify", *args, "--test-recovery", plain=True, code=6)
    coverage(damaged, left, missing=1, plain=True)
    coverage(damaged, right, missing=1)
    coverage(damaged, left, same, missing=1)
    coverage(damaged, left, right, plain=True)
    coverage(damaged, right, left)

    # The donor supplies one intact data block and one intact parity block.
    # Only decoding can recover the final one-byte tail.
    parity = left / "repair/recovery.bin"
    broken = parity.read_bytes()
    parity.write_bytes(bytes(65536) + broken[65536:])
    trial = run("verify", *args, "--from", left, "--test-recovery", code=6)
    assert trial["code"] == "DAMAGED"
    assert trial["inspection"] == dict(
        damaged, donor_coverage=dict(donors=1, missing_blocks=0, deficit_windows=[]),
        recovery_test=dict(blocks_verified=True, reconstructed_blocks=1))
    shutil.copyfile(parity, moved / "repair/recovery.bin")
    assert run("verify", *selected, *peer, "--test-recovery", code=6) == trial
    parity.write_bytes(broken)

    # Simulate a separately pinned index-free export. Only the last donor's
    # backup index survives. Its presence must not upgrade the primary report.
    (proof / "index.bin").unlink()
    identity = proof / "identity.json"
    record = json.loads(identity.read_bytes())
    record["export_files"]["with_index"] = False
    identity.write_bytes(json.dumps(record, sort_keys=True, separators=(",", ":")).encode())
    args[-1] = sha256(identity.read_bytes()).hexdigest()
    for folder in (model, left, right):
        (folder / "repair/index.bin").write_bytes(b"bad")
        if folder != right:
            (folder / "repair/index.copy.bin").write_bytes(b"bad")
    unindexed = run("verify", *args, code=6)["inspection"]
    assert unindexed["deficit"] is None and not unindexed["external_index"]
    assert run("verify", model_id, "--vault", vault, *args[1:], code=6)["inspection"] == unindexed
    coverage(unindexed, left, right)
    refused(*args, "--test-recovery", "--from", left, code=6)
    refused(*args, "--from", left, code=6)
    (proof / "model.json.sig").write_bytes(b"broken")
    refused(*args, "--from", right, code=6)


def estimate_checks(run, proof, model):
    estimate = ["estimate", proof, "--identity-sha256", IDENTITY]
    for unit in (4096, 65536):
        args = [*estimate, "--allocation-unit", str(unit), "--offline"]
        peak = 7 * unit + ((65537 + unit - 1) // unit) * unit + 131072 + (64 << 20)
        assert run(*args) == dict(
            reference_matches=True, allocation_unit=unit, payload_bytes=65537,
            peak_bytes=peak, reserve_bytes=2 << 30, required_bytes=peak + (2 << 30),
            advisory_only=True, destination_checked=False, recoverability_checked=False)
        plain = run(*args, plain=True)
        assert b"Estimate only" in plain and b"recoverability" in plain
        assert b"supplied SHA-256" in plain
        for value in (unit, 65537, peak, 2 << 30, peak + (2 << 30)):
            assert f"{value} bytes".encode() in plain
        assert str(proof).encode() not in plain and IDENTITY.encode() not in plain
    allocation = ["--allocation-unit", "4096"]
    for extra in [["--yes"], ["--dry-run"], ["--to", model], ["--from", model],
                  ["--vault", proof], ["--evidence", proof], ["--test-recovery"],
                  ["--apply-plan", model, "--yes"], ["--plain"], allocation]:
        run(*estimate, *allocation, *extra, code=2)
    for unit in ("0", "01024", "+512", "-256", "4KiB",
                 "18446744073709551615", "18446744073709551616"):
        run(*estimate, "--allocation-unit", unit, code=2)
    run(*estimate, code=2)
    run("estimate", proof, *allocation, code=2)
    run("estimate", "proof", "--identity-sha256", IDENTITY, *allocation, code=2)
    run("estimate", proof, "--identity-sha256", IDENTITY.upper(), *allocation, code=2)
    run("estimate", proof, "--identity-sha256", "0"*64, *allocation, code=6)
    for verb in ("verify", "restore"):
        run(verb, model, "--evidence", proof, "--identity-sha256", IDENTITY,
            *allocation, code=2)
    help_text = run("--help", plain=True)
    assert b"rlq-recover estimate" in help_text and b"--allocation-unit" in help_text


def exercise(root, build):
    model, proof = sample(root)
    binary = "rlq-recover.exe" if os.name == "nt" else "rlq-recover"
    kit = root / binary
    shutil.copy(build / binary, kit)
    env = {k: os.environ[k] for k in ["SystemRoot", "WINDIR"] if k in os.environ}
    env.update(HOME=str(root), RELIQUARY_HOME=str(root / "unused"), RELIQUARY_OFFLINE="1")

    def snapshot():
        return {p: (p.stat().st_mtime_ns, p.stat().st_size) for p in root.rglob("*")}

    def run(*args, code=0, plain=False):
        before = snapshot()
        result = subprocess.run([kit, "--plain" if plain else "--json", *args], cwd=root, env=env,
                                capture_output=True, stdin=subprocess.DEVNULL, timeout=30)
        assert snapshot() == before, "verification changed the sample or created local state"
        assert result.returncode == code, (result.returncode, result.stdout[:500], result.stderr[:200])
        if plain:
            return result.stderr if code else result.stdout
        envelope = json.loads(result.stdout)
        if args[0] == "estimate" and not code:
            assert envelope["schema"] == 1 and envelope["ok"] is True
            assert envelope["action"] == "recovery.estimate"
            assert "Estimate only" in envelope["warnings"][0]
        return envelope["error" if code else "data"]

    estimate_checks(run, proof, model)
    unknown = run("verify", model, code=4)["inspection"]
    assert unknown["integrity_matches"] and not unknown["identity_confirmed"] and not unknown["intact"]
    args = [model, "--evidence", proof, "--identity-sha256", IDENTITY]
    clean = run("verify", *args)
    assert clean["intact"] and clean["identity_sha256"] == IDENTITY and clean["pin"] == unknown["pin"]
    for report in (clean, unknown):
        assert report["repair_blocks_damaged"] == report["deficit"] == 0
        assert report["deficit_windows"] == []
    run("verify", *args[:-1], "0"*64, code=6)
    if os.name == "nt":
        windows_fit(root, build, env, snapshot)
        windows_kits(root, build, env, snapshot)
        windows_engines(root, build, env, snapshot)
        journal = root / "vault/.reliquary/journal"
        journal.mkdir()
        (journal / "2026-01.jsonl").write_bytes(b"private_fragment")
        (journal / "2026-02.jsonl").write_bytes(b"private_line\n")
        windows_full_checks(root, build, env, snapshot, 4, "IDENTITY_UNCONFIRMED")
        hidden = root / "detached"
        model.parent.rename(hidden)
        windows_full_checks(root, build, env, snapshot, 3, "NOT_FOUND")
        hidden.rename(model.parent)
        blocked = run("restore", *args, "--to", root / "new", "--yes", code=2)
        assert blocked["code"] == "UNSUPPORTED"
        before = snapshot()
        for alias in ("rlq.exe", "reliquary.exe"):
            command = [(build / alias).resolve(), "--vault", root / "vault", "--json", "list"]
            for flags, code in [([], 5), (["--offline"], 5), (["--yes"], 2),
                                (["--use-hf-token"], 2), (["--dry-run"], 2)]:
                lookup = subprocess.run([command[0], "--json", "save", "qwen", *flags],
                                        cwd=root, env=dict(env, HF_TOKEN="unused-sentinel"),
                                        capture_output=True, stdin=subprocess.DEVNULL, timeout=30)
                assert lookup.returncode == code and b"unused-sentinel" not in lookup.stdout + lookup.stderr
                assert json.loads(lookup.stdout)["action"] == "search"
            result = subprocess.run([*command, "sample"], cwd=root, env=env, capture_output=True,
                                    stdin=subprocess.DEVNULL, timeout=30, check=True)
            data = json.loads(result.stdout)["data"]
            assert data["journal"] == dict(incomplete=False, torn=1, invalid=1)
            assert data["staging"] == dict(incomplete=True, folders=0, files=0)
            assert b"private_" not in result.stdout + result.stderr
            plain = subprocess.run([command[0], "--vault", root / "vault", "--plain", "list"],
                                   cwd=root, env=env, capture_output=True, check=True, timeout=30)
            assert b"incomplete final line" in plain.stdout and b"invalid record" in plain.stdout
            assert b"could not check the staging area" in plain.stdout
            assert b"Top-level folders in staging" not in plain.stdout
            assert b"private_" not in plain.stdout + plain.stderr
            record, = data["models"]
            assert data["metadata_only"] and not record["confirmed"]
            assert record["id"] == clean["pin"]["model"]
            assert data["unconfirmed_fingerprint"] == clean["pin"]["fingerprint"]
            assert not data["protection"]
            assert data["evidence"] == {record["id"]: dict(
                files=1, matched=0, missing=2, purpose="archive", incomplete_chat=False)}
            assert b"Signed records only" in plain.stdout
            assert b"Publisher checks at save time  0/1" in plain.stdout
            assert b"Missing items recorded at save time  2" in plain.stdout
            drill = [*command[:-1], "check", "--drill"]
            for flags, code in [([], 6), (["--yes"], 2), (["--dry-run"], 2),
                                (["--verify-key", "invalid"], 2)]:
                proc = subprocess.run([*drill, *flags], cwd=root, env={k:v for k,v in env.items()
                                      if k != "RELIQUARY_OFFLINE"}, capture_output=True,
                                      stdin=subprocess.DEVNULL, timeout=30)
                assert proc.returncode == code, (flags, proc.returncode)
                if not flags:
                    report = json.loads(proc.stdout)
                    assert report["action"] == "check.drill" and not report["ok"]
                    assert report["error"]["code"] == "DRILL_INCOMPLETE"
                    scan = report["error"]["inspection"]
                    assert scan["offline"] and not scan["isolation_verified"] and not scan["capability_passes"]
                    assert scan["outcomes"] == [dict(model_id=record["id"], status="identity_unconfirmed",
                                                      execution=False, history=False)]
            quick = [*command[:-1], "check", "sample", "--quick"]
            result = subprocess.run(quick, cwd=root, env=env, capture_output=True,
                                    stdin=subprocess.DEVNULL, timeout=30, check=True)
            q = json.loads(result.stdout)["data"]
            assert q["quick"] and q["complete"] and q["status"] == "unconfirmed"
            assert q["unchanged"] is None and q["last_full"] is None and not q["model"]["confirmed"]
            for flag in ("--yes", "--no-repair"):
                refused = subprocess.run([*quick, flag], cwd=root, env=env, capture_output=True,
                                         stdin=subprocess.DEVNULL, timeout=30)
                assert refused.returncode == 2
            check = subprocess.run([*command[:-1], "check", record["id"], "--no-repair"],
                                   cwd=root, env=env, capture_output=True,
                                   stdin=subprocess.DEVNULL, timeout=30)
            assert check.returncode == 4, check.stdout[:400]
            status = json.loads(check.stdout)["error"]
            assert status["code"] == "IDENTITY_UNCONFIRMED"
            inspection = status["inspection"]
            assert inspection["integrity_matches"] and not inspection["intact"]
            assert inspection["record_sha256"] == clean["pin"]["record"]
            refused = subprocess.run([*command, "--yes"], cwd=root, env=env, capture_output=True,
                                     stdin=subprocess.DEVNULL, timeout=30)
            assert refused.returncode == 2
        assert snapshot() == before
        staging = root / "vault/.reliquary/staging"
        staging.mkdir()
        for folders, files in [(0, 0), (2, 1)]:
            if folders:
                (staging / "private_first").mkdir()
                (staging / "private_second/nested").mkdir(parents=True)
                (staging / "private_second/nested/private_inner").write_bytes(b"private_inner_data")
                (staging / "private_file").write_bytes(b"private_payload")
            before = snapshot()
            for alias in ("rlq.exe", "reliquary.exe"):
                args_list = [(build / alias).resolve(), "--vault", root / "vault"]
                for mode in ("--json", "--plain"):
                    proc = subprocess.run([*args_list, mode, "list"], cwd=root, env=env,
                                          stdin=subprocess.DEVNULL, capture_output=True,
                                          timeout=30, check=True)
                    assert b"private_" not in proc.stdout + proc.stderr
                    if mode == "--json":
                        view = json.loads(proc.stdout)["data"]
                        assert view["staging"] == dict(incomplete=False, folders=folders, files=files)
                    else:
                        assert b"could not check the staging area" not in proc.stdout
                        if folders:
                            assert b"Top-level folders in staging  2" in proc.stdout
                            assert b"Top-level files in staging  1" in proc.stdout
                            assert b"Review the original job before cleaning up" in proc.stdout
                        else:
                            assert b"in staging" not in proc.stdout
                    assert snapshot() == before
    payload = model / "files/payload"
    link = root / "alias"
    os.link(payload, link)
    run("verify", *args, code=6)
    link.unlink()
    assert run("verify", *args)["intact"]
    payload.write_bytes(bytes(65536) + b"x")
    recovery = model / "repair/recovery.bin"
    recovery.write_bytes(bytes([1]) * 131072)

    def shortage(*selection):
        row = run("verify", *selection, code=6)["inspection"]
        assert row["damaged_blocks"] == row["deficit"] == 1
        assert row["repair_blocks_damaged"] == 2
        assert row["deficit_windows"] == [dict(window=0, blocks=1)]
        plain = run("verify", *selection, code=6, plain=True)
        assert b"Damaged recovery blocks  2" in plain
        assert b"Additional distinct blocks needed  1" in plain
        assert b"Window 0  Missing blocks 1" in plain

    shortage(model)
    if os.name == "nt":
        windows_full_checks(root, build, env, snapshot, 6, "DAMAGED")
    for name in ["index.bin", "index.copy.bin"]:
        (model / "repair" / name).write_bytes(b"broken")
    shortage(*args)
    unindexed = run("verify", model, code=6)["inspection"]
    assert all(unindexed[k] is None for k in
               ("deficit", "deficit_windows", "damaged_blocks", "repair_blocks_damaged"))
    assert b"Damaged recovery blocks" not in run("verify", model, code=6, plain=True)
    recovery.write_bytes(bytes(131072))
    if os.name == "nt":
        before = snapshot()
        for alias in ("rlq.exe", "reliquary.exe"):
            result = subprocess.run([(build / alias).resolve(), "--vault", root / "vault",
                                     "--json", "check", "sample", "--quick"],
                                    cwd=root, env=env, capture_output=True,
                                    stdin=subprocess.DEVNULL, timeout=30)
            assert result.returncode == 6, result.stdout[:400]
            failure = json.loads(result.stdout)["error"]
            assert failure["code"] == "CHECK_INCOMPLETE"
            assert failure["inspection"]["status"] == "changed"
            assert not failure["inspection"]["complete"]
            result = subprocess.run([(build / alias).resolve(), "--vault", root / "vault",
                                     "--json", "check", "--drill"], cwd=root, env=env,
                                    capture_output=True, stdin=subprocess.DEVNULL, timeout=30)
            assert result.returncode == 6
            row, = json.loads(result.stdout)["error"]["inspection"]["outcomes"]
            assert row["status"] == "failed_verification"
        assert snapshot() == before
    damage = run("verify", *args, code=6)["inspection"]
    assert not damage["intact"] and damage["damaged_blocks"] == 1 and damage["deficit"] == 0
    fallback = run("verify", model, code=6)["inspection"]
    assert fallback["damaged_blocks"] is None and not fallback["identity_confirmed"]
    assert fallback["seal_issues"] == damage["seal_issues"] + [
        dict(path="repair/recovery.bin", status="unverified")
    ]
    assert len(damage["seal_issues"]) == 2
    assert fallback["affected_files"] == damage["affected_files"] == [
        dict(path="files/payload", expected_bytes=65537, actual_bytes=65537, reason="changed")
    ]
    assert damage["external_index"] and damage["index_valid"] == [False, False]
    trial = run("verify", *args, "--test-recovery", code=6)
    assert trial["code"] == "DAMAGED"
    assert run("verify", clean["pin"]["model"], "--vault", root / "vault",
               *args[1:], "--test-recovery", code=6) == trial
    assert trial["inspection"] == dict(
        damage, recovery_test=dict(blocks_verified=True, reconstructed_blocks=1))
    text = run("verify", *args, "--test-recovery", plain=True, code=6)
    assert b"Blocks reconstructed in memory  1" in text and b"No files were written" in text
    payload.write_bytes(bytes(65537))
    for name in ["index.bin", "index.copy.bin"]:
        shutil.copyfile(proof / "index.bin", model / "repair" / name)
    assert run("verify", *args)["intact"]
    (proof / "model.json.sig").write_bytes(b"broken")
    assert "inspection" not in run("verify", *args, code=6)
    run("estimate", proof, "--identity-sha256", IDENTITY, "--allocation-unit", "4096", code=6)
    conflicting_file_digest(root / "conflict", run)
    donor_checks(root / "donors", run)
    print("Standalone v1 identity, link refusal, external index and read-only donor checks passed")


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Run with assertions enabled")
    parser = argparse.ArgumentParser()
    parser.add_argument("--build", type=Path, default=Path("target/debug"))
    with tempfile.TemporaryDirectory(dir=os.getenv("RUNNER_TEMP")) as temp:
        exercise(Path(temp).resolve(), parser.parse_args().build)
