# Reliquary AI

Download AI models to your own drives and check them offline. Built-in recovery data can repair some damage without downloading the model again.

Reliquary AI stores your files in a **vault**, a folder with a signed record of what you saved. You can download from Hugging Face or a direct HTTPS link, import a local folder, or copy models you already have in Ollama, LM Studio, or the Hugging Face cache.

[Get started](#get-started) · [Download Qwen or DeepSeek](docs/MODEL-DOWNLOADS.md) · [Back up a vault](docs/guides/BACKUPS.md) · [Recover files](docs/guides/RECOVERY.md)

![The macOS Browse screen with Qwen, DeepSeek, and SmolLM2 starter models, Hugging Face search, and local import options](docs/guides/browse.png)

> [!IMPORTANT]
> This is a preview you build from source. Start with disposable copies and keep your originals. A vault cannot protect against losing the drive itself. Keep a verified copy on a second physical drive.

## Get started

Choose the **[macOS gallery](#open-the-macos-gallery)** for a visual library or the **[CLI](#try-the-cli-on-macos-or-linux)** on macOS or Linux. Both share your vaults when you use the same [local profile](docs/guides/CLI.md#find-your-profile). Windows offers experimental read-only [memory estimates](docs/guides/CLI.md#preview-a-vault-on-windows) and [verification](docs/guides/RECOVERY.md#recover-to-a-separate-folder).

Install Git and [Rust via rustup](https://rustup.rs/). You’ll also need native build tools.

- **macOS** — Run `xcode-select --install` if you don’t have Apple’s Command Line Tools.
- **Linux** — Install a C/C++ toolchain and Make, such as `build-essential` on Debian or Ubuntu.

Clone the repository in a terminal, or open your existing checkout and skip this step.

```sh
git clone https://github.com/eliharoun/reliquary-ai.git
cd reliquary-ai
```

Run the remaining commands from the repository root. The first build needs internet access unless the [pinned Rust toolchain](rust-toolchain.toml) and dependencies are already cached.

For your first vault, choose a new folder on APFS (macOS) or a local filesystem such as ext4 (Linux). Allow room for the build and [check available space](docs/MODEL-DOWNLOADS.md#how-much-space-do-i-need) before downloading. For example, the Qwen selection below needs about **6.7 GB free**, including a 2 GiB reserve.

### Open the macOS gallery

```sh
./desktop/run
```

1. Open **Drives → Create a vault**. Choose a parent folder, name your vault, and confirm the location.
2. Open **Browse**. The starter catalog and filtering work offline. For a small first download, choose **SmolLM2** marked **135M · Q8_0 · GGUF** (about 145 MB). For the chat walkthrough, choose **Qwen 2.5 Instruct** marked **0.5B · Q4_K_M · GGUF** (about 491 MB). Selecting a card, **Search Hugging Face**, or **Browse online** contacts Hugging Face.
3. Check the selected file and choose **Review download**. Check the uploader, license, revision, size, and destination. Select **Download to** followed by your vault’s name to approve.
4. On the receipt, choose **Open saved model** and select **Check files**. Look for **Files matched**.

Want the publisher’s original files too? Choose [**Compare editions**](docs/guides/SOURCES.md#compare-editions-in-the-mac-app) under Qwen 2.5 1.5B, Qwen Coder, Qwen 3.5 or SmolVLM. You can check both sizes before choosing what to keep.

Want to chat? On Apple silicon with the tested Ollama 0.35.1 build, [try Qwen 0.5B in the Mac app](docs/guides/INTEGRATIONS.md#try-qwen-in-the-mac-app). The walkthrough uses a separate local copy and keeps the vault original intact.

Already have the files? In **Browse**, choose **Import folder** to preserve them or [**Import chat GGUF**](docs/guides/SOURCES.md#import-a-local-gguf-for-chat-checks) to check a local model for offline chat.

To [work offline on Mac](desktop/README.md#work-offline), wait for current work to finish and choose **Reliquary AI → Work Offline…**. This closes reviews, drafts and chats. To start offline from the repository, use `RELIQUARY_OFFLINE=1 ./desktop/run`. Building still needs any uncached dependencies.

#### Optional installation for Finder

To open Reliquary AI without Terminal next time, quit the app and run these commands from the repository root.

```sh
mkdir -p ~/Applications
./desktop/run --install
```

In Finder, press **Shift-Command-G**, enter `~/Applications`, and open **Reliquary AI**. The installer builds for this Mac and leaves the app closed. It won’t overwrite an existing item, install CLI commands, or change your `PATH`.

This local build has no distribution signature, notarization, or automatic updates. See [installing and updating the Mac app](desktop/README.md#install-and-update-the-mac-app) for folder permissions and how to replace an older build.

### Try the CLI on macOS or Linux

This example saves the four cover images included with the project, about 12 MB. You can try the whole workflow without downloading model weights. Run one command at a time in the same terminal.

```sh
cargo build --locked -p rlq-cli --bin rlq
RLQ="$PWD/target/debug/rlq"
```

For a new vault, check the proposed location before answering `y`. If you already have a vault, use `"$RLQ" vault list` to find its path, set `V` to that path, and skip creation.

```sh
V="$HOME/ReliquaryModels"
"$RLQ" vault create "$V"
```

Save the sample to your vault.

```sh
"$RLQ" --offline --vault "$V" save "$PWD/docs/ui/covers" --name sample
```

Check that the preview shows four selected files before approving. Once the save finishes, read them back without making repairs.

```sh
"$RLQ" --offline --vault "$V" check sample --no-repair
```

A successful check ends with the following output. The sample contains artwork, so missing model information is expected.

```text
The complete check passed.
Damaged blocks  0
```

Ready for a model? Preview a Qwen download. This requests metadata from Hugging Face without downloading weights.

```sh
"$RLQ" --vault "$V" save qwen --variant chat --dry-run
```

Follow the [download guide](docs/MODEL-DOWNLOADS.md#choose-one-model) to approve, verify, and back up your selection. Run `"$RLQ"` by itself for the interactive menu.

## Guides

| I want to… | Start here |
| --- | --- |
| Save a specific model | [Qwen, DeepSeek, and other repositories](docs/MODEL-DOWNLOADS.md) · [Local libraries and HTTPS links](docs/guides/SOURCES.md) |
| Organize my collection | [Gallery controls](desktop/README.md) · [Rename, disconnect, trash, or restore](docs/guides/LIBRARY.md) |
| Protect a collection | [Verify both copies](docs/guides/BACKUPS.md#verify-both-copies) · [Export recovery records](docs/guides/RECOVERY.md#prepare-for-recovery) |
| Resume interrupted work | [Downloads](docs/guides/SOURCES.md#retry-a-download) · [Local copies](docs/guides/BACKUPS.md#resume-a-partial-copy) |
| Use the terminal | [CLI setup, vault selection, and settings](docs/guides/CLI.md) · [Storage and memory estimates](docs/guides/PLANNING.md) |
| Work with other tools | [Local providers and MCP](docs/guides/INTEGRATIONS.md) · [Runtime archives](docs/guides/RUNTIMES.md) |

## What a file check tells you

A passing check means the files match the signed record of what you saved. Saving a model does **not** run it, establish that the publisher is trustworthy, or guarantee that it will work on your computer. Review the source and its license before use.

Keep your private profile, including `identity.key`, separate from your vault. Never share the key. If a check reports damage, keep the affected files and [review recovery options](docs/guides/RECOVERY.md) before making changes.

## Help and contributions

For setup issues, see [troubleshooting](docs/guides/CLI.md#troubleshooting). For other bugs, [open an issue](https://github.com/eliharoun/reliquary-ai/issues) with your OS, the command or screen, and the error code. Omit private paths, credentials, and model data. [Report security concerns privately](SECURITY.md).

[Contributing](CONTRIBUTING.md) · [Developer reading order](CONTRIBUTING.md#reading-order) · [Apache License 2.0](LICENSE)
