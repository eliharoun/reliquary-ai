"""Desktop starter packs over the caller's disposable vault and TLS fixture."""

import hashlib
import json
import shutil
import subprocess
import tomllib


def native_receipts(root, env, drive, first, entries, repo):
    from gallery_host import compile_host

    # Same repo and display name, two revisions. Only the second is a chat
    # candidate. A second pass through the same pack must reuse both IDs.
    raw = 'format = 1\nname = "Local pack"\ndescription = "Two revisions"\n'
    for revision, variant, name, data in entries:
        raw += f"""
[[models]]
source = "huggingface"
repo = "{repo}"
revision = "{revision}"
variant = "{variant}"
files = [{{ path = "{name}", size = {len(data)}, sha256 = "{hashlib.sha256(data).hexdigest()}" }}]
"""
    path = root / "two.toml"
    path.write_text(raw)
    compile_host(root, env)
    subprocess.run(
        [root / "preview", root, "--pack-receipts", drive, first],
        env=env, check=True, timeout=95,
    )
    assert path.read_text() == raw
    for _, _, name, data in entries:
        (saved,) = (root / "Travel" / "models").rglob(f"files/{name}")
        assert saved.read_bytes() == data


def exercise(send, approve, requests, payloads, server, repo, revision):
    root = server.fixture_root
    folder = root / "shared"
    folder.mkdir(mode=0o700)
    path = folder / "reliquary-pack.toml"
    body = b"desktop source"
    digest = hashlib.sha256(body).hexdigest()
    file = dict(path="file.bin", size=len(body), sha256=digest)
    entry = dict(
        source="huggingface", repo=repo, revision=revision, variant="archive", files=[file]
    )
    second = "synthetic/other"
    before = len(requests)
    original = list(payloads)

    def metadata(name):
        return (f"/api/models/{name}/revision/{revision}?blobs=true", None)

    def check_receipt(pack, plan, receipt, listing, target):
        subprocess.run(["node", "--input-type=module", "-e", """
            import { inventory, savedModel, packReviewMatches, packReceiptMatches,
              savedRuntimeDrive, savedPackState, savedProviderWeight } from './desktop/library.mjs'
            import { readFileSync } from 'node:fs'
            import assert from 'node:assert/strict'
            const [models, plan, receipt, {drives,collection}, target] = JSON.parse(readFileSync(0))
            const d = drives.find(row => row.id === target)
            assert.equal(collection.id, target)
            assert.ok(packReviewMatches(plan, d, models))
            assert.ok(packReceiptMatches(receipt, plan, d, models))
            assert.ok(savedRuntimeDrive(d, drives, plan, receipt))
            assert.ok(!savedRuntimeDrive(drives.find(row => row.id !== target), drives, plan, receipt))
            assert.ok(!packReceiptMatches({...receipt,operation_id:target}, plan, d, models))
            if (models.length > 1) {
              const rows = inventory(collection)
              for (const [index,id] of receipt.model_ids.entries()) {
                const copy = savedModel(rows,id)
                assert.equal(copy.id,id)
                assert.equal(savedProviderWeight(models[index],plan.pack_items[index]),false)
                const state = (i, c) => savedPackState(d,drives,plan,receipt,models,i,collection,c)
                assert.equal(state(index,copy),'inspect')
                assert.equal(state(1-index,copy),null)
                assert.equal(state(index,{...copy,confirmed:false}),null)
              }
            }
        """], input=json.dumps([pack["models"], plan, receipt, listing, target]),
                       text=True, check=True, timeout=10)

    def export():
        plan = send("packexport", folder=str(folder))
        assert plan["caller"] == "desktop" and plan["offline"]
        assert not plan["network"] and not plan["execution"] and not plan["trust_change"]
        assert plan["destination"] == str(path) and not path.exists()
        assert plan["input"] == dict(action="pack_export", to=str(path))
        return plan

    send("packexport", folder=str(folder), to=str(root / "other"), error="INVALID_INPUT")
    # The empty Archive copy is outside every registered path. Its nested
    # models directory is still part of a vault, not a sharing destination.
    unregistered = shutil.copytree(root / "Archive", root / "unregistered-pack")
    nested = unregistered / "models"
    assert not list(nested.iterdir())
    send("packexport", folder=str(nested), error="INVALID_INPUT")
    assert not list(nested.iterdir())

    # The selected directory keeps its identity as a vault marker appears
    # above it. Confirmation cannot authorize writing into that new vault.
    picked = root / "incoming-pack" / "exports"
    picked.mkdir(mode=0o700, parents=True)
    pending = send("packexport", folder=str(picked))
    assert pending["destination"] == str(picked / path.name)
    (picked.parent / ".reliquary").mkdir(mode=0o700)
    approve(pending, confirmation=pending["destination"], error="PLAN_CHANGED")
    approve(pending, confirmation=pending["destination"], error="PLAN_USED")
    assert not list(picked.iterdir())
    assert len(requests) == before and payloads == original

    pending = export()
    send("cancel")
    approve(pending, confirmation=str(path), error="PLAN_USED")
    approve(export(), error="SOURCE_RESTRICTED")
    approve(export(), confirmation=str(folder), error="SOURCE_RESTRICTED")
    pending = export()
    path.write_bytes(b"keep")
    approve(pending, confirmation=str(path), error="PLAN_CHANGED")
    assert path.read_bytes() == b"keep"
    path.unlink()
    plan = export()
    travel = plan["vault_id"]
    approve(plan, confirmation=plan["destination"])
    approve(plan, confirmation=plan["destination"], error="PLAN_USED")
    send("packexport", folder=str(folder), error="PLAN_CHANGED")
    raw = path.read_text()
    portable = tomllib.loads(raw)
    assert portable["format"] == 1 and portable["models"] == [entry]
    assert len(raw.encode()) == plan["copy_bytes"]
    for private in (str(root), travel, plan["baseline"], plan["plan_hash"], "unused"):
        assert private not in raw

    def opened(source=path):
        count = len(requests)
        pack = send("openpack", file=str(source))
        assert len(requests) == count and str(root) not in json.dumps(pack)
        return pack

    send("reviewpack", error="PLAN_CHANGED")
    pack = opened()
    assert pack == dict(portable, models=[dict(entry, notes=None)])
    for extra in (
        dict(file=str(path)), dict(folder=str(folder)), dict(repo=second),
        dict(pack=pack), dict(use_hf_token=True), dict(index=1),
    ):
        opened()
        send("reviewpack", **extra, error="INVALID_INPUT")
        send("reviewpack", error="PLAN_CHANGED")
    for index in ("0", "2", "-1"):
        opened()
        send("reviewpack", index=index, error="INVALID_INPUT")
    # Even a still-valid TOML edit cannot inherit the earlier file selection.
    edited = folder / "edited.toml"
    edited.write_text(raw)
    opened(edited)
    edited.write_text(raw.replace(repo, second))
    send("reviewpack", index="1", error="PLAN_CHANGED")
    send("reviewpack", error="PLAN_CHANGED")
    edited.write_text(raw)
    opened(edited)
    clone = folder / "same.toml"
    clone.write_text(raw)
    clone.replace(edited)
    send("reviewpack", error="PLAN_CHANGED")
    assert len(requests) == before and payloads == original

    # Opening is offline. Only a second explicit action may review remote
    # metadata. With the existing authenticated seal there is nothing to fetch.
    opened()
    single = send("reviewpack", index="1")
    assert requests[before:] == [metadata(repo)] and payloads == original
    assert single["network"] and not single["execution"] and not single["offline"]
    assert single["vault_id"] == travel and single["download_bytes"] == 0
    assert single["input"]["repo"] == repo and single["input"]["expected"] == [file]
    saved = single["remote"]["reuse"]["model_id"]
    send("cancel")
    approve(single, error="PLAN_USED")
    send("reviewpack", index="1", error="PLAN_CHANGED")
    assert requests[before:] == [metadata(repo)]
    opened()
    retry = send("reviewpack", index="1")
    result = approve(retry)
    assert result["model_id"] == saved and result["reused_bytes"] == len(body)
    approve(retry, error="PLAN_USED")
    assert payloads == original

    # Use a different empty vault for the batch. Entry one must survive a
    # changed second source and be independently verified on a fresh review.
    listing = send("list", drive=travel)
    drives = listing["drives"]
    check_receipt(pack, retry, result, listing, travel)
    archive = next(d["id"] for d in drives if d["id"] != travel)
    assert not send("list", drive=archive)["collection"]["models"]
    batch = folder / "two.toml"
    batch.write_text(raw + f"""
[[models]]
source = "huggingface"
repo = "{second}"
revision = "{revision}"
variant = "archive"
files = [{{ path = "other.bin", size = {len(body)}, sha256 = "{digest}" }}]
""")
    count = len(requests)
    both = opened(batch)
    assert [item["repo"] for item in both["models"]] == [repo, second]
    selected = send("reviewpack", index="2")
    assert selected["input"]["repo"] == second
    assert requests[count:] == [metadata(second)] and payloads == original
    send("cancel")
    opened(batch)
    count = len(requests)
    full = send("reviewpack")
    assert full["input"]["pack"] == both and full["vault_id"] == archive
    assert full["download_bytes"] == 2 * len(body) and len(full["pack_items"]) == 2
    assert requests[count:] == [metadata(repo), metadata(second)]
    assert payloads == original
    server.pack_before = len(payloads)
    server.pack_changed = True
    try:
        approve(full, error="PLAN_CHANGED", expect_sealed=1)
    finally:
        server.pack_changed = False
    approve(full, error="PLAN_USED")
    first = f"/{repo}/resolve/{revision}/file.bin"
    last = f"/{second}/resolve/{revision}/other.bin"
    assert payloads == original + [first]
    (preserved,) = send("list", drive=archive)["collection"]["models"]
    opened(batch)
    recovery = send("reviewpack")
    left, right = recovery["pack_items"]
    assert left["reuse"]["model_id"] == preserved["id"] and "reuse" not in right
    assert recovery["download_bytes"] == len(body) and payloads == original + [first]
    receipt = approve(recovery)
    approve(recovery, error="PLAN_USED")
    assert receipt["reused_bytes"] == len(body)
    assert len(set(receipt["model_ids"])) == 2 and receipt["model_ids"][0] == preserved["id"]
    listing = send("list", drive=archive)
    check_receipt(both, recovery, receipt, listing, archive)
    assert payloads == original + [first, last]
    assert len(listing["collection"]["models"]) == 2
    (unchanged,) = send("list", drive=travel)["collection"]["models"]
    assert unchanged["id"] == saved and path.read_text() == raw
    assert all(auth is None for _, auth in requests[before:])
