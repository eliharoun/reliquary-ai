"""Exercise only disposable vaults through the desktop protocol."""

import hashlib
import json
import os
import platform
import shutil
from pathlib import Path
import subprocess
import tempfile

worker = "target/debug/examples/gallery"
with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp).resolve()
    with subprocess.Popen(
        [worker],
        env={**os.environ, "RELIQUARY_HOME": str(root / "home")},
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        text=True,
    ) as process:

        def send(op, error=None, *, client=process, **fields):
            if op == "organize":
                fields = dict(revision=fields.pop("revision"), change=fields)
            print(json.dumps(dict(op=op, **fields)), file=client.stdin, flush=True)
            while True:
                reply = json.loads(client.stdout.readline())
                if op in ("compare", "comparerun"):
                    assert "event" not in reply
                    assert all(x not in json.dumps(reply) for x in (
                        "private-sentinel", "comparison.yaml", model, willow, gguf_id, content, str(root)
                    ))
                if "event" not in reply:
                    assert reply.get("error") == error, (op, reply.get("error"), error)
                    return reply.get("result")

        def approve(plan):
            assert (
                plan["caller"] == "desktop" and plan["offline"] and not plan["network"]
            )
            return send("approve", hash=plan["plan_hash"])

        initial_listing = send("list")
        assert initial_listing["drives"] == [] and not (root / "home").exists()
        for action in ("rememberfit", "clearfit", "preferences"):
            send(action, error="NOT_FOUND")
        send("chathistory", choice="on", error="NOT_FOUND")
        send("gatewayport", choice="9100", error="NOT_FOUND")
        send("gatewayidle", choice="30", error="NOT_FOUND")
        assert not (root / "home").exists()
        travel = dict(folder=str(root), name="Travel")
        plan = send("create", **travel)
        send("cancel")
        send("approve", hash=plan["plan_hash"], error="PLAN_USED")
        send("create", **travel)
        send("approve", hash="changed", error="PLAN_CHANGED")
        assert not (root / "Travel").exists()
        approve(send("create", **travel))
        source = root / "source"
        source.mkdir()
        file = source / "weights.bin"
        file.write_bytes(b"one")
        save = dict(folder=str(source), name="cedar")
        drive = send("list")["collection"]["id"]
        plan = send("save", **save)
        file.write_bytes(b"two")
        send("approve", hash=plan["plan_hash"], error="PLAN_CHANGED")
        plan = send("save", **save)
        approve(plan)
        send("approve", hash=plan["plan_hash"], error="PLAN_USED")
        data = send("list", drive=drive)["collection"]
        assert data["groups"][0]["at_risk"]
        model = data["models"][0]["id"]
        assert not send("inspect", model=model)["issue"]
        send("inspectall", drive=model, error="PLAN_CHANGED")
        send("inspectall", drive=drive, model=model, error="INVALID_INPUT")
        assert send("inspectall", drive=drive) == dict(vault_id=drive, checks=[
            dict(model_id=model, content_id=data["models"][0]["content_id"], status="verified")
        ])
        # Recovery records are a separately approved offline export. Only
        # the native picker supplies the parent. A preview cannot create it.
        records = dict(folder=str(root), model=model)
        send("evidence", **records, to=str(root / "injected"), error="INVALID_INPUT")
        send("evidence", folder=str(root), model="../outside", error="INVALID_INPUT")
        plan = send("evidence", **records)
        dest = Path(plan["destination"])
        assert dest.parent == root and not dest.exists()
        assert plan["evidence_storage"] == "same_volume" and plan["input"]["index"]
        assert plan["disclosure"] and not plan["permanent"] and not plan["trust_change"]
        send("cancel")
        send("approve", hash=plan["plan_hash"], error="PLAN_USED")
        assert not dest.exists()
        plan = send("evidence", **records)
        dest = Path(plan["destination"])
        send("approve", hash=plan["plan_hash"], error="SOURCE_RESTRICTED")
        assert not dest.exists()
        plan = send("evidence", **records)
        send("approve", hash=plan["plan_hash"], confirmation=str(root), error="SOURCE_RESTRICTED")
        plan = send("evidence", **records)
        dest = Path(plan["destination"])
        dest.mkdir(mode=0o700)
        send("approve", hash=plan["plan_hash"], confirmation=str(dest), error="PLAN_CHANGED")
        assert not list(dest.iterdir())
        plan = send("evidence", **records)
        dest = Path(plan["destination"])
        receipt = send("approve", hash=plan["plan_hash"], confirmation=str(dest))
        send("approve", hash=plan["plan_hash"], error="PLAN_USED")
        digest = hashlib.sha256((dest / "identity.json").read_bytes()).hexdigest()
        assert receipt["identity_sha256"] == digest
        assert not list(dest.rglob("weights.bin"))
        for item in plan["files"]:
            raw = (dest / item["path"]).read_bytes()
            assert len(raw) == item["size"] and hashlib.sha256(raw).hexdigest() == item["sha256"]
        before = (root / "home" / "drives.json").read_bytes()
        report = send("verifyrecords", folder=str(dest))
        assert report["pin"]["model"] == model and not report["identity_confirmed"]
        assert report["signature_valid"] and report["identity_sha256"] == digest
        assert send("verifyrecords", folder=str(dest), expected=digest)["reference_matches"]
        send("verifyrecords", folder=str(dest), expected="0" * 64, error="ALTERED")
        assert before == (root / "home" / "drives.json").read_bytes()
        content = data["models"][0]["content_id"]
        spec = send("specs", model=model)
        assert spec["files"][0]["path"] == "files/weights.bin"
        rev = data["organizer"]["revision"]

        def organize(change, **fields):
            global rev
            result = send("organize", change=change, revision=rev, **fields)
            rev = result["revision"]
            return result

        assert (
            organize("label_model", content=content, name="Cedar alias")["model_names"][
                content
            ]
            == "Cedar alias"
        )
        assert (
            organize("label_vault", vault=drive, name="Road")["vault_names"][drive]
            == "Road"
        )
        assert send("list", drive=drive)["drives"][0]["display_name"] == "Road"
        assert not organize("label_model", content=content, name="")["model_names"]
        assert not organize("label_vault", vault=drive, name="")["vault_names"]
        initial = rev
        assert organize("favorite", content=content)["favorites"] == [content]
        send(
            "organize",
            change="favorite",
            content=content,
            revision=initial,
            error="PLAN_CHANGED",
        )
        organize("create", name="Research", content=content)
        assert organize("rename", name="Research", new_name="Reading")[
            "collections"
        ] == {"Reading": [content]}
        assert send("list", drive=drive)["collection"]["organizer"]["collections"] == {
            "Reading": [content]
        }
        send(
            "organize",
            change="create",
            name="Bad\nName",
            revision=rev,
            error="INVALID_INPUT",
        )
        assert not organize("membership", name="Reading", content=content)[
            "collections"
        ]["Reading"]
        assert not organize("delete", name="Reading")["collections"]
        assert not organize("favorite", content=content)["favorites"]
        approve(send("create", folder=str(root), name="Archive"))
        other = next(
            d["id"] for d in send("list", drive=drive)["drives"] if d["id"] != drive
        )
        # The picker can point inside any vault, even one not registered at
        # that path. A disconnected drive's remembered path stays protected
        # when an ordinary folder appears in its place.
        archive = root / "Archive"
        moved = root / "Unregistered"
        archive.rename(moved)
        archive.mkdir(mode=0o700)
        alternate = root / "ARCHIVE"
        alternate.mkdir(mode=0o700, exist_ok=True)
        protected = (root / "home", root / "Travel", moved, moved / "models", archive, alternate)
        before = {p: p.stat().st_mtime_ns for p in root.rglob("*")}
        for parent in protected:
            send("evidence", model=model, folder=str(parent), error="INVALID_INPUT")
        assert before == {p: p.stat().st_mtime_ns for p in root.rglob("*")}
        if not alternate.samefile(archive):
            alternate.rmdir()
        archive.rmdir()
        moved.rename(archive)

        # Keep the picked directory and its inode intact. A newly detected
        # vault ancestor must still invalidate the approved destination.
        incoming = root / "incoming"
        picked = incoming / "exports"
        picked.mkdir(mode=0o700, parents=True)
        plan = send("evidence", folder=str(picked), model=model)
        assert Path(plan["destination"]).parent == picked
        (incoming / ".reliquary").mkdir(mode=0o700)
        grant = dict(hash=plan["plan_hash"], confirmation=plan["destination"])
        send("approve", **grant, error="PLAN_CHANGED")
        send("approve", **grant, error="PLAN_USED")
        assert not list(picked.iterdir())
        send("evidence", folder=str(picked), model=model, error="INVALID_INPUT")

        options = dict(size="250GB", uses="coding,vision", priority="backups")
        before = {p: p.stat().st_mtime_ns for p in root.rglob("*")}
        forecast = send("spaceplan", **options)
        assert forecast["volume"] is None and not forecast["uncovered"]
        assert forecast["copies"][0]["proposed"] and forecast["refresh_required"]
        assert any(
            f["role"] == "projector"
            for row in forecast["recommendations"] if "vision" in row["covers"]
            for f in row["files"]
        )
        checked = send("spaceplan", **options, target=other)
        assert checked["volume"]["same_volume"] and not checked["copies"][0]["proposed"]
        assert checked["volume"]["proposed_bytes"] == 0
        tight = send("spaceplan", size="1GB", uses="writing", priority="models")
        assert tight["uncovered"] == ["writing"] and not tight["new_peak_bytes"]
        send("spaceplan", **options, target=str(root), error="NOT_FOUND")
        send("spaceplan", **options, target=drive, error="INVALID_INPUT")
        send("spaceplan", **options, to=str(root), error="INVALID_INPUT")
        for invalid in [dict(size="4097GB"), dict(priority="any"), dict(uses="other")]:
            send("spaceplan", **{**options, **invalid}, error="INVALID_INPUT")
        assert before == {p: p.stat().st_mtime_ns for p in root.rglob("*")}
        copy = send("copy", model=model, target=other)
        assert copy["backup"]["same_volume"]
        approve(copy)
        report = send("verify", model=model, target=other)
        assert (
            not report["independence_confirmed"] and report["copy_counts"][0]["at_risk"]
        )
        def stored(vault):
            collection = send("list", drive=vault)["collection"]
            assert "capacity" not in collection and "fingerprint" not in collection
            return collection["capacity_saved"]

        def private_fit(plan, action, vault):
            assert plan["input"] == {"action": action}
            assert plan["vault_id"] == vault
            assert plan["destination"] == "RELIQUARY_HOME/drives.json"
            assert not any(plan[k] for k in ("permanent", "network", "disclosure", "execution"))
            receipt = approve(plan)
            for payload in (plan, receipt):
                text = json.dumps(payload)
                assert all(secret not in text for secret in (str(root), "fingerprint", "eligible"))
            send("approve", hash=plan["plan_hash"], error="PLAN_USED")
            return receipt

        assert stored(drive) is False
        catalogue = root / "home" / "drives.json"
        initial = catalogue.read_bytes()
        send("clearfit", error="NOT_FOUND")
        for action in ("rememberfit", "clearfit"):
            for extra in (dict(drive=other), dict(model=model), dict(on="16GB"),
                          dict(capacity={}), dict(context=512), dict(target=other)):
                send(action, **extra, error="INVALID_INPUT")
        pending = send("rememberfit")
        send("cancel")
        send("approve", hash=pending["plan_hash"], error="PLAN_USED")
        assert catalogue.read_bytes() == initial
        assert private_fit(send("rememberfit"), "remember_fit", drive)["newly_fitting"] == []
        assert stored(other) is False and stored(drive) is True
        stale = send("clearfit")
        with subprocess.Popen(
            [worker], env={**os.environ, "RELIQUARY_HOME": str(root / "home")},
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
        ) as peer:
            send("list", drive=other, client=peer)
            second = send("rememberfit", client=peer)
            send("approve", hash=second["plan_hash"], client=peer)
            peer.stdin.close()
            assert peer.wait(timeout=10) == 0
        both = catalogue.read_bytes()
        send("approve", hash=stale["plan_hash"], error="PLAN_CHANGED")
        send("approve", hash=stale["plan_hash"], error="PLAN_USED")
        assert catalogue.read_bytes() == both
        assert stored(other) is True and stored(drive) is True
        pending = send("clearfit")
        send("list", drive=other)
        send("approve", hash=pending["plan_hash"], error="PLAN_USED")
        assert stored(drive) is True
        private_fit(send("clearfit"), "clear_fit", drive)
        assert stored(drive) is False and stored(other) is True
        private_fit(send("clearfit"), "clear_fit", other)
        assert stored(other) is False and stored(drive) is False
        assert "capacity" not in json.loads(catalogue.read_bytes())
        payload = next((root / "Travel").rglob("weights.bin"))
        file.write_bytes(b"another model")
        willow = approve(send("save", folder=str(source), name="willow"))["model_id"]
        # Registration in another profile must not trust the model. Only
        # the selected model can be confirmed from independent evidence.
        fresh = root / "new-profile"
        vault = root / "Travel"
        with subprocess.Popen(
            [worker], env={**os.environ, "RELIQUARY_HOME": str(fresh), "RELIQUARY_OFFLINE": "1"},
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
        ) as peer:
            def local(op, **fields):
                return send(op, client=peer, **fields)

            def identities():
                rows = local("list", drive=drive)["collection"]["models"]
                return {row["id"]: row["confirmed"] for row in rows}

            def unchanged_files():
                return {f: (f.stat().st_ino, f.stat().st_mtime_ns, f.read_bytes())
                        for tree in (vault, dest) for f in tree.rglob("*") if f.is_file()}

            fields = dict(folder=str(dest), model=model, drive=drive, expected=digest)
            local("adopt", **fields, error="NOT_FOUND")
            assert not fresh.exists()
            register = local("register", folder=str(vault))
            local("approve", hash=register["plan_hash"])
            unknown = {model: False, willow: False}
            assert identities() == unknown
            for change, code in [
                (dict(expected=""), "INVALID_INPUT"), (dict(expected="0"*64), "DAMAGED"),
                (dict(model=willow), "DAMAGED"), (dict(model="cedar"), "INVALID_INPUT"),
                (dict(drive=other), "PLAN_CHANGED"), (dict(initialize=True), "INVALID_INPUT"),
                (dict(confirmation=model), "INVALID_INPUT"),
            ]:
                local("adopt", **dict(fields, **change), error=code)
            for confirmation in (None, "", willow):
                proposed = local("adopt", **fields)
                assert proposed["trust_change"] and not proposed["input"]["initialize"]
                assert not any(proposed[k] for k in ("network","execution","permanent","disclosure"))
                assert proposed["adoption"]["content_id"] == content
                local("approve", hash=proposed["plan_hash"], confirmation=confirmation, error="SOURCE_RESTRICTED")
                local("approve", hash=proposed["plan_hash"], confirmation=model, error="PLAN_USED")
            assert identities() == unknown
            proposed = local("adopt", **fields)
            replacement = root / "replacement"
            shutil.copyfile(dest / "identity.json", replacement)
            replacement.chmod(0o600)
            replacement.replace(dest / "identity.json")
            local("approve", hash=proposed["plan_hash"], confirmation=model, error="PLAN_CHANGED")
            assert identities() == unknown
            initial_files = unchanged_files()
            proposed = local("adopt", **fields)
            answer = local("approve", hash=proposed["plan_hash"], confirmation=model)
            assert answer["model_id"] == model and answer["vault_id"] == drive
            local("approve", hash=proposed["plan_hash"], confirmation=model, error="PLAN_USED")
            assert identities() == {model: True, willow: False}
            local("adopt", **fields, error="PLAN_CHANGED")
            assert unchanged_files() == initial_files
            peer.stdin.close()
            assert peer.wait(timeout=10) == 0
        send("copyall", target=other, model=model, error="INVALID_INPUT")
        send("verifyall", target=drive, error="INVALID_INPUT")
        batch = send("copyall", target=other)
        assert sorted(i["backup"]["mode"] for i in batch["batch"]) == ["create", "verified"]
        assert all(i["backup"]["same_volume"] for i in batch["batch"])
        send("cancel")
        send("approve", hash=batch["plan_hash"], error="PLAN_USED")
        def states():
            return sorted(i["backup"] for i in send("verifyall", target=other)["backup_checks"])
        assert states() == ["missing", "verified"]
        approve(send("copyall", target=other))
        assert states() == ["verified", "verified"]
        folder = payload.parent.parent
        indexes = [folder / "repair" / name for name in ("index.bin", "index.copy.bin")]
        saved = [path.read_bytes() for path in indexes]
        for path in indexes:
            path.write_bytes(b"invalid")
        report = send("inspectall", drive=drive)
        assert {item["model_id"]: item["status"] for item in report["checks"]} == {
            model:"damaged", willow:"verified"}
        scan = send("inspect", model=model)["scan"]
        assert scan["damaged_blocks"] is None and scan["missing_blocks"] is None
        assert scan["repair_blocks_damaged"] is None and scan["repair_candidate"]
        assert scan["seal_issues"] == [
            dict(path="repair/index.bin", status="failed"),
            dict(path="repair/index.copy.bin", status="failed"),
            dict(path="repair/recovery.bin", status="unverified"),
        ]
        payload.write_bytes(b"bad")
        reports = root / "reports"
        reports.mkdir(mode=0o700)

        def save_drill(snapshot):
            preview = send("drillexport", folder=str(reports))
            assert preview["report"] == snapshot
            assert send("drillsave", hash=preview["hash"])["saved"]
            bundle = reports / preview["folder"]
            assert json.loads((bundle / "report.json").read_bytes())["report"] == snapshot
            summary = (bundle / "report.txt").read_text()
            for item in snapshot["outcomes"]:
                assert item["model_id"] in summary and item["status"] in summary

        mixed = send("drill")
        save_drill(mixed)
        assert sorted(row["status"] for row in mixed["outcomes"]) == [
            "archive_only", "failed_verification"
        ]
        assert payload.read_bytes() == b"bad"
        scan = send("inspect", model=model)["scan"]
        assert (
            not scan["repair_candidate"]
            and scan["affected_files"][0]["reason"] == "changed"
        )
        payload.write_bytes(b"two")
        for path, original in zip(indexes, saved):
            path.write_bytes(original)
        assert not send("inspect", model=model)["scan"]["seal_issues"]
        for value, reason in (
            (None, "missing"),
            (b"x", "short"),
            (b"two!", "long"),
            (b"bad", "changed"),
        ):
            if value is None:
                payload.unlink()
            else:
                payload.write_bytes(value)
                payload.chmod(0o600)
            result = send("inspect", model=model)
            assert result["issue"] == "DAMAGED", result
            assert result["scan"]["affected_files"] == [
                dict(
                    path="files/weights.bin",
                    reason=reason,
                    expected_bytes=3,
                    actual_bytes=None if value is None else len(value),
                )
            ]
            assert result["scan"]["omitted_files"] == 0
            assert result["scan"]["repair_candidate"] == (reason != "long")
            if reason == "long":
                send("repair", model=model, error="DAMAGED")
                assert payload.read_bytes() == value
        assert payload.read_bytes() == b"bad"
        approve(send("create", folder=str(root), name="Spare"))
        spare = next(
            d["id"]
            for d in send("list", drive=drive)["drives"]
            if d["id"] not in (drive, other)
        )
        restore = send("copy", model=model, target=spare, donor=other)
        assert restore["backup"]["mode"] == "create"
        approve(restore)
        assert next((root / "Spare").rglob("weights.bin")).read_bytes() == b"two"
        assert payload.read_bytes() == b"bad"
        send("copy", model=model, target=spare, donor=other, error="PLAN_CHANGED")
        approve(send("repair", model=model))
        assert (
            payload.read_bytes() == b"two" and not send("inspect", model=model)["issue"]
        )
        # Both backups live on the source disk. Check the whole set in one
        # observation so independently verified vaults cannot be double counted.
        selected = dict(drive=drive, targets=json.dumps([spare, other]))
        def verify_set(**fields):
            before = {p: (p.stat().st_ino, p.stat().st_mtime_ns) for p in root.rglob("*")}
            result = send("verifybackups", **dict(selected, **fields))
            assert before == {p: (p.stat().st_ino, p.stat().st_mtime_ns) for p in root.rglob("*")}
            assert str(root) not in json.dumps(result)
            return result

        pending = send("priority", model=willow, level="high")
        group = verify_set()
        send("approve", hash=pending["plan_hash"], error="PLAN_USED")
        assert group == verify_set(model="")
        assert group["source_vault"] == drive and group["backup_vault"] == spare
        second, = group["additional_backups"]
        assert second["backup_vault"] == other
        for peer in (group, second):
            assert peer["same_volume"] and not peer["independence_confirmed"]
            assert all(row["source"] == "verified" for row in peer["backup_checks"])
        assert {row["model_id"]: row["backup"] for row in group["backup_checks"]} == {
            model: "verified", willow: "missing"}
        assert all(row["backup"] == "verified" for row in second["backup_checks"])
        assert sorted(c["verified_vaults"] for c in group["copy_counts"]) == [2, 3]
        assert all(c["independent_copies"] == 1 and c["at_risk"] for c in group["copy_counts"])
        assert verify_set(targets=json.dumps([other])) == send("verifyall", target=other)
        assert verify_set(model=model, targets=json.dumps([other])) == send("verify", model=model, target=other)
        assert verify_set(targets=json.dumps([other, spare]))["backup_vault"] == other

        unknown = [f"0193a000-1111-7000-8000-{i:012d}" for i in range(9)]
        for invalid in [dict(model=None), dict(model="cedar"), dict(model=model.upper() + " "),
                        dict(drive="Travel"), dict(target=other), dict(approve=True),
                        dict(targets=[other]), dict(targets="not-json")]:
            send("verifybackups", **dict(selected, **invalid), error="INVALID_INPUT")
        for ids in [[], [other, other], [drive], [other, drive], [1], [None],
                    [str(archive)], [unknown[0].upper()], unknown]:
            send("verifybackups", drive=drive, targets=json.dumps(ids), error="INVALID_INPUT")
        send("verifybackups", drive=other, targets=json.dumps([spare]), error="PLAN_CHANGED")
        send("verifybackups", drive=drive, targets=json.dumps(unknown[:8]), error="NOT_FOUND")
        send("verifybackups", **selected, model=unknown[0], error="NOT_FOUND")
        archive.rename(moved)
        send("verifybackups", **selected, error="NOT_FOUND")
        shutil.copytree(moved, archive)
        send("verifybackups", **selected, error="PLAN_CHANGED")
        archive.rename(root / "Detached copy")
        moved.rename(archive)
        assert verify_set() == group
        send("destroy", model=model, error="INVALID_INPUT")
        from shrink import gguf

        library = root / "Local"
        folder = library / "publisher" / "repo"
        folder.mkdir(parents=True)
        example = gguf("sample", attention=True)
        (folder / "model.gguf").write_bytes(example)
        choices = send("discover", kind="lmstudio", folder=str(library))["candidates"]
        assert len(choices) == 1 and choices[0]["folder"] == str(folder)
        gguf_id = approve(send("import", index="0"))["model_id"]
        assert gguf_id
        tasks = root / "comparison.yaml"
        tasks.write_text("""name: Test
settings: {temperature: 0, seed: 42, max_tokens: 80}
tasks:
  - id: names
    prompt: "private-sentinel"
    checks: [{valid_json: true}]
""")
        malformed = root / "invalid-comparison.yaml"
        malformed.write_text(tasks.read_text().replace("valid_json", "shell"))
        def saved_state():
            return {f: f.stat().st_mtime_ns for f in root.rglob("*")}
        unchanged = saved_state()
        send("fit", model=gguf_id, context=0, error="INVALID_INPUT")
        send("fit", model=gguf_id, probe_nvidia="unused", error="INVALID_INPUT")
        result = send("fit", model=gguf_id, on="32GB Mac", context=2048)
        assert result["hypothetical"] and not result["measured"]
        row, = result["estimates"]
        assert row["model_id"] == gguf_id and row["estimate"]["context"] == 2048
        assert row["estimate"]["kv_bytes"] > 0 and row["estimate"]["rating"] == "graphics"
        rows = send("fit")["estimates"]
        assert len(rows) == 3
        assert next(r for r in rows if r["model_id"] == gguf_id)["estimate"]["context"] == 4096
        send("fit", model=gguf_id, context=8192, error="INVALID_INPUT")
        send("fit", on="invalid", error="INVALID_INPUT")
        shrink = dict(model=gguf_id, on="32GB Mac", context=2048)
        preview = send("shrink", **shrink)
        assert preview["model_id"] == gguf_id and preview["tensor_count"] == 1
        assert preview["input_kind"] == "gguf" and preview["eligible_precision"]
        assert not preview["execution"] and preview["output_bytes"] is None
        assert preview["budget_bytes"] == max(0, preview["free_bytes"] - (2 << 30))
        target = preview["target"]
        assert target["hypothetical"] and target["context"] == 2048
        assert 0 < target["weight_ceiling_bytes"] < len(example)
        assert target["peak_with_reserve_bytes"] <= preview["free_bytes"]
        assert send("shrink", model=gguf_id, on="3GB")["target"]["weight_ceiling_bytes"] == 0
        for extra in (dict(output=str(folder)), dict(execution=True), dict(quantizer="v1")):
            send("shrink", **shrink, **extra, error="INVALID_INPUT")
        for invalid in (dict(context=0), dict(context=8192), dict(on="bad")):
            send("shrink", **{**shrink, **invalid}, error="INVALID_INPUT")
        from runtime_inventory import KEY
        send("drill", version="v1.0.0", error="INVALID_INPUT")
        send("drill", key="bad", error="IDENTITY_UNCONFIRMED")
        send("drill", key=KEY, version="nightly", error="INVALID_INPUT")
        report = send("drill", key=KEY, version="v1.0.0")
        assert report["offline"] and not report["isolation_verified"]
        assert not report["capability_passes"] and report["recovery_kit"] == "missing"
        assert len(report["outcomes"]) == 3
        assert all(not r["execution"] and not r["history"] for r in report["outcomes"])
        comparison = dict(file=str(tasks), models=json.dumps([model, willow]),
                          repeat="2", blind="true")
        summary = dict(eligible_count=0, model_count=2, task_count=1, repeat=2,
                       blind=True, execution=False, runtime_verified=False,
                       generations=4, max_output_tokens=320)
        pending = send("priority", model=willow, level="high")
        assert send("compare", **comparison) == summary
        send("approve", hash=pending["plan_hash"], error="PLAN_USED")
        pinned = dict(comparison, key=KEY, version="v1.0.0", blind="false")
        assert send("compare", **pinned) == dict(summary, blind=False, inventory_match=False)
        # An inventory preview cannot grant a run. A made-up or reused ID
        # never invokes the native consent dialog, even with an exact drive.
        fake = dict(drive=drive, review="0193a000-1111-7000-8000-2222ccdd1234")
        https = not initial_listing["offline"] or os.environ.get("RELIQUARY_OFFLINE") == "1"
        supported = platform.system() == "Darwin" and platform.machine() == "arm64" and https
        def unavailable():
            send("comparerun", **fake, error="PLAN_USED" if supported else "INVALID_INPUT")
        # A separate judge never becomes another compared model or creates
        # an execution grant for this unqualified runtime.
        for blind in (True, False):
            requested = dict(pinned, blind=str(blind).lower(), judge=gguf_id)
            if supported:
                assert send("compare", **requested) == dict(summary, blind=blind, inventory_match=False)
            else:
                send("compare", **requested, error="INVALID_INPUT")
            unavailable()
        for judge in (None, "", "willow", model, willow, drive, fake["review"].upper(), [gguf_id]):
            send("compare", **pinned, judge=judge, error="INVALID_INPUT")
        for options in ({}, {"key": KEY}, {"version": "v1.0.0"}, {"key": "", "version": ""}):
            send("compare", **comparison, judge=gguf_id, **options, error="INVALID_INPUT")
        if supported:
            send("compare", **pinned, judge=fake["review"], error="NOT_FOUND")
        unavailable()
        unavailable()
        for extra in (dict(review=None), dict(review=drive), dict(review=fake["review"].upper()),
                      dict(drive="Travel"), dict(file=str(tasks)), dict(models=comparison["models"]),
                      dict(prompt="private-sentinel"), dict(key=KEY), dict(plan_hash="0"*64),
                      dict(approve=True), dict(save=True), dict(ranking=[1, 2]), dict(judge=gguf_id)):
            send("comparerun", **dict(fake, **extra), error="INVALID_INPUT")
        pending = send("priority", model=willow, level="high")
        send("comparerun", **fake, confirmation="yes", error="INVALID_INPUT")
        send("approve", hash=pending["plan_hash"], error="PLAN_USED")
        pending = send("priority", model=willow, level="high")
        unavailable()
        send("approve", hash=pending["plan_hash"], error="PLAN_USED")
        assert send("compare", **pinned) == dict(summary, blind=False, inventory_match=False)
        send("cancel")
        unavailable()
        for invalid in (
            dict(file=str(malformed)), dict(file=tasks.name), dict(key=KEY),
            dict(key=None), dict(version=None), dict(key=None, version=None), dict(review_id=fake["review"]),
            dict(version="v1.0.0"), dict(key=KEY, version="nightly"),
            dict(blind="yes"), dict(blind=True), dict(repeat=2), dict(repeat="+2"),
            dict(repeat="11"), dict(models=[model, willow]), dict(models="not-json"),
            dict(models=json.dumps([model])), dict(models=json.dumps([model, model])),
            dict(models=json.dumps([model, "willow"])), dict(execution=True),
            dict(models=json.dumps([model, 1])), dict(drive=other),
            dict(prompt="private-sentinel"), dict(output=str(root / "report")),
        ):
            send("compare", **dict(comparison, **invalid), error="INVALID_INPUT")
        send("compare", **dict(pinned, key="bad"), error="IDENTITY_UNCONFIRMED")
        assert unchanged == saved_state()
        save_drill(send("drill", key=KEY, version="v1.0.0"))
        assert (folder / "model.gguf").read_bytes() == example
        send("import", index="0", error="PLAN_CHANGED")
        approve(send("wish", repo="example/first"))
        approve(send("updatewish", repo="example/first", replacement="example/other"))
        assert send("list", drive=drive)["collection"]["wishes"] == ["example/other"]
        approve(send("updatewish", repo="example/other"))
        approve(send("priority", model=model, level="high"))
        approve(send("copies", model=model, count="3"))
        count, = verify_set(model=model)["copy_counts"]
        assert count["model_ids"] == [model] and count["copy_goal"] == 3
        assert count["verified_vaults"] == 3 and count["goal_shortfall"] == 2
        approve(send("copies", model=model))
        approve(send("priority", model=model, level="normal"))
        approve(send("remove", model=model))
        assert send("list", drive=drive)["collection"]["trash"][0]["id"] == model
        approve(send("restore", model=model))
        assert payload.read_bytes() == b"two"
        # Keep a maximum-depth archive in the vault through both moves and
        # the permanent approval checks. The original stays outside the vault.
        deep = root / "deep"
        leaf = Path(*(["d"] * 63), "last.bin")
        original = deep / leaf
        original.parent.mkdir(parents=True)
        original.write_bytes(b"deep fixture")
        send("list", drive=spare)
        approve(send("save", folder=str(deep), name="deep"))
        send("list", drive=drive)
        approve(send("trashvault", drive=spare))
        assert not (root / "Spare").exists()
        approve(send("restorevault", drive=spare))
        assert next((root / "Spare").rglob("weights.bin")).read_bytes() == b"two"
        approve(send("trashvault", drive=spare))
        p = send("purgevault", drive=spare)
        folder = Path(p["destination"])
        entry, = [path for path in p["vault_contents"] if path.endswith("/files/" + leaf.as_posix())]
        assert (folder / entry).read_bytes() == original.read_bytes()
        assert p["vault_contents"][entry] == original.stat().st_size
        send("approve", hash=p["plan_hash"], confirmation=drive, error="INVALID_INPUT")
        assert folder.is_dir()
        send("approve", hash=p["plan_hash"], confirmation=spare, error="PLAN_USED")
        p = send("purgevault", drive=spare)
        (folder / "extra").write_bytes(b"unreviewed")
        (folder / "extra").chmod(0o600)
        send("approve", hash=p["plan_hash"], confirmation=spare, error="PLAN_CHANGED")
        (folder / "extra").unlink()
        p = send("purgevault", drive=spare)
        send("approve", hash=p["plan_hash"], confirmation=spare)
        assert not folder.exists() and payload.read_bytes() == b"two"
        assert original.read_bytes() == b"deep fixture"
        assert all(d["id"] != spare for d in send("list")["drives"])
        send("list", drive=drive)
        approve(send("remove", model=model))
        p = send("purge", model=model)
        send("approve", hash=p["plan_hash"], confirmation=drive, error="INVALID_INPUT")
        p = send("purge", model=model)
        send("approve", hash=p["plan_hash"], confirmation=model)
        assert not send("list", drive=drive)["collection"]["trash"]
        chats = root / "home" / "chat-history"
        assert send("savedchats") == {"chats": []}
        chats.mkdir(mode=0o700)
        entry = chats / f"chat-{model}.json"
        entry.write_bytes(b"{}")
        entry.chmod(0o600)
        interrupted = chats / f"chat-{drive}.partial"
        private = b'{"turns":[["private-sentinel"'
        interrupted.write_bytes(private)
        interrupted.chmod(0o600)
        expected = dict(id=drive, size=len(private), partial=True, sha256=hashlib.sha256(private).hexdigest())
        rows = send("savedchats")["chats"]
        assert rows == sorted([expected, dict(id=model, size=2, partial=False,
                                               sha256=hashlib.sha256(b"{}").hexdigest())],
                              key=lambda row: row["id"], reverse=True)
        choice = dict(chat=drive, kind="partial", digest=expected["sha256"])
        for change in (dict(kind="saved"), dict(digest="a"*64)):
            send("removechat", **(choice | change), error="PLAN_CHANGED")
        send("removechat", **(choice | dict(chat="../identity.key")), error="INVALID_INPUT")
        plan = send("removechat", **choice)
        assert plan["input"] == dict(action="remove_chat", chat=drive, partial=True)
        assert plan["permanent"] and plan["caller"] == "desktop" and plan["offline"]
        assert plan["files"] == [dict(path=interrupted.name, size=len(private), sha256=choice["digest"])]
        assert "private-sentinel" not in json.dumps(plan)
        send("cancel")
        send("approve", hash=plan["plan_hash"], confirmation=drive, error="PLAN_USED")
        plan = send("removechat", **choice)
        send("approve", hash=plan["plan_hash"], confirmation=plan["plan_id"], error="INVALID_INPUT")
        assert interrupted.read_bytes() == private
        plan = send("removechat", **choice)
        interrupted.write_bytes(private)
        send("approve", hash=plan["plan_hash"], confirmation=drive, error="PLAN_CHANGED")
        plan = send("removechat", **choice)
        assert send("approve", hash=plan["plan_hash"], confirmation=drive) == dict(
            removed=1, operation_id=plan["plan_id"])
        send("approve", hash=plan["plan_hash"], confirmation=drive, error="PLAN_USED")
        assert not interrupted.exists() and entry.read_bytes() == b"{}"
        # Settings are a one-use snapshot of profile preferences. The gallery
        # cannot supply the previous settings or a different profile path.
        config = root / "home" / "config.toml"
        defaults = dict(history=False, history_custom=False, port=8642,
                        port_custom=False, default_port=8642, idle_minutes=10,
                        idle_custom=False, default_idle_minutes=10)

        def settings_cli(*args):
            result = subprocess.run(
                ["target/debug/rlq", "--json", "--vault", root / "Travel", "settings", *args],
                env=dict(HOME=str(root), RELIQUARY_HOME=str(root / "home"), RELIQUARY_OFFLINE="1"),
                stdin=subprocess.DEVNULL, capture_output=True, check=True, timeout=20,
            )
            assert b"private-preference" not in result.stdout + result.stderr
            return json.loads(result.stdout)["data"]

        def preference(op, choice):
            send("preferences")
            plan = send(op, choice=choice)
            assert plan["destination"] == "RELIQUARY_HOME/config.toml"
            assert plan["vault_id"] == drive and plan["caller"] == "desktop"
            assert plan["offline"] and not any(
                plan[key] for key in ("permanent", "network", "execution", "disclosure")
            )
            assert plan["trust_change"] == (op == "chathistory" and choice == "on")
            assert str(root) not in json.dumps(plan) and "private-preference" not in json.dumps(plan)
            return plan

        assert send("preferences") == defaults
        send("preferences", drive=drive, error="INVALID_INPUT")
        send("gatewayport", choice="9100", error="PLAN_CHANGED")
        for op, malformed in [
            ("gatewayport", [0, 9111, "0", "65536", "+80", "080", "1.1", "localhost:9000"]),
            ("gatewayidle", [None, 30, "0", "1441", "65536", "01", "+5", "1.5", "30 ", "DEFAULT"]),
            ("chathistory", [True, 1, "true", "auto", "ON", ""]),
        ]:
            for bad in malformed:
                send("preferences")
                send(op, choice=bad, error="INVALID_INPUT")
            choice = {"chathistory": "on", "gatewayport": "9100", "gatewayidle": "30"}[op]
            for extra in (dict(expected=defaults), dict(drive=drive), dict(confirmation="yes")):
                send("preferences")
                send(op, choice=choice, **extra, error="INVALID_INPUT")
                send(op, choice=choice, error="PLAN_CHANGED")
            send("preferences")
            send("list", drive=drive)
            send(op, choice=choice, error="PLAN_CHANGED")
        assert send("preferences") == defaults
        p = preference("gatewayidle", "30")
        send("cancel")
        send("approve", hash=p["plan_hash"], error="PLAN_USED")
        assert send("preferences") == defaults
        p = preference("gatewayidle", "1")
        assert p["input"] == {"action": "gateway_idle", "minutes": 1}
        approve(p)
        assert send("preferences") == dict(defaults, idle_minutes=1, idle_custom=True)
        approve(preference("gatewayidle", "1440"))
        assert send("preferences") == dict(defaults, idle_minutes=1440, idle_custom=True)
        approve(preference("gatewayidle", "default"))
        assert send("preferences") == defaults
        settings_cli("set", "port", "9100", "--yes")
        send("chathistory", choice="on", error="PLAN_CHANGED")
        assert send("preferences") == dict(defaults, port=9100, port_custom=True)
        p = preference("gatewayport", "9101")
        config.write_text(config.read_text() + "# private-preference\n")
        previous = config.read_bytes()
        send("approve", hash=p["plan_hash"], error="PLAN_CHANGED")
        send("approve", hash=p["plan_hash"], error="PLAN_USED")
        p = preference("gatewayport", "9101")
        send("approve", hash=p["plan_hash"], confirmation=p["plan_id"], error="INVALID_INPUT")
        p = preference("chathistory", "on")
        send("cancel")
        send("approve", hash=p["plan_hash"], error="PLAN_USED")
        for invalid in ({}, dict(confirmation=drive)):
            p = preference("chathistory", "on")
            send("approve", hash=p["plan_hash"], **invalid, error="SOURCE_RESTRICTED")
            send("approve", hash=p["plan_hash"], confirmation=p["plan_id"], error="PLAN_USED")
        assert config.read_bytes() == previous
        p = preference("chathistory", "on")
        receipt = send("approve", hash=p["plan_hash"], confirmation=p["plan_id"])
        assert str(root) not in json.dumps(receipt) and "private-preference" not in json.dumps(receipt)
        send("approve", hash=p["plan_hash"], confirmation=p["plan_id"], error="PLAN_USED")
        assert settings_cli("get")["history"] is True
        assert send("preferences") == dict(defaults, history=True, history_custom=True,
                                           port=9100, port_custom=True)
        approve(preference("gatewayport", "9101"))
        assert settings_cli("get")["port"] == 9101
        approve(preference("gatewayport", "default"))
        approve(preference("chathistory", "off"))
        assert send("preferences") == dict(defaults, history_custom=True)
        approve(preference("chathistory", "default"))
        assert send("preferences") == defaults
        assert settings_cli("get")["history"] is False
        assert "private-preference" in config.read_text() and entry.read_bytes() == b"{}"
        p = send("clearchats")
        assert p["caller"] == "desktop"
        send("approve", hash=p["plan_hash"], confirmation=model, error="INVALID_INPUT")
        assert entry.exists()
        p = send("clearchats")
        send("approve", hash=p["plan_hash"], confirmation=p["plan_id"])
        assert not entry.exists()
        assert send("savedchats") == {"chats": []}
        process.stdin.close()
        assert process.wait(timeout=5) == 0
