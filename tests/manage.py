"""Only disposable directories. Exercise the real CLI approval boundaries."""

import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile

with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp).resolve()
    env = {
        **os.environ,
        "RELIQUARY_HOME": str(root / "profile"),
        "RELIQUARY_OFFLINE": "1",
    }
    env.pop("RELIQUARY_VAULT", None)

    def run(*args, ok=True):
        p = subprocess.run(
            ["target/debug/rlq", "--json", *map(str, args)],
            env=env,
            capture_output=True,
            text=True,
        )
        assert (p.returncode == 0) == ok, (args, p.stdout[:500], p.stderr[:500])
        return json.loads(p.stdout).get("data")

    vault = root / "Drive"
    id = run("vault", "create", vault, "--yes")["vault_id"]
    finder = vault / ".DS_Store"
    finder.write_bytes(b"Finder metadata")
    finder.chmod(0o644)
    preview = run("vault", "trash", id, "--dry-run")
    assert preview["vault_contents"][".DS_Store"] == finder.stat().st_size
    finder.chmod(0o666)
    run("vault", "trash", id, "--dry-run", ok=False)
    finder.chmod(0o644)
    extra = vault / "ordinary"
    extra.write_bytes(b"unrelated")
    extra.chmod(0o644)
    run("vault", "trash", id, "--dry-run", ok=False)
    extra.unlink()
    run("vault", "rename", id, "Office", "--yes")
    assert run("vault", "list")["drives"][id]["display_name"] == "Office"
    source = root / "source"
    source.mkdir()
    (source / "weights.bin").write_bytes(b"sample")
    model = run("save", source, "--yes")["model_id"]
    plan = root / "plan.json"
    plan.write_text(json.dumps(run("rename", model, "Demo", "--dry-run")))
    plan.chmod(0o600)
    assert not run("library", "list")["model_names"]
    run("--apply-plan", plan, "--yes")
    run("--apply-plan", plan, "--yes", ok=False)
    run("library", "create", "Collection", "--yes")
    run("library", "membership", "Collection", model, "--yes")
    run("library", "favorite", model, "--yes")
    run("library", "rename", "Collection", "New", "--yes")
    lib = run("library", "list")
    run("save", "--later", "example/first", "--yes")
    run("library", "wish", "example/first", "example/second", "--yes")
    assert run("settings", "get")["wishes"] == ["example/second"]
    run("library", "wish", "example/second", "--yes")
    assert not run("settings", "get")["wishes"]
    assert lib["collections"]["New"] == lib["favorites"] == list(lib["model_names"])
    run("library", "delete", "New", "--yes")
    run("remove", model, "--yes")
    run("trash", "restore", "--model", model, "--yes")
    run("vault", "purge", id, "--yes", "--permanently", "--confirm-id", id, ok=False)
    run("settings", "set", "default-vault", "current", "--yes")
    run("vault", "trash", id, "--yes", ok=False)
    run("settings", "set", "default-vault", "none", "--yes")
    outside = root / "outside"
    outside.write_text("keep")
    (vault / "link").symlink_to(outside)
    run("vault", "trash", id, "--yes", ok=False)
    (vault / "link").unlink()
    run("vault", "trash", id, "--yes")
    assert not vault.exists() and run("vault", "list")["drives"][id]["trashed"]
    run("vault", "forget", id, "--yes", ok=False)
    vault.mkdir()
    run("vault", "restore", id, "--yes", ok=False)
    vault.rmdir()
    run("vault", "restore", id, "--yes")
    assert finder.read_bytes() == b"Finder metadata"
    assert next(vault.rglob("weights.bin")).read_bytes() == b"sample"
    run("vault", "trash", id, "--yes")
    preview = run("vault", "purge", id, "--dry-run")
    target = Path(preview["destination"])
    # Metadata-only updates to the private lock require a fresh review.
    lock = target / ".reliquary" / "lock"
    plan.write_text(json.dumps(preview))
    lock.chmod(0o400)
    run("vault", "purge", id, "--dry-run", ok=False)
    lock.chmod(0o600)
    run("--apply-plan", plan, "--yes", "--permanently", "--confirm-id", id, ok=False)
    preview = run("vault", "purge", id, "--dry-run")
    held = root / "held"
    target.rename(held)
    target.mkdir()
    (target / "keep").write_text("not the vault")
    run("vault", "purge", id, "--yes", "--permanently", "--confirm-id", id, ok=False)
    assert (target / "keep").read_text() == "not the vault"
    target.rename(root / "unrelated")
    held.rename(target)
    run("vault", "purge", id, "--yes", "--permanently", ok=False)
    run("vault", "purge", id, "--yes", "--permanently", "--confirm-id", model, ok=False)
    assert target.exists()
    plan.write_text(json.dumps(preview))
    run("--apply-plan", plan, "--yes", "--permanently", "--confirm-id", id)
    assert not target.exists() and outside.read_text() == "keep"
    assert not run("vault", "list")["drives"]

    # Reproduce an existing ticket from before the lock-content binding.
    id = run("vault", "create", vault, "--yes")["vault_id"]
    run("vault", "trash", id, "--yes")
    target = Path(run("vault", "purge", id, "--dry-run")["destination"])
    lock = target / ".reliquary" / "lock"
    st = lock.stat()
    stamp = dict(
        device=st.st_dev,
        inode=st.st_ino,
        len=st.st_size,
        modified=divmod(st.st_mtime_ns, 10**9),
        changed=divmod(st.st_mtime_ns, 10**9),
    )
    profile = root / "profile" / "drives.json"
    catalog = json.loads(profile.read_text())
    catalog["vault_trash"][id]["entries"][".reliquary/lock"] = hashlib.sha256(
        json.dumps(stamp, separators=(",", ":")).encode()
    ).hexdigest()
    profile.write_text(json.dumps(catalog, separators=(",", ":")))
    lock.chmod(0o400)
    lock.chmod(0o600)
    run("vault", "purge", id, "--dry-run")
    lock.touch()
    run("vault", "purge", id, "--dry-run", ok=False)
    run("vault", "restore", id, "--yes")
    run("vault", "trash", id, "--yes")
    target = Path(run("vault", "purge", id, "--dry-run")["destination"])
    lock = target / ".reliquary" / "lock"
    st = lock.stat()
    raw = lock.read_bytes()
    # Different valid owner record with identical length, inode and mtime.
    start = raw.index(b'"pid":') + 6
    other = b"1" if raw[start : start + 1] != b"1" else b"2"
    lock.write_bytes(raw[:start] + other + raw[start + 1 :])
    os.utime(lock, ns=(st.st_atime_ns, st.st_mtime_ns))
    run("vault", "purge", id, "--dry-run", ok=False)
    lock.write_bytes(raw)
    os.utime(lock, ns=(st.st_atime_ns, st.st_mtime_ns))
    run("vault", "purge", id, "--yes", "--permanently", "--confirm-id", id)

    # Re-create the two catalogue states left by a process stopping between
    # committing a deletion ticket and retiring that ticket.
    for empty in (False, True):
        id = run("vault", "create", vault, "--yes")["vault_id"]
        run("vault", "trash", id, "--yes")
        target = Path(run("vault", "purge", id, "--dry-run")["destination"])
        profile = root / "profile" / "drives.json"
        catalog = json.loads(profile.read_text())
        catalog["vault_trash"][id]["purging"] = True
        profile.write_text(json.dumps(catalog, separators=(",", ":")))
        run("vault", "restore", id, "--yes", ok=False)
        if empty:
            # Simulate the missing slot without removing the fixture.
            target.rename(root / "retired")
            assert (
                run("vault", "purge", id, "--dry-run")["destination"]
                == "RELIQUARY_HOME/drives.json"
            )
        else:
            (target / ".reliquary" / "vault.json").unlink()
        run("vault", "purge", id, "--yes", "--permanently", "--confirm-id", id)
        assert not target.exists() and not run("vault", "list")["drives"]
    assert (root / "retired" / ".reliquary" / "vault.json").is_file()
