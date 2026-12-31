# Import local files and download from other sources

[Reliquary AI](../../README.md) · [CLI setup](CLI.md)

Start with the [Qwen and DeepSeek walkthrough](../MODEL-DOWNLOADS.md) for the gallery or CLI. Use this reference for existing libraries, file selection, authentication and interrupted transfers. A remote preview can send a query or file request even with `--dry-run`.

- [Save a local folder](#save-a-local-folder)
- [Import a local GGUF for chat checks](#import-a-local-gguf-for-chat-checks)
- [Discover existing models](#discover-existing-models)
- [Archive files from Hugging Face](#archive-files-from-hugging-face)
- [Select files and pin a revision](#select-files-and-pin-a-revision)
- [Retry a download](#retry-a-download)
- [Optional Hub credentials](#optional-hub-credentials)
- [Save a public HTTPS file](#save-a-public-https-file)
- [Check an alternative for a missing public Hub file](#check-an-alternative-for-a-missing-public-hub-file)
- [Limit download speed or set a schedule](#limit-download-speed-or-set-a-schedule)
- [Check for source updates](#check-for-source-updates)

## Save a local folder

Select a [vault](CLI.md#choose-a-vault) and choose one folder containing just the files you want to preserve. Review hidden files and private data before copying. Replace the path in both save commands. Use the same name when you check the result.

```sh
rlq --offline save "/absolute/path/to/model" --name sample --dry-run
rlq --offline save "/absolute/path/to/model" --name sample
rlq --offline check sample --no-repair
```

The original folder stays in place. If a copy stops, follow the [interruption guide](BACKUPS.md#resume-a-partial-copy).

## Import a local GGUF for chat checks

If you already have a GGUF on your computer, you can check its suitability for offline chat without downloading it again.

1. Put **one model** in a folder. Include every shard of a split model and keep its licence and model card. Leave out other weight sets. Reliquary AI copies the entire folder, including hidden files.
2. In the Mac app, select the destination vault and choose **Browse → Import chat GGUF**. Pick the folder, review the files and storage cost, then approve the copy.
3. Open the saved model in **My models** and choose [Check offline chat readiness](RUNTIMES.md#check-the-runtime-for-a-model).

The equivalent CLI steps use a new name so you can distinguish this copy from any existing archive.

```sh
rlq --offline add "/absolute/path/to/model" --source folder-chat --name local-chat --dry-run
rlq --offline add "/absolute/path/to/model" --source folder-chat --name local-chat
rlq --offline run local-chat --dry-run
```

The primary GGUF must declare a tokenizer and include a chat template. An external configuration file cannot replace either. The check reads metadata without evaluating the template. A successful import leaves the model untested. It grants no execution permission and does not establish the publisher’s identity or licence terms.

For incomplete files, several weight sets or an archive you simply want to preserve, use **Import folder** or omit `--source folder-chat`. An existing archive stays unchanged. Importing the same folder for chat creates a separate copy and consumes additional space.

## Discover existing models

In **Browse**, select **Ollama**, **LM Studio** or **Hugging Face cache** with a vault connected. Choose **Find models** for the standard location or **Choose folder** for a custom library. Search the results by model name, folder or snapshot ID. For an Ollama import made by Reliquary AI, you can paste the tag from its receipt.

Filtering stays on your device. Select a result to review its source and destination before saving. To check whether a copy matches a model already in the vault, use the [local app comparison](INTEGRATIONS.md) instead.

`rlq add --discover` reads the configured Ollama and Hugging Face cache
locations and the standard LM Studio model directory. No vault is required.
The list contains local paths and unverified candidates. Keep it private.
Use `--source ollama`, `--source hf_cache` or `--source lmstudio` to narrow
the search. For a custom Ollama or Hugging Face cache, supply its root
as the folder too. The commands do not run any model or import automatically.

Preview an entry using the folder and item returned by discovery.

```sh
rlq add /path/to/ollama/models --source ollama --item manifests/registry.example/team/name/latest --dry-run
rlq add /path/to/models--team--name --source hf_cache --item COMMIT --dry-run
rlq add /path/to/publisher/model --source lmstudio --dry-run
```

Replace COMMIT with the full snapshot ID. Generate a fresh preview for older
Hugging Face cache plans. The preview now identifies the snapshot directory
and the blob selected by each link. Imports recheck these before completion,
including on retries. Keep the source still during import. If the cache
manager replaces a snapshot, inspect the new selection before approving it.
The LM Studio parser has only synthetic coverage here.

## Archive files from Hugging Face

### Compare editions in the Mac app

1. Open **Browse** and choose **Compare editions** under one of the four models in the table below. You can read the two repository names offline.
2. Choose **Check sizes online** to request public metadata from Hugging Face. Compare the uploader, revision and licence for each edition. This step downloads no weights.
3. If you haven’t selected a vault, use **Drives** to choose one and reopen the comparison. Choose **Chat GGUF** for a compact copy, **Publisher original** for the original files, or **Both editions** to keep each separately. For SmolVLM, **GGUF with image projector** includes the matching image component. **Both editions** leaves that component out.
4. Check the destination, download size and peak space before approving. Use **Open saved model** on the receipt to inspect each copy. If the transfer stops, compare the editions again. Reliquary AI checks existing copies before skipping their downloads.

### Compare editions in the CLI

Search by name without creating a vault. For a curated name, Reliquary AI requests public metadata for two pinned repositories on Hugging Face. Other names send the search term to the Hub. Search does not use your token or download weights.

| Name | Chat selection | Original publisher |
| --- | --- | --- |
| `qwen` | Qwen2.5 1.5B Instruct Q4_K_M | Qwen |
| `qwen-coder` | Qwen2.5 Coder 1.5B Instruct Q4_K_M | Qwen |
| `qwen3.5` | Qwen3.5 2B Q4_K_M uploaded by unsloth | Qwen |
| `smolvlm` | SmolVLM 500M Instruct Q8_0 uploaded by ggml-org | HuggingFaceTB |

Choose a registered vault before saving. Compare the chat and publisher selections, then preview one option.

```sh
rlq save qwen
rlq save qwen --variant chat --dry-run
rlq save qwen --variant original --dry-run
rlq save qwen --variant both --dry-run
rlq save smolvlm --variant images --dry-run
```

The images selection adds the matching F16 projector. The `both` option saves the text chat selection and original files as two separate seals. Review the total space and each revision before approving. If a later transfer fails, check the reported sealed sources and run `rlq list` before retrying with fresh approval. These are file selections. Real chat and image generation remain unqualified.

When you retry a Hub, family or pack save, the CLI still checks access and metadata online. It can skip downloading an exact copy already sealed on this vault, even if you removed the transfer cache. It reads the local files and recovery data again, which can take time. Review the remaining download size and approve a fresh plan. If verification reports damage, check the existing copy before retrying.

For a different revision, filtering, schedules or optional authentication, specify a repository directly.

## Select files and pin a revision

In **Browse**, open a Hugging Face repository and check the full revision. Leave the file filters empty for the usual selection. To customize it, open **Advanced file filters** and enter one pattern per line in **Include** or **Exclude**. Each box accepts up to 32 lines and 4,096 UTF-8 bytes. Use forward slashes and paths relative to the repository.

- With **Entire repository**, an include list limits the archive to matching paths. For example, enter `docs/**` and `README.md` on separate lines to save just the documentation from a repository that contains both. This archive alone cannot run a model.
- With a GGUF or **Original Safetensors** selection, includes add files to the default set. Keep required weights, shards and companion files. Choose a different GGUF from the menu to change quantization.
- Exclusions win when both lists match. For example, exclude `docs/drafts/**` to omit drafts from the documentation archive. Every pattern must match a path. Remove unmatched patterns if review fails.

Choose **Review download**. Check the selected files and destination, then inspect skipped paths by reason and size. Editing your filters cancels the previous review. Review the new totals before approving.

For the same workflow in the CLI, start with a preview.

```sh
rlq save Qwen3-0.6B
rlq save Qwen/Qwen3-0.6B --revision main --dry-run
```

Check the uploader, commit, byte counts and paths in the preview. The default archive includes all files, possibly multiple weight formats. Repeat `--include '*.safetensors'` or `--exclude '*.bin'` with different patterns to narrow selection. Exclusions win. A single star matches within a path component, a double star can cross directories and a question mark matches one character within a component. Use the same arguments for approval. Pin the full commit for retries. On Unix press Ctrl+C once to cancel an active remote download (exit 130). A second press stops immediately. Repeat the preview and approve a new plan for the same pinned selection. The previous approval is single-use, and previously synced parts are checked before reuse. A failed publisher check, a corrupted checkpointed range or an ignored resume offset can cause one fresh transfer of that file at the same pinned revision. The plan reserves up to one additional copy for retries. A second failure stops the save. Retained parts consume space. For unconstrained digest-pinned Hub files above 256 MiB, up to four 8 MiB requests run concurrently for one file at a time. Only complete, validated batches reach the checkpoint writer. A short stream retries from the last synced 8 MiB boundary. A server that ignores a range triggers an isolated single-stream attempt. A 416 response rechecks the pinned revision and requires a new plan. Connection and stream errors share a ten-failure limit between checkpoints. Backoff adds jitter and honours longer server waits. Access restrictions stop the operation.

Choose a smaller set with `--variant gguf` for one preferred GGUF family, an exact label such as `--variant Q4_K_M`, or an exact GGUF path. Use `--variant original` for the repository’s safetensors and related files. This describes the files in that repository. It does not establish who created them. These selections retain companion files and reject filters that would remove required parts. A missing shard, conflicting GGUF headers or inconsistent safetensors index blocks that selection. Use the default `--variant archive` for inert preservation of incomplete or unrecognised formats.

The preview groups omitted files by reason and shows their combined size. Use `--details` or `--json` for each path and exact byte count. The public reference points to the pinned repository. For Apache 2.0, MIT and CC BY 4.0 labels, the preview includes a local reminder and a link to the licence. No licence site is contacted. For other labels, review the terms in the repository. Make a new preview if an older plan lacks these fields.

Licence labels never filter local saves. Check the terms yourself before use or sharing. Private and gated repositories, unsupported origins and files without usable publisher evidence are unavailable in this build. A selected archive may lack required companions. It carries no execution or compatibility guarantee.

On Mac, choose [**Reliquary AI → Work Offline…**](../../desktop/README.md#work-offline) after current work finishes. Reviews, drafts and chats close. Quit and reopen the app normally to use online actions again. The CLI keeps its own settings. Set `RELIQUARY_OFFLINE=1` to disable remote requests at launch or build with `cargo build -p rlq-cli --no-default-features --locked --release` for local use.

## Retry a download

If a Hugging Face download stops or pauses in the Mac gallery, keep the
partial files on the drive. Choose **Review interrupted download** to
reopen the picker immediately, or **Save settings for later** to return
after restarting the app.

1. Connect and select the original vault. In **Browse**, choose
   **Saved download settings**. You can also find this under unfinished work.
2. Choose **Review interrupted download**. Check the repository, pinned
   revision, variant, filters, speed limit and hours offline.
3. Choose **Check files on Hugging Face** to refresh the file list online.
   Adjust the settings if needed, then choose **Review download**. Check the
   files and destination before approving. Reliquary AI rechecks saved progress
   before reusing it.

You can keep one shortcut per private profile. Saving it creates a local
signing key if needed. It stores your choices on this computer, including
any filter text. It contains no account credentials or permission to download.
Once the job finishes or another attempt replaces it, the shortcut is stale.
Choose **Remove shortcut** and type `REMOVE` to clear the settings. This leaves
models and partial files untouched. If you closed the original message
without saving, select the same revision again.

For a direct HTTPS link or alternative source, choose **Review interrupted
download** before closing the message. The app reopens your link, checksum,
source details and schedule without contacting the site. Review the download
again to check the source, then approve the new plan. Closing the message
discards this form. Links cannot be saved as shortcuts.

When the Hub returns an already expired delivery link with a clear expiry
time, signature and key ID, the CLI can request the same pinned file once
more. Both the Hub date and local clock must indicate expiry. A denial,
sign-in challenge or ambiguous expiry stops the transfer.

If an approved single download pauses, hits a storage limit or you interrupt it, use the new
`--dry-run` command in the error message. Select the same vault, using
`--vault` before `save` if needed. For direct downloads set the shell variable
`RELIQUARY_SOURCE` to the original HTTPS URL. The command keeps that link
out of error output. Hub previews request the previously resolved commit.
For a storage limit, check free space, your quota and the maximum file size first.
Keep the staged files. A different vault requires a separate preview.
The `--resume-check` value checks for accidental changes to the input, local
profile, vault and reviewed metadata. If you replace the profile folder or
change the host identity, make a new preview. Plans saved before profile
identity checks were added also need a new preview. The retry command
grants no authority. Review the
preview before replacing `--dry-run` with `--yes`. If the check fails, inspect
the vault and start a new preview using the original pinned source.

## Optional Hub credentials

Anonymous requests ignore `HF_TOKEN`. For an authorised request, add `--use-hf-token` after `save OWNER/MODEL` in both preview and approval. This sends the environment token to the official Hub immediately for metadata, including during preview. On Unix, also pass `--allow-hf-token-file` to permit the private `~/.cache/huggingface/token` file when the environment variable is absent. The two flags together authorise use during preview. A present but invalid environment token stops the request. Changing the credential source requires a new plan. Redirects receive no token. Keep the token out of arguments and plan files. This option does not enable private archives or accept gated terms.

## Save a public HTTPS file

Use a public link with a non-sensitive path and filename. Previewing contacts the server. The following example uses a placeholder domain. Replace it with the publisher's direct binary URL and supply a trusted SHA-256 digest when available.

```sh
rlq --vault /path/to/vault save https://models.example/weights.bin --name sample --sha256 "$DIGEST" --dry-run
rlq --vault /path/to/vault save https://models.example/weights.bin --name sample --sha256 "$DIGEST" --yes
```

Omit the digest option when no independent checksum exists. In that case an intact seal confirms only the bytes originally received. This saves one file for preservation. It does not fetch companions. With an independent SHA-256, a strong ETag and byte-range support, repeat the save to reuse verified 8 MiB checkpoints. Other interrupted transfers restart from byte zero in separate staging. A direct-file plan allows up to one additional file size across all ranges and full-stream retries. Bytes already received count even if the connection broke during the first few kilobytes. The client rechecks access and the reviewed metadata before opening another full stream. It pauses if the remaining allowance cannot cover a complete file or after ten consecutive transient failures. Staged data may remain. Preview and approve each new location separately. Stop at a sign-in, permission or terms requirement and resolve it with the publisher.

A supplied SHA-256 allows one fresh download if the checksum differs. The plan
shows the extra allowance. A second mismatch leaves both attempts unpublished.

## Check an alternative for a missing public Hub file

Use only an independently authorised, public HTTPS location. The example
requires a full Hub commit, one exact Hub path, a matching filename and the
published SHA-256. Previewing contacts the Hub first. A private repository,
access challenge or ambiguous absence stops the request.

### Save a verified alternative on Mac

1. Select the destination vault. In **Browse → Direct link**, choose **Verify an alternative for a missing Hugging Face file**.
2. Paste the public HTTPS link. Enter the original repository (for example, `OWNER/REPO`), its full 40-character commit and the exact path within that revision, such as `folder/weights.bin`. Use the SHA-256 published for the original file. A checksum supplied only by the alternative host is insufficient.
3. Choose **Check both sources**. Reliquary AI checks the original Hub metadata and file availability before contacting the alternative host. No model bytes are saved by this review.
4. In **Review alternative download**, check the source, checksum, destination and required space. Choose **Save separate archive** to download. Keep your original files until the saved copy passes verification.

### Preview the same download from the CLI

```sh
rlq save https://models.example/weights.bin --alternative-for OWNER/REPO --revision "$COMMIT" --include folder/weights.bin --sha256 "$DIGEST" --dry-run
```

Review the separate plan before approval. The Hub must still publish the
same digest and file size and report the pinned object missing. A successful
save creates a web archive. It never replaces a Hub selection. If access
requires permission, use the official repository page to resolve it.

## Limit download speed or set a schedule

In the gallery, open **Download speed and hours** after choosing a file set or entering a direct link. Enter a whole number from 1 to 10,000 MB/s, or leave the speed blank for unlimited transfers. Set both times to restrict downloads to a daily window. For example, choose **Start at** 22:00 and **Pause at** 07:00 for overnight downloads. Check the hours on the review screen and keep the app open. The settings apply only to that download. For a direct link, supply the file’s SHA-256 before setting hours.

In the CLI, use `--limit 5MB/s` on a Hub or direct HTTPS save. The limit applies to payload bytes and allows short bursts after checkpoint writes. Hub and resumable direct saves also accept `--between 22:00-07:00`. For a direct save, supply `--sha256 DIGEST` and use a server that supports byte ranges with a strong ETag. The client checks the window even while waiting for response headers or stalled payloads. It closes the interrupted transfer, retains completed checkpoints and checks the source again before resuming. Constrained transfers use one stream. The local time window applies to weight transfers. Metadata requests can occur while planning. Keep the process open during a scheduled pause.

## Check for source updates

Daily alerts are off by default. They apply to one vault and the current list of sources. Opening the Mac app or browsing its bundled catalog never starts an automatic check.

### Manage daily alerts on Mac

1. Select your vault and open **Browse → Source changes → Review daily alerts**.
2. Review the public Hugging Face repositories and saved revisions. The list includes repositories saved for later on this computer, even if you added them while using another vault.
3. Choose **Enable daily alerts** to allow future checks when you open the CLI dashboard or run `rlq open` online. Saving the setting works offline and makes no request.

If you see **Sources changed**, checks pause for the changed list. Choose **Review new sources** to approve that list, or **Turn off daily alerts** to withdraw permission. You can turn alerts off while offline. To make a single check in the gallery, choose **Review sources** instead.

### Manage the same setting from the CLI

In a registered vault, run
`rlq settings set source-alerts on --dry-run` to review the exact public
repositories and pins. Repeat without `--dry-run` to approve. The interactive
dashboard and `rlq open` can then send those names and revisions to Hugging
Face without credentials, at most once every 24 hours per vault. A failed
attempt also counts. Changes to the list require another review. Use
`--offline` to skip requests or `rlq settings set source-alerts off` to revoke
consent. Review local transition history with `rlq settings get --details`.
No background service runs and no files are fetched automatically beyond
source metadata.

A source check shows the saved revision separately from the repository’s current
default. A missing-revision notice means the public metadata endpoint specifically
reported that revision missing. Access challenges, redirects and ordinary missing
pages cannot establish that a saved revision disappeared. A cut, oversized or
ambiguous error message leaves the result uncertain. Keep your local copy.
No automatic update or removal follows a notice.
