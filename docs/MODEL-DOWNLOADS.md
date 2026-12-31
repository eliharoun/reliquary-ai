# Download and store models with Reliquary AI

[Get started](../README.md#get-started) · [macOS gallery](#use-the-gallery) · [CLI setup](#set-up-the-cli-once) · [Qwen](#qwen) · [DeepSeek](#deepseek) · [Verify and back up](#verify-and-back-up)

Use the gallery on macOS or the CLI on macOS and Linux. They share registered vaults when you use the [same profile](guides/CLI.md#find-your-profile). If you’ve already set `RLQ` and `V` in your terminal, skip to [choosing a model](#choose-one-model).

**For a first download**, choose one of these cards in **Browse**. Each opens a pinned revision and preselects one GGUF file.

- **SmolLM2 · 135M · Q8_0 · GGUF** downloads about 145 MB from bartowski, a third-party uploader. Choose the separate **Safetensors** card for the original files from HuggingFaceTB.
- **Qwen 2.5 Instruct · 0.5B · Q4_K_M · GGUF** downloads about 491 MB from Qwen. Follow the [Mac chat walkthrough](guides/INTEGRATIONS.md#try-qwen-in-the-mac-app) to use this copy with Ollama.
- **DeepSeek R1 Distill · 1.5B · Q4_K_M** downloads about 1.12 GB from Unsloth. Look for `DeepSeek-R1-Distill-Qwen-1.5B-Q4_K_M.gguf` in the review. The download includes a model card and configuration file.
- **Qwen 3.5 · 2B · Q4_K_M · GGUF** downloads about 1.28 GB from Unsloth. Check that `Qwen3.5-2B-Q4_K_M.gguf` is selected. The same file is also listed under **Local AI helpers**. You only need to save it once.

A quantized version such as Q4_K_M uses fewer bits per weight to reduce file size. For the publisher’s original files, check the repository owner as well as the format. Keep another copy of anything irreplaceable.

## How much space do I need?

Check available space **after building** the app. These examples are the free space required on an empty vault in a macOS preview, including temporary copies, recovery data, retry space, and the 2 GiB reserve. The download itself is smaller.

| Selection | Free space in the preview |
| --- | ---: |
| SmolLM2 135M Instruct, Original Safetensors | 3.31 GB |
| DeepSeek R1 Distill 1.5B, Q4_K_M | 4.54 GB |
| Qwen 2.5 1.5B Instruct, Q4_K_M | 6.68 GB |

Use the estimate for your own drive and file selection. If you see `NOT_ENOUGH_SPACE`, choose a larger drive, try a smaller selection, or free space outside the vault. Leave partially downloaded files in place for [resuming](guides/SOURCES.md#retry-a-download).

## Use the gallery

1. From the repository root, run `./desktop/run`. The first build may need to fetch dependencies. In **Drives**, select a vault or choose **Create a vault**. Check the destination and free space.
2. Open **Browse** or **Save a model**. The starter catalog and artwork are bundled. The model files download only after approval. Typing filters them on this Mac. Try `DeepSeekR1 Q4KM` or paste a featured filename such as `Qwen3.5-2B-Q4_K_M.gguf`. Reopening Browse always returns to this catalog.
3. Pick a starter such as **Qwen 2.5** or **DeepSeek R1 Distill** to request files for a pinned Hugging Face revision. The DeepSeek card uses an Unsloth conversion. For original weights, enter `deepseek-ai/DeepSeek-R1-Distill-Qwen-1.5B` and choose **Open repository**.
4. Choose the desired file set. A GGUF selection includes all required shards. **Original Safetensors** can be much larger. **Entire repository** can include multiple copies in different formats. To keep only certain paths or skip extra formats, [filter the file list](guides/SOURCES.md#select-files-and-pin-a-revision).
5. Optionally open [**Download speed and hours**](guides/SOURCES.md#limit-download-speed-or-set-a-schedule) to limit bandwidth or schedule the transfer.
6. Choose **Review download**. Check the uploader, license, revision, selected files, estimated transfer and peak space. The drive must retain an additional 2 GiB. Choose **Download to** followed by the drive name to approve. Wait for the receipt.
7. Choose **Open saved model** to open the exact copy on that drive. Select **Check files** and look for **Files matched**. Make a [backup on another drive](guides/BACKUPS.md). Choose **Done** on the receipt instead if you just want to return to **My models**.

For a single GGUF download, look for **Check Ollama or LM Studio** on the receipt. This reopens the saved copy on the destination drive so you can [estimate space or compare a local copy](guides/INTEGRATIONS.md#try-qwen-in-the-mac-app). Opening the form does not start a model, contact a service or approve another copy.

To check whether the vault itself can run the model, select **Check offline chat readiness** on the successful file report. Choose **Check this model**. If you have a compatible single-file GGUF and the vault has no runtime approved for chat, look under **Use a local app** and choose [Check Ollama or LM Studio](guides/INTEGRATIONS.md#try-qwen-in-the-mac-app). You can estimate storage or compare a local copy while offline. A file check confirms the saved bytes. It does not start a model or prove it can run.

The gallery checks a downloaded root `tokenizer_config.json` up to 1 MiB for an embedded chat template before sealing the archive. This checks for a template without executing it. Older signed records are unchanged. After a successful save the gallery clears verified scratch files for that transfer. Keep interrupted jobs in place for resumption.

### Discover other models

- Type a model name and choose **Search Hugging Face** or press Return. You can also paste a public repository URL or an owner/model ID.
- Choose **Browse online** with no search term. Switch between **Most downloaded** and **Recently updated** for up to 50 current repositories per request. Choose **View files** to inspect one. **Back to catalog** is local.
- For another public file host, choose **Direct link**. Enter an HTTPS file URL without credentials or query parameters. Supply a trusted SHA-256 when available. Review contacts the host. A file link saves one file, so use a repository or local folder for models needing companions.
- Choose **Import folder** for preservation or [**Import chat GGUF**](guides/SOURCES.md#import-a-local-gguf-for-chat-checks) to check a complete local GGUF model for offline chat. Under **On this Mac**, choose Ollama, LM Studio or the Hugging Face cache to inspect a library before copying a model.

Online actions use anonymous requests. Restricted repositories may require separate access through the publisher. The gallery does not send a saved token or execute downloaded files. `RELIQUARY_OFFLINE=1 ./desktop/run` disables online actions in the app. The bundled catalog, local folders and local library imports remain available.

## Set up the CLI once

Run these commands from the repository root in a single terminal. They build the CLI and show registered vaults. Run commands one at a time so you can read each preview before proceeding.

```sh
cargo build --locked -p rlq-cli --bin rlq
RLQ="$PWD/target/debug/rlq"
"$RLQ" vault list
```

Choose an absolute physical path. For a new vault, choose a folder that does not exist yet under an existing private folder. Use APFS on macOS or a local filesystem such as ext4 on Linux. A mounted external drive can give you more space. Replace the example with the actual location you want. If you already have a registered vault, set `V` to its path and skip creation.

```sh
V="$HOME/ReliquaryModels"
"$RLQ" vault create "$V" --dry-run
"$RLQ" vault create "$V"
```

The last command asks for approval in an interactive terminal. Keep the profile containing your local keys outside the vault. If you set `RELIQUARY_HOME` for the gallery, use that same absolute path here. Set `RLQ` and `V` again in a new terminal.

## Choose one model

These examples require internet access. If you previously enabled offline mode, use `unset RELIQUARY_OFFLINE` in this terminal when ready to contact Hugging Face. A bare name searches for candidates. Before approving a download, [review the plan](#read-the-plan-before-approving). A dry run checks the selected source and estimates space without saving weights.

### Qwen

```sh
"$RLQ" save qwen
"$RLQ" --vault "$V" save qwen --variant chat --dry-run
"$RLQ" --vault "$V" save qwen --variant chat
```

The built-in chat selection currently points to [Qwen2.5 1.5B Instruct GGUF](https://huggingface.co/Qwen/Qwen2.5-1.5B-Instruct-GGUF). Use `original` for the original selection or `both` to keep two separate archives. The chat selection describes a file format. Saving does not launch a model.

For the **Qwen 3.5** card, use `qwen3.5` as the name. To select the exact file and revision used in the Mac walkthrough, run the following commands instead.

```sh
REPO="unsloth/Qwen3.5-2B-GGUF"
REV="f6d5376be1edb4d416d56da11e5397a961aca8ae"
FILE="Qwen3.5-2B-Q4_K_M.gguf"
"$RLQ" --vault "$V" save "$REPO" --revision "$REV" --variant "$FILE" --dry-run
"$RLQ" --vault "$V" save "$REPO" --revision "$REV" --variant "$FILE"
```

### DeepSeek

The following example selects one compact Q4_K_M quantization of the distilled 1.5B model from [Unsloth](https://huggingface.co/unsloth/DeepSeek-R1-Distill-Qwen-1.5B-GGUF/tree/main). It is a third-party conversion.

```sh
REPO="unsloth/DeepSeek-R1-Distill-Qwen-1.5B-GGUF"
REV="3cb4d15544a2a5e07439592b9a0965b6445fbd34"
"$RLQ" --vault "$V" save "$REPO" --revision "$REV" --variant Q4_K_M --dry-run
"$RLQ" --vault "$V" save "$REPO" --revision "$REV" --variant Q4_K_M
```

For [DeepSeek's original weights](https://huggingface.co/deepseek-ai/DeepSeek-R1-Distill-Qwen-1.5B), preview this larger selection instead.

```sh
"$RLQ" --vault "$V" save deepseek-ai/DeepSeek-R1-Distill-Qwen-1.5B --revision main --variant original --dry-run
```

### Other public repositories

For the same small model as the gallery’s SmolLM2 Safetensors card, preview the pinned revision below. After checking the file list and destination, run the last command and review the prompt.

```sh
REPO="HuggingFaceTB/SmolLM2-135M-Instruct"
REV="12fd25f77366fa6b3b4b768ec3050bf629380bac"
"$RLQ" --vault "$V" save "$REPO" --revision "$REV" --variant original --dry-run
"$RLQ" --vault "$V" save "$REPO" --revision "$REV" --variant original
```

For another model, change both the repository and the revision. Use `main` for an initial preview if you don’t yet know the commit. Use `--variant gguf` for a preferred GGUF family or an exact supported quantization. Omitting the variant can select an entire repository, including multiple copies at different precisions.

## Read the plan before approving

- Check the uploader, repository, licence, selected files, revision, destination and available space. Public weights can have different terms. Access restrictions still apply.
- For a reproducible save, replace `main` with the full 40-character commit shown by the preview. The branch can change between commands. Repeat without `--dry-run` and approve only if the displayed selection matches.
- The peak estimate includes temporary files, recovery data and retries. Another 2 GiB must remain free. Use the preview for your selection, since the space needed can be several times the download size.
- After interruption, repeat the preview with the same vault, commit and selection. The CLI checks the source and revalidates staged ranges. Keep the staging files intact.

## Verify and back up

```sh
"$RLQ" --vault "$V" list
```

Copy the model ID from the list. Use that ID in the next commands. A full read-only check can run without network access.

```sh
MODEL="replace-with-model-id"
"$RLQ" --offline --vault "$V" check "$MODEL" --no-repair
```

Look for `The complete check passed.` and zero damaged blocks. For a second copy, use a different physical drive. Set `B` to the actual path on that drive. The example uses a macOS mount point. On Linux your drive might be under `/media` or `/mnt`. Skip creation if the backup vault is already registered.

```sh
B="/Volumes/Backup/ReliquaryModels"
"$RLQ" vault create "$B"
"$RLQ" --vault "$V" copy "$B" --model "$MODEL" --dry-run
"$RLQ" --vault "$V" copy "$B" --model "$MODEL"
"$RLQ" vault list
```

Use the backup **vault ID** from the last command to verify both copies. Two folders on one drive can both pass file verification while sharing a single point of failure.

```sh
BACKUP_ID="replace-with-backup-vault-id"
"$RLQ" --vault "$V" list "$MODEL" --verify-backup "$BACKUP_ID"
```

On macOS, open `./desktop/run` from the same terminal and select the vault under **Drives** to see your models.

For [direct HTTPS files](guides/SOURCES.md#save-a-public-https-file), [local imports](guides/SOURCES.md#discover-existing-models), or [interrupted transfers](guides/SOURCES.md#retry-a-download), see the source guide.
