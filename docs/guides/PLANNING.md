# Plan storage, estimate memory and inspect conversions

[Reliquary AI](../../README.md) · [CLI setup](CLI.md)

Use these previews before downloading another copy or choosing a smaller file. Memory estimates depend on the information in the model files and the hardware assumptions you supply. They cannot establish whether a model will run.

- [Plan storage in the macOS gallery](#plan-storage-in-the-macos-gallery)
- [Check public sources](#check-public-sources)
- [Use a starter pack](#use-a-starter-pack)
- [Preview a model comparison](#preview-a-model-comparison)
- [Planning commands](#planning-commands)
- [Estimate memory without starting a model](#estimate-memory-without-starting-a-model)
- [Remember or clear memory fit](#remember-or-clear-memory-fit)
- [Inspect a smaller model or conversion kit](#inspect-a-smaller-model-or-conversion-kit)

## Plan storage in the macOS gallery

Open a vault, then choose **Browse → Plan storage**. To compare drive sizes before buying one, leave **Hypothetical separate drive** selected. Enter the capacity in decimal GB, choose which uses matter to you and select **Calculate plan**. The check reads local files and a dated catalog. It works offline.

- Choose a connected second vault to cap the budget by its current free space. If the drives might share physical storage, the planner leaves backups out of that budget.
- Use **Adjust plan** to compare prioritizing backups with covering more uses. The budget leaves 2 GiB free and excludes runtime files by default. A proposed backup still needs a separate review and verification.
- Expand **Files and space** for the exact revision and files. **Save for later** stores the repository name only after review. The repository can change, so reopen the plan to use the exact catalog revision.

### Include a runtime

Under **Local runtime**, choose how to account for the software that runs your model. Enter the exact version, select the platforms you need and supply a public key you verified independently. Never enter a private key.

- **Estimate from a signed folder** opens a folder picker when you calculate. Choose the bundle containing the signed inventory and archives. The planner reserves peak installation space before allocating the rest to models and backups. If the runtime alone exceeds the budget, check the shortfall and try fewer platforms or a larger drive.
- **Check an installed runtime** verifies files already on the destination and charges no additional space. With a hypothetical drive, this checks the current vault and excludes the cost of copying the runtime. Use a signed folder to budget for a fresh installation.

For the same folder estimate in Terminal, replace the example paths and version and set `PUBLIC_KEY` to the verified public key.

```sh
rlq --offline --vault /path/source save --plan 250GB --for coding --to /path/target \
  --engine-version v1.2.3 --engine-target macos-arm64-metal \
  --verify-key "$PUBLIC_KEY" --engine-from /path/to/bundle
```

Omit `--engine-from` to check an installed version. The plan neither installs nor starts a runtime. Review [runtime installation](RUNTIMES.md#store-an-independently-signed-runtime-set-offline) separately.

### Download a recommendation

1. Choose **Download options** under a recommended model. Check the destination. A plan with a second vault uses that vault. A hypothetical plan offers the currently open vault.
2. Set a speed limit or download hours if needed. Choose **Review download** to check the selected revision on Hugging Face anonymously. This is the first online step.
3. Check the current licence, files, destination and peak space. A vision recommendation includes the matching projector. If the selected files or their checksums differ from the catalog, the review stops. No other version is substituted.
4. Choose **Download to** followed by your vault name to approve the transfer. When it finishes, close the receipt to open the destination library. Open the saved model to check its files or make a separate backup.

## Check public sources

In **Browse → Source changes**, you can read the last 512 changes recorded in this profile across vaults, even offline. Checking public sources does not update or delete a saved model.

1. Choose **Review sources** to see the exact list of Hugging Face repositories and revisions. The list combines verified records in the open vault with repositories saved for later on this computer.
2. Choose **Check now** only if you want to share those names and revisions with Hugging Face. It checks public metadata without credentials. You can stop a check, though requests already sent cannot be withdrawn.
3. Compare the saved revision with the current default. The first confirmed observation sets a baseline. Only later changes enter the history. An uncertain result leaves that baseline intact. A restricted source or missing revision is a reason to check your local backups.

The gallery checks sources only when you request it. To allow checks when you open the CLI, [review daily alerts](SOURCES.md#manage-daily-alerts-on-mac) separately. A check handles up to 128 distinct repository and revision pairs. A positive result does not guarantee you can download the files.

## Use a starter pack

A starter pack is a TOML file listing exact Hugging Face revisions, files, sizes and SHA-256 checksums. It contains no weights. You can use it to recreate a collection on a second computer that has internet access. For an offline transfer, [make a backup](BACKUPS.md) instead.

### Download from a pack

1. Open the vault that should receive the models. Choose **Browse → Starter packs → Open a pack** and select the TOML file.
2. Read the list offline. Treat the title and notes as statements by the pack author. Check the repository names before contacting Hugging Face.
3. Choose **Review just this model** for a single entry in a larger pack, or **Review full pack**. This looks up the selected public revisions anonymously.
4. Check the licences, destination, included files and space requirements. Approve the download only if the selection matches what you want.
5. On the receipt, find the source and variant you want. Choose **Open saved model** to see that exact copy, including a copy reused from your vault. For eligible GGUF files, choose **Check Ollama or LM Studio** to [review local options](INTEGRATIONS.md). Opening the form does not import or run the model.

Each model is verified separately. If a later download fails, check your library before retrying. Reopen the same pack and review it again. Reliquary AI can reuse an intact, verified selection in the same vault. It stops if the pinned files no longer match.

### Export a pack

Choose **Browse → Starter packs → Export pack**. Select a private folder outside all vaults, sealed models, recovery exports and the Reliquary AI profile. Review the destination and confirm to create **reliquary-pack.toml**. Existing files will not be overwritten.

Both the app and CLI protect remembered vault locations even when a drive is disconnected. If the destination changes after preview, choose a separate folder and review the export again.

Export includes the whole vault. It requires 1–128 verified, reproducible Hugging Face selections. A local-only model or a direct download prevents export. Check the repository names and filenames before sharing, especially if they reveal a private project.

## Preview a model comparison

Save this example as `tasks.yaml` in a local folder.

```yaml
name: City names
settings: {temperature: 0, seed: 42, max_tokens: 800}
tasks:
  - id: cities
    prompt: "Return three city names as a JSON array."
    checks: [{valid_json: true}]
```

1. Open **My models → Compare**. The button appears when the active vault has at least two distinct models.
2. Pick two models and set repetitions to **2**. Choose a blind comparison to plan for hidden model names. Leave the optional runtime fields blank unless you have an independent public key and an exact stored version.
3. Select **Choose YAML and preview…** and open your file. The example plans four responses with a combined limit of 3,200 output tokens. **Change selection** lets you adjust the plan.

The preview reads prompts in memory. The gallery receives counts and settings without the prompts or file path. No inference runs and no report is saved. If a model fails the preliminary checks, use **Check offline readiness** to investigate. An inventory match alone cannot confirm that a runtime will start.

Choose 2–8 distinct models, 1–10 repetitions and up to 100 tasks in a file no larger than 256 KiB. Keep the total at or below 1,000 responses. The CLI equivalent is in the table below.

### What happens after preview

**This build can preview a batch. No bundled runtime is approved to execute it yet.** A signed inventory match alone will still give you “No prompts were sent.” You can keep your YAML and reuse it once a compatible runtime is approved.

On an Apple silicon Mac, **Review on Mac…** appears only when every selected model passes the checks and the exact runtime is approved and cached. Choosing that button opens a separate native window.

1. Check the vault ID, model and runtime digests, settings, number of responses and expiry. Enter the full displayed hash to start. Changing the YAML file or the drive invalidates the review.
2. Keep the drive attached. **Stop comparison** cancels the run. To retry, choose the file again.
3. Read the replies and check results in the private results window. **Close without saving** discards the results. **Review saving this view** omits model IDs and timing data from a blind report. To include the model identities, enter all slot numbers in order of preference and choose the ranking option. Replies can still hint at their origin.
4. Saving requires a second hash. Open the displayed folder under [your local profile](CLI.md#find-your-profile) to read `report.html` or use `report.json`. Both files contain your prompts and the replies. Keep them private.

The offline CLI has a separate review for execution. With an approved runtime in the local cache, replace the example vault path, names, public key and version, then run from an interactive terminal.

```sh
rlq --offline --vault /path/to/registered-vault compare tasks.yaml \
  --model first --model second --repeat 2 --blind \
  --runtime-key ed25519:PUBLIC_KEY --engine-version v1.2.3
```

1. Check the selected vault, model and runtime digests, task batch, settings and limits. Enter the displayed hash within 30 minutes to start. Press Enter to cancel. The CLI rejects automated confirmation.
2. Each model receives the same tasks in order. Prompts and responses appear in terminal scrollback. Use a private terminal. Blind mode hides identifying metadata, but an answer may still give away its source.
3. Press Enter to finish without saving. Type `save` to review saving the displayed results. For a blind run, you can instead rank every slot from best to worst, such as `2 1`. This prepares an **identified** report that includes the ranking.
4. Review the destination. Saving the private JSON and HTML files requires the second hash. The files include prompts and replies. Press Enter to skip saving.

### Ask another model to rank the replies

Judging is optional and off by default. It requires the same approved offline runtime as the comparison. Choose a different model with different contents. A second copy of a model in the comparison cannot serve as judge.

- On an Apple silicon Mac, select **Local AI judge (optional)** before choosing the YAML file. If you then add that model to the comparison, the app clears the judge selection.
- In a terminal, add `--judge MODEL_ID` to the interactive command above. Use the exact ID from `rlq list`. Omit the flag for a dry run.

After the comparison, you’ll see a **separate approval** for sharing the task prompts, checks and numbered replies with that local model. Cancel this step or press Enter in the terminal to read the original replies without judging. If a task and all its replies are too large to send together, the app skips judging and keeps the original results.

The judge suggests an order for each task, best first. It can be wrong. Its suggestions never lock your ranking or save a report. If you approve saving, the report includes any suggestions. A blind report omits the judge’s identity.

### Manage saved comparison reports

Open **Drives → Comparison reports** on Mac. Reports live in [your local profile](CLI.md#find-your-profile) and remain available when the vault is disconnected. The list shows an ID, the original combined size and the status of each verified report. It keeps prompts, replies, rankings and file paths private.

- Choose **Show in Finder** for a saved or trashed report. Check the ID and status in the Mac confirmation. Finder may show your profile location and nearby filenames on screen. Choose **Cancel** to keep them private. After approval, Reliquary AI checks the report again and asks Finder to select its folder. Neither report file opens. Trashed folders have hidden names. If Finder hides the folder, restore the report first.
- Choose **Move to trash** to set a report aside. Choose **Restore report** to bring both files back.
- To remove a trashed report, select **Delete permanently** and enter the exact confirmation shown. This removes the HTML and JSON files. A small local verification receipt remains. Your models, original tasks and any separate backups are unaffected.
- If deletion stops midway, choose **Finish permanent deletion** and review the request again. A report in this state may already be missing a file and cannot be restored.

On Unix, use `rlq reports` to list reports and replace `ID` with the full ID. Run `rlq reports locate ID` in a terminal to see the saved or trashed folder without opening it. Choose the command for the change you want.

| Action | Command |
| --- | --- |
| Move a saved report to trash | `rlq reports trash ID` |
| Restore a trashed report | `rlq reports restore ID` |
| Permanently remove a trashed report | `rlq reports purge ID --permanently` |

Check the location and type the requested confirmation within five minutes. Press Enter without typing to cancel. Reports saved before verification receipts were added, modified files and incomplete report folders are unavailable for these actions. Keep the originals and inspect their origin before handling them manually.

## Planning commands

| Command | Current behaviour |
| --- | --- |
| `rlq fit sample --on "32GB Mac"` | Estimate memory without running a model. |
| `rlq check --drill` | Check signed files offline and report outcomes. Exit 6 means the drill is incomplete. |
| `rlq save --plan 250GB --for coding,writing` | Review dated model recommendations and backup costs offline. Add `--to /path/to/registered-vault` for checked replica status, volume-loss risks and a budget capped by current free space. The planner reserves backup space on a selected vault only when the system confirms separate physical disks. Without a destination, the estimate assumes a hypothetical second drive. By default, smaller high-priority backups get space first at their estimated peak byte cost. Use `--broader` to cover requested uses first. Only optional selections use whole-GB rounding. The estimate never counts a proposed copy as verified. Refresh each pinned choice with the displayed dry run in the intended vault. Add a [signed engine estimate](RUNTIMES.md#budget-for-engines) to include runtime costs. |
| `rlq save --later OWNER/MODEL --dry-run` | Preview a private wish. Approve separately to store it. |
| `rlq check --sources --dry-run` | Review the repositories and revisions that would be sent for public metadata checks. Approval permits a network request and private history update. |
| `rlq pack export /absolute/path/pack.toml --dry-run` | Preview export of checked public Hub selections. A local-only entry blocks export. Replacing a reviewed file, even with identical bytes, requires a fresh preview and approval. Keep the pack private unless you choose to share it. |
| `rlq pack save /absolute/path/pack.toml --dry-run` | Review all pinned entries, licences and total download. Add `--index 1` to select only the first. This requests public metadata. Each model is sealed independently. If a later entry fails, inspect `rlq list` and approve a fresh plan to retry. |
| `rlq ask "What fits?" --dry-run` | Show unqualified helper candidates without transmitting the request. |
| `rlq compare tasks.yaml --model first --model second --repeat 2 --blind --dry-run` | Validate the local task file and count models passing preliminary chat and memory checks. Add `--runtime-key ed25519:PUBLIC_KEY --engine-version v1.2.3` to check an exact signed inventory. Neither check authorises inference or writes reports. |

## Read memory measurements in a comparison

In an identified comparison, `peak_bytes` is the highest resident memory the
operating system recorded for the model server through the end of that run.
It includes loading and earlier prompts served by the same process. Compare
models using the same task order. A repeated value can mean that an earlier
prompt used more memory.

Linux can provide this figure for a verified server process. A `null` value
means the measurement was unavailable. The figure excludes separate child
processes and does not measure dedicated GPU memory. Blind results hide
measurements until you lock your ranking. The optional AI judge never receives
the measurements.

## Estimate memory without starting a model

On macOS, open a saved model and choose **Estimate memory**. For the whole vault, open **Drives → Manage → Estimate memory for all models**. Leave the computer field blank for this Mac or enter a description from the examples below. Choose a context length in tokens or leave it blank for the automatic limit. **Calculate estimate** reads the saved metadata and supported GGUF headers offline. A lower bound means the context cache could require more memory. The check never runs a model.

For the verified **Qwen3.5 2B Q4_K_M** copy from **Local AI helpers**, the estimate includes both the fixed recurrent state and the context cache for one conversation. The cache grows in blocks of 256 tokens. A different file with the same name can still show a lower bound. Leave extra room for temporary buffers and saved prompt checkpoints. A memory estimate does not qualify the model as an automatic helper.

Run `rlq fit` to review this vault or `rlq fit MODEL --context 4096` for a
specific model. Use `--on "32GB Mac"`, `--on "16GB laptop"` or
`--on "RTX 4090 + 64GB"` for a hypothetical computer. These memory labels
use binary capacities. Mac here means Apple Silicon. Other hosts use
available system memory until a dedicated graphics allocation is known.

For a hypothetical NVIDIA RTX 40 or 50 series card, an unqualified
model name selects the desktop profile. Add `laptop` for the mobile
profile. Where several capacities exist, include the card's size.
For another card, enter the capacity of one dedicated device directly.

```sh
rlq fit --on "RTX 4090 + 64GB laptop"
rlq fit --on "RTX 4060 Ti 16GB + 32GB"
rlq fit --on "12GB VRAM (6GB free) + 32GB"
rlq fit --on "integrated + 16GB laptop"
```

The graphics estimate reserves 1 GiB from the specified free memory,
or from the card capacity if no free amount is given. Integrated graphics
share system memory. The estimate never adds several GPUs together.
These profiles describe hypothetical hardware. They do not probe devices
or establish that the selected engine supports acceleration.

If you already have a device listing, inspect its IDs and memory figures
without opening a vault. Different backends can list the same physical card.
Choose one ID for an estimate. Use the example that matches your computer.

```sh
rlq fit --list-devices-stdin < devices.txt
rlq fit --device-stdin Metal0 --device-memory unified < metal.txt
rlq fit --device-stdin Vulkan0 --device-memory integrated < devices.txt
rlq fit --device-stdin nvidia1 --device-memory dedicated < memory.csv
```

These estimates use detected system memory and one supplied device row.
Use `unified` for Metal on Apple Silicon. On other hosts use `integrated` for
shared memory or `dedicated` for separate video memory. The listing might
be stale or come from another machine. It cannot establish installed
hardware or backend support.

To compare a hypothetical computer, replace `--device-memory` with `--on`
and include its memory size.

```sh
rlq fit --on "dedicated + 32GB" --device-stdin Vulkan0 < devices.txt
rlq fit --on "integrated + 16GB" --device-stdin Vulkan0 < devices.txt
rlq fit --on "32GB Mac" --device-stdin Metal0 < metal.txt
rlq fit --on "dedicated + 32GB" --device-stdin nvidia1 < memory.csv
```

Use a complete llama.cpp `--list-devices` stdout capture for Vulkan,
CUDA or Metal. For NVIDIA CSV, supply the GPU index, total MiB and free
MiB in that order with no header or units. End each row with a newline.
The limit is 32 devices and 16 KiB. The estimate uses only the selected
row. Device names stay out of the report. This input never runs a tool,
updates remembered hardware or authorises a launch.

Use `rlq fit --context 4096` to compare sets at the same token count.
Each result shows how many weight and companion files it includes.
When a set cannot support that context, its limit appears alongside
the other results. If every estimate exceeds its limit, the command
returns exit code 2 and reports the largest supported context.

When a set is too large, the whole-vault view can suggest a saved
chat model that needs less memory at the same context. The suggested
command checks it on this computer. A single-model query stays scoped
to that model. These estimates cannot establish that a model will run.

## Remember or clear memory fit

In the macOS app, open **Drives → Manage → Memory fit settings** on the active vault. Choose **Remember which models fit** and review the local change. After upgrading memory, choose **Update memory fit** to check for newly fitting models. This is a manual check. Estimates cannot guarantee that a model will run.

For each new match, choose **Check offline chat readiness** to review that exact copy. The app checks the connected vault and the model ID again before opening the form. If two copies have the same name, use the ID shown below each name to tell them apart. The check does not start a model or save a chat.

Choose **Clear remembered fit** and confirm to remove the fingerprint and eligible IDs for this vault. This keeps the vault connected and leaves model files, backups, other vaults and the local activity log intact. The next approved check starts fresh.

For the CLI, the following commands use the current vault. Review each dry run before approving a change.

```sh
rlq fit --remember --dry-run
rlq fit --remember --yes
```

For each new match, the CLI prints a readiness command with the exact model ID. Replace `PATH` with the same vault folder, in quotes if it contains spaces. The command uses `--offline`, `--dry-run` and `--no-history`. In JSON, `newly_fitting` lists the names and `fitting_models` gives their corresponding IDs and content digests. An empty update omits `fitting_models`.

To remove that comparison later, run

```sh
rlq fit --clear-remembered --dry-run
rlq fit --clear-remembered --yes
```

The first update lists eligible chat models that fit installed memory. Later updates
compare against the previous capacity fingerprint and report newly fitting
models once after a hardware change. Only the local catalogue stores that
fingerprint and the eligible IDs. Forgetting the vault removes its comparison
state. The comparison excludes temporary memory pressure, hypothetical
hosts, archive-only selections and rough estimates. It checks newly reported
models for damage and never launches them. Use ordinary `fit` for current
free memory without updating the catalogue.

The default context is at most 8,192 tokens. A rough estimate omits unknown
cache costs and may be too low. Auxiliary weights count towards memory.
Each row distinguishes archive-only or incomplete chat inputs from a declared
chat entry. Compare the working memory with the usable system and graphics
budgets. Shared memory counts once. A shortfall is the additional usable
memory needed under the current estimate. A fit estimate cannot establish
model integrity, compatibility or speed.
The command makes no temporary model copy and runs no external programs.

## Inspect a smaller model or conversion kit

In the macOS gallery, open a saved model and select **Plan a smaller model**. Leave the computer field blank to check this Mac or supply a target such as `16GB Mac`. Choose **Check size limits**. The first limit reflects memory and context. The second also accounts for space on the vault. This reads and checks the original files offline. It never creates or runs a model.

For a GGUF, compare the minimum file size with the second limit. If the minimum is higher, try a shorter context or a computer with more memory, or free space if storage is the constraint. If none of the supported formats can shrink a tensor, changing the computer won’t help. The gallery hides both output choices in these cases. You can still inspect a quantizer or an importance matrix when available.

### Compare a smaller GGUF on a Mac

If the original is an eligible GGUF and the size report leaves room for a smaller file, look for **Check a smaller GGUF**.

- For a file you already have, put just `model.gguf` in a folder outside your vaults and private profile. Select **Choose a folder** and pick that folder. Cancelling returns to the size report.
- For a version already on the same drive, select **Check a saved version**. The list shows confirmed copies whose signed records link them to this original. Dimmed copies fall outside the allowed size range. Select a copy and choose **Check selected version** to verify the files.

Compare the new weight size, estimated memory and required disk space. The report shows the SHA-256 of the weight file and the content ID for the model including retained files such as its licence and model card. A successful check does not establish how the file was produced or how well it will answer. Both checks work offline and leave your files unchanged.

### Check an importance matrix

An importance matrix records which parts of a model were most active during calibration. A quantizer can use it to decide where to preserve more precision. You only need this check if you have a matrix for a specific saved model. You can still check size limits without one.

1. Start with a confirmed, single-file GGUF in F16, BF16 or supported Q8 precision. Use a matrix from a source you trust for that exact model revision.
2. Put only the matrix in a separate folder outside your vaults and private profile. Name the file `imatrix.gguf`. The checker accepts GGUF v3 matrices up to 1 GiB. Renaming an older binary format does not convert it.
3. In the Mac size report, select **Choose matrix folder**. Pick the folder containing the file. On the command line, replace `MODEL` and the example absolute path below.

```sh
rlq shrink MODEL --dry-run --check-imatrix "/absolute/path/to/calibration"
```

If you have independent SHA-256 values for both files, open **Compare expected hashes (optional)** before choosing the folder. Enter the hash of the original GGUF file (the vault content ID covers different data) and the hash of `imatrix.gguf`. Each value needs 64 hexadecimal characters. Uppercase and lowercase both work. To do the same in a shell, set `MODEL_SHA256` and `MATRIX_SHA256` to those values and run

```sh
rlq shrink MODEL --dry-run --check-imatrix "/absolute/path/to/calibration" \
  --model-sha256 "$MODEL_SHA256" --imatrix-sha256 "$MATRIX_SHA256"
```

A mismatch stops the check. Verify the exact model revision and both hashes with your source before retrying. A match confirms the files agree with the supplied values. It cannot identify the publisher. Leave both fields blank or omit both hash options for a structural check only.

The preview also shows the size and SHA-256 of a version with the dataset names removed. Use the **original file hash** when comparing with your source. Different files can yield the same preview hash if only the names differ. Reliquary AI calculates this preview in memory and leaves your file untouched.

Each matrix entry must match a tensor name and its dimensions. A matrix can cover a subset of the model. The check cannot tell whether the matrix was created from these exact weights or whether it will preserve answer quality. The report leaves out calibration dataset names and local paths.

If the check fails, confirm that the folder contains no extra files and that the model is intact. Split models, missing counts, invalid values and incompatible shapes are rejected. This check stays offline and does not save the matrix, run a model or produce a smaller file.

### Check an installed tool on a Mac

1. From the size report, choose **Check conversion kit** for Safetensors or **Check quantizer** for an eligible GGUF. If no matching tools are listed, open **Local runtimes** to [review the stored source and platform files](RUNTIMES.md#inspect-an-engine-inventory).
2. Choose a release and platform. The list shows folders on the active drive. A listing alone does not confirm that the tool is present or usable.
3. Enter the publisher’s public key from an independent source and choose **Check files offline**. The app checks the original model again and verifies the selected files.
4. Compare the signer fingerprint and source manifest hash with your records. A conversion kit report includes the Python version. A quantizer report includes the executable hash, linked library checks and any required CUDA companion.

These are file checks only. They do not launch Python or a quantizer, measure conversion performance or create a smaller model.

### Check from the command line

Use `rlq shrink MODEL --dry-run` to check sealed GGUF tensor types or
the complete safetensors shard map. Q8 shrink targets require quantization
version 2. Conflicting tokenizer data across shards stops the preview.
The budget is free disk space after the
safety reserve. Keep the original and allow additional room for the output,
its repair data and work files. No output estimate is available until the
matching tool has been verified. Quantization may reduce quality.

For a safetensors parent, check a specific installed conversion kit with
`rlq shrink MODEL --dry-run --convert-kit VERSION --target TRIPLE --verify-key KEY`.
Use a public key obtained independently. The JSON report includes the kit and
source manifest digests, signer fingerprint and Python version. This checks
stored files and recovery data only. Nothing runs. Leave out all three options
for a parent-only preview.

For an eligible GGUF parent, inspect an installed quantizer with
`rlq shrink MODEL --dry-run --quantizer VERSION --target RUNTIME_ID --verify-key KEY`.
Use a runtime target such as `macos-arm64-metal`. The JSON report includes
the executable and inventory digests and whether static import checks
matched. The tool has not run, so `quantizer_verified` remains false.

### Read the quantizer release check

The public key you supply verifies the signed inventory. Reliquary AI
separately checks the quantizer against the releases it independently
approves for this computer. The current app ships with no approved
quantizer releases, so **unqualified** is expected even when the files
and private cache pass verification.

| `quantizer.qualification` | What it means |
| --- | --- |
| `unqualified` | The app could not identify an independently approved release for this version and platform. |
| `mismatch` | The signed files or signer differ from the approved release. Check the selected version, platform and source before proceeding. |
| `matched` | The release, build and required library checks match the app’s approval for this computer. Only this result includes a build number. |

The JSON field `quantizer.build` is `null` unless the release matches.
Even a match grants no permission to run the tool. Installing a private
copy leaves the release decision unchanged.

### Check the quantizer’s private copy

The quantizer report also checks for a private copy of the selected runtime
on this computer. Even when you use `--on` to estimate memory for another
machine, the cache check applies to the computer running Reliquary AI.

| Result | What it means |
| --- | --- |
| Verified | `quantizer.cache_verified` is `true`. The files match the signed inventory and `cache_peak_bytes` is zero. |
| Missing | `cache_verified` is `false`. `cache_peak_bytes` estimates the space for a full copy. Allow an additional 2 GiB of free space. |
| CUDA pair | The runtime needs a companion package. The check provides neither a cache verdict nor a space estimate for the pair. |

If the copy is missing, keep the vault connected. On a Mac, choose **Manage private cache** from the quantizer report when the library checks match. You can also preview the copy
from the CLI using the same version, runtime target and independently
verified public key.

```sh
rlq --offline engines cache VERSION RUNTIME_ID --verify-key KEY --dry-run
```

Check the destination, signer fingerprint, file list and space available.
Follow the [private copy instructions](RUNTIMES.md#manage-private-runtime-copies)
to approve the copy, then repeat the quantizer check. Unresolved library
dependencies block copying. A damaged private copy stops the check even
when the vault copy is intact.

### Allow space for temporary quantizer files

A verified private copy can show **0 B** of additional cache space while
the quantizer still needs temporary space. When one signed archive contains
the tool and its required bundled libraries, and the library checks match,
the report shows two more figures.

- **Required bundled libraries** (`quantizer.startup_library_count`) counts
  the libraries that would be copied with the quantizer. Zero means the
  tool needs no libraries from the bundle.
- **Temporary private staging space** (`quantizer.session_peak_bytes`)
  includes the quantizer, those libraries and their directories. Each file
  size rounds up to the local filesystem’s allocation unit.

Budget separately for any missing cache copy, the 2 GiB reserve, input
and output files, and conversion scratch space. The report omits these
two estimates for CUDA pairs and unresolved dependencies. The check
creates no temporary copy and runs no tool.

### Review offline sizing

**This build has no independently approved quantizer.** You can check the
inputs together and see what would block an estimate. A signed tool or a
verified private copy alone cannot enable it.

On a Mac, [check the installed quantizer](#check-an-installed-tool-on-a-mac)
for an eligible single GGUF. Choose **Review a sizing dry run**, enter the
original model and matrix SHA-256 values from your trusted records, then
choose the folder containing only `imatrix.gguf`. Compare the release,
signer, manifest and file hashes with your records. The private matrix hash
describes the copy with dataset names removed. Enter the original matrix
hash, even when those two hashes differ.

For a command-line review, replace the capitalized values and folder path.
Use the installed release’s manifest hash. The example asks about a 4 GB
machine with a 512-token context. Omit `--on 4GB` to use the current host.

```sh
rlq --offline --vault "/path/to/vault" shrink MODEL --dry-run \
  --size-with-matrix "/path/to/calibration" --quantizer VERSION \
  --target macos-arm64-metal --verify-key KEY \
  --model-sha256 MODEL_HASH --imatrix-sha256 MATRIX_HASH \
  --manifest-sha256 MANIFEST_HASH --on 4GB --context 512
```

A review never launches the tool. If the release differs from the approved
build, stop and verify its origin. A missing private copy, unsupported setup,
insufficient weight budget or too little temporary space can also block
sizing. Keep 2 GiB free in addition to the displayed temporary space.

Only a ready review on Apple silicon with the interrupt-capable build
(`https` feature) can offer one isolated estimate. The operation stays
offline. It requires the full review ID within five minutes in the native
dialog or an interactive terminal (omit `--dry-run` for a fresh review).
Saved plans, JSON input and `--yes` cannot approve it. Use **Stop** or
Ctrl-C to cancel. The time limit is 30 minutes. The result bounds tensor
bytes only. It excludes headers and padding and creates no smaller model.

### Review an offline conversion

**No conversion tool is approved in this build.** You can check the files
and see why conversion is blocked. A successful sizing check gives no
permission to create a model.

On a Mac, [check the installed quantizer](#check-an-installed-tool-on-a-mac)
and choose **Review a smaller copy**. Enter the original model and matrix
SHA-256 values and choose the folder containing only `imatrix.gguf`.
If the review is ready, choose **Continue to Mac approval**. Compare the
separate Mac dialog with your review before entering the full plan hash.
Choose **Convert and save once** to proceed or **Cancel** to decline.
If you use **Stop conversion**, choose **Refresh library** and check the
vault before trying again. A save may have finished just before you stopped.

After a successful save, **Open saved model** clears your search and
filters and checks the saved copy against the receipt before opening it.
Choose **Done** to refresh the library with your filters in place.

In the CLI [sizing example](#review-offline-sizing), replace
`--size-with-matrix` with `--convert-with-matrix`. Keep `--dry-run`
to inspect the request without starting a tool or changing the vault.

```sh
rlq --offline --vault "/path/to/vault" shrink MODEL --dry-run \
  --convert-with-matrix "/path/to/calibration" --quantizer VERSION \
  --target macos-arm64-metal --verify-key KEY \
  --model-sha256 MODEL_HASH --imatrix-sha256 MATRIX_HASH \
  --manifest-sha256 MANIFEST_HASH --on 4GB --context 512
```

Compare the release and file digests against independent records. A ready
review also shows the original weight size, the output limit, temporary
storage and vault space. When both copies share a volume, add the two
storage amounts together. On separate volumes, allow another 2 GiB
on the temporary volume. The vault figure already includes its reserve.

The output limit can be lower than the earlier estimate because the
temporary file and the saved copy must fit at the same time. Check that
limit before approving. More free space after approval won’t increase it.
If the approved size no longer fits, start a new review.

Only an independently approved writer on Apple silicon can proceed.
Omitting `--dry-run` starts a new interactive review. Type the full
conversion hash within five minutes to approve that review once.
A sizing ID, a saved plan, JSON input and `--yes` cannot approve it.
Press Enter to decline or Ctrl-C to stop. After an interruption, check
the vault before retrying. A save may already have completed.

The original stays in place. A successful save reports a separate model
ID and whether the copy already existed. Lower precision can affect
quality, especially when reducing precision a second time. The memory
estimate uses the actual output file but cannot guarantee that the
model will run or give good answers.

### Estimate a target and compare an output

Check an output folder separately. Its provenance cannot be inferred from
a quantizer present on the drive.

Use `rlq shrink MODEL --on "16GB Mac" --context 4096 --dry-run` to
check a target machine. Omit `--on` to use currently available memory.
For eligible GGUF inputs with known context and attention settings,
the preview shows the largest smaller weight file allowed by the fit
estimate and a separate limit after storage checks. The storage estimate
assumes one GGUF, retained licence and model card files, protection data,
metadata, a temporary index and the safety reserve on this vault.
The minimum includes metadata, tensor descriptions and the smallest
supported storage for each tensor. In JSON, a null `minimum_layout_bytes`
means no supported encoding can reduce any tensor. Even if the minimum
fits, a quantizer may produce a larger file and need additional workspace.

If you already have a smaller candidate, put just `model.gguf` in a
separate folder outside the vault and profile. Run
`rlq shrink MODEL --check-output /absolute/folder --on "16GB Mac" --context 4096 --dry-run`.
The local check compares the candidate with the sealed parent and reports
its SHA-256, file size and estimated memory, repair and storage costs.
The projected content ID covers the proposed model.gguf and the parent’s
licence files, notices and model cards at their original paths. Changing a
card can change this ID even when the model bytes stay the same. The
projection creates no archive or signature.
It accepts a single output with matching tensor names, dimensions and
preserved metadata. Tensors that keep their encoding must match byte for
byte. Padding between tensors must be zero. At least one tensor must use a smaller supported
quantized representation. A pass cannot prove origin, quality, speed or
successful inference. The command leaves both files untouched.

To compare an existing derived seal with its parent in the same vault, run
`rlq shrink PARENT --check-derived CHILD --on "16GB Mac" --context 4096 --dry-run`.
Both models must already be trusted locally. This checks their integrity,
the signed parent reference, retained licence and card evidence, and the
same tensor and budget constraints as a candidate folder. The space
estimate assumes a fresh seal. A match cannot establish which tool ran
or whether the result works well. Nothing is launched or written.

If both entries share a name, use their model IDs. The saved version
check can also read the calibration details in a signed model without
opening the original calibration data. It checks the recorded counts
and file markers. It cannot confirm which data the tool used. Keep the
model in the vault for this check. Using `--check-output` on a copy in
a folder loses the signed link to the parent.
