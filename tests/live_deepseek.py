"""Opt-in macOS DeepSeek gallery trial with pinned public artifacts."""
import os
from pathlib import Path
import sys
import tempfile

from contracts.live_ollama import fingerprint, verify
import live_smollm
import live_starters


class DeepSeek:
    REPO = "unsloth/DeepSeek-R1-Distill-Qwen-1.5B-GGUF"
    REV = "3cb4d15544a2a5e07439592b9a0965b6445fbd34"
    FILE = "DeepSeek-R1-Distill-Qwen-1.5B-Q4_K_M.gguf"
    PIN = ("f3bdf9cf31dee4b57ae4e455a1cb0d01b5c2c1b50d72d3112141c195506c2840", 1117321312)


def download(root):
    live_starters.prepare(root)
    model = live_starters.starter(root, DeepSeek, 1117346735, True)
    source, = (root / "vault").glob("models/*/*/files/" + DeepSeek.FILE)
    assert fingerprint(source) == DeepSeek.PIN
    return model


def receipt_chat(root):
    from gallery_helper_live import offline, run_receipt

    drive = live_starters.prepare(root)
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root / "state"))
    vault = root / "vault"

    def inspect():
        row, = offline(vault, env, "list")["models"]
        assert row["confirmed"]
        report = offline(vault, env, "check", row["id"], "--no-repair")
        assert report["intact"] and report["integrity_matches"] and report["model"]["id"] == row["id"]
        assert report["vault_id"] == drive and report["model"]["confirmed"]
        assert report["model"]["total_bytes"] == 1117346735
        source, = (vault / "models").glob("*/*/files/" + DeepSeek.FILE)
        assert fingerprint(source) == DeepSeek.PIN
        print("DeepSeek offline inspection and independent weight hash passed", flush=True)
        return row["id"], source

    model = run_receipt(root, vault, env, drive, "deepseek", DeepSeek.PIN, inspect)
    assert inspect()[0] == model
    print("Single-window DeepSeek download, receipt, import, chat and unload passed")


if __name__ == "__main__":
    if not __debug__ or sys.argv[1:] not in (["--save"], ["--save-and-chat"], ["--receipt-chat"]) or os.environ.get("RELIQUARY_OFFLINE") == "1":
        raise SystemExit("Requires --save, --save-and-chat or --receipt-chat, online mode and enabled assertions")
    if sys.argv[1:] == ["--receipt-chat"]:
        from gallery_helper_live import check_import_worker
        from contracts.live_ollama import require_free_port
        if sys.platform != "darwin":
            raise SystemExit("Native trial requires macOS")
        worker = Path("target/debug/examples/gallery")
        check_import_worker(worker)
        if b"RLQ_FIXTURE_PORT" in worker.read_bytes():
            raise SystemExit("Build the ordinary HTTPS gallery first")
        verify()
        require_free_port()
        with tempfile.TemporaryDirectory(dir="/private/tmp") as folder:
            receipt_chat(Path(folder).resolve())
        sys.exit(0)
    chat = sys.argv[1:] == ["--save-and-chat"]
    if chat:
        verify()
    with tempfile.TemporaryDirectory(dir="/private/tmp") as folder:
        root = Path(folder)
        model = download(root)
        if chat:
            live_smollm.exercise(root, model, filename=DeepSeek.FILE, pin=DeepSeek.PIN, native_import="deepseek")
