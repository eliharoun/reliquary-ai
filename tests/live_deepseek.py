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


if __name__ == "__main__":
    if not __debug__ or sys.argv[1:] not in (["--save"], ["--save-and-chat"]) or os.environ.get("RELIQUARY_OFFLINE") == "1":
        raise SystemExit("Requires --save or --save-and-chat, online mode and enabled assertions")
    chat = sys.argv[1:] == ["--save-and-chat"]
    if chat:
        verify()
    with tempfile.TemporaryDirectory(dir="/private/tmp") as folder:
        root = Path(folder)
        model = download(root)
        if chat:
            live_smollm.exercise(root, model, filename=DeepSeek.FILE, pin=DeepSeek.PIN, native_import="deepseek")
