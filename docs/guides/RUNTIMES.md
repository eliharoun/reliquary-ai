# Inspect and preserve runtime files

[Reliquary AI](../../README.md) · [CLI setup](CLI.md)

These advanced commands are for people with independently verified runtime materials. You can archive, check and back up models without a runtime. This source build provides no production signing key or ready-to-run engine.

- [Inspect an engine inventory](#inspect-an-engine-inventory)
- [Budget for engines](#budget-for-engines)
- [Check the runtime for a model](#check-the-runtime-for-a-model)
- [Chat with a stored runtime](#chat-with-a-stored-runtime)
- [Compare a stored runtime with the latest release](#compare-a-stored-runtime-with-the-latest-release)
- [Check the whole collection offline](#check-the-whole-collection-offline)
- [Fetch a runtime for a separate offline installation](#fetch-a-runtime-for-a-separate-offline-installation)
- [Store an independently signed runtime set offline](#store-an-independently-signed-runtime-set-offline)
- [Store a conversion kit offline](#store-a-conversion-kit-offline)
- [Repair a stored runtime version](#repair-a-stored-runtime-version)
- [Prepare a second computer for offline runtime recovery](#prepare-a-second-computer-for-offline-runtime-recovery)
- [Manage private runtime copies](#manage-private-runtime-copies)
- [Remove an installed runtime](#remove-an-installed-runtime)
- [Verify portable programs](#verify-portable-programs)

## Inspect an engine inventory

After saving a model, choose **Review local runtimes** to see what’s already on that drive. This works offline. You can also open the saved model or finish now and come back later. Closing the runtime review leaves the model in place.

If you have signed runtime files, choose **Add signed runtime**. Check the bytes to copy and the peak space needed before approving. A resumed installation may have nothing left to copy and still need space to finish. The peak already includes the copy, so don’t add the two figures together.

**In the Mac app**

1. Connect a vault and choose **Drives → Manage → Local runtimes**. This reads the selected drive offline, including when another vault is open. Folder names are unverified.
2. To check the files, choose **Verify stored files**. Enter the publisher’s public key from a source you trust independently of the drive. Choose **Check files offline**. The app checks all stored versions and conversion kits against that key. It does not save the key or create a cache.
3. Review the platform, manifest digest, declared dependencies, recovery data and private cache for each target. **Unresolved** means the static check could not account for every dependency. Even a match does not establish that startup or isolation will work.
4. To compare with GitHub, choose **Check GitHub release** and review the disclosure. Only **Check online** sends a request. You can check the public release from an empty vault too. Offline mode disables this action.

The Mac view accepts up to 128 runtime versions, 128 conversion kit versions and 128 pending removals. It refuses an oversized or unrecognised inventory instead of silently omitting entries. Use the CLI for larger inventories.

**From the command line**

Use `rlq engines list` to inspect engine folders without running anything.
For a development runtime inventory, use `rlq engines list --verify-key KEY`.
Supply the Ed25519 public key from an independent trusted source. Never use
a key found on the drive as the trust anchor. This reads each target's
signed inventory and checks all bytes and names under `payload/` offline.
A signed target can also include one `llama-quantize` program. Its digest
appears as `quantizer_sha256` in JSON inventory results. This does not test
sizing options or authorize execution.
If local state exists, the command also checks the corresponding private
cache or estimates the space needed for a copy. No cache is created by
listing. The verifier reads declared dependencies in each executable and
library for thin Apple Silicon Mach-O, Linux ELF64 and Windows PE32+ images.
It checks architecture, checks the declared minimum OS for Mach-O, and
resolves supported local references against signed library paths. Linux
checks require a recognised interpreter and local RUNPATH for bundled
dependencies. Windows checks reject unsupported delayed and bound imports,
forwarded exports and managed images.
The JSON field `static_dependencies` reports `matched`, `unresolved` or
`unsupported`. A match covers names in the inspected commands. Dynamically
requested libraries, actual system files, code signing and loader behaviour
still need separate verification. This inspection grants no
permission to launch, install or trust future reads. The publisher checksum
field describes the signed record, since the original archive is not read.
Add `--check` to query GitHub for the latest release and its Git tag.
The CLI checks that the tag resolves to the reported full commit. It makes
two requests for a lightweight tag or three for an annotated tag, sends no
credentials and downloads no binaries. JSON includes `tag_commit_checked`
and `annotation_sha` (null for lightweight tags). These responses all come
from GitHub and provide no independent proof of the publisher's identity. The output identifies unavailable targets and
assets lacking a publisher digest. JSON reports `missing` and `without_digest`
for both the standard and extended selections. Only a complete selection
returns candidate assets. A stable release that points to a nightly build
cannot supply a qualified bundle. Automatic acquisition and launch remain
unavailable pending compatible stable assets and independent verification.

**Checking a drive on Windows**

Use an independently verified publisher key for this offline, read-only check.

```powershell
.\rlq.exe --vault "E:\My Vault" engines list --verify-key "ed25519:..."
```

Replace the example key with the complete public key. Without a key, the
command lists folders only. The Windows check never launches a runtime,
creates a cache or checks for updates.

To check model memory needs and stored engines together, use the same
public key with **open** in preview mode.

```powershell
.\rlq.exe open --vault "E:\My Vault" --dry-run --verify-key "ed25519:..." --offline
```

The command checks that both reports refer to the same connected vault.
It discards both results if either check fails. Without a key, the preview
estimates memory from model headers alone. The engine key never confirms
model identity. In JSON, look under `estimates` for models and
`runtime_inventory.engine_versions` for engines. Windows chat remains
unavailable even when a target matches.

For each signed target, compare **Minimum OS** (`minimum_os`) with your
installed version. The platform check compares the target with the OS and
CPU architecture of the CLI binary, which can differ from the computer’s
CPU under emulation. In JSON, `platform_match` is `same_platform`,
`different_os`, `different_arch` or `unknown`. Targets marked
`runtime_companion: true` supply support files only.

For each release, `platform_engine` is `same_platform` if at least one
engine matches, `absent` if none match or `unknown` if the CLI platform is
unknown. Even a match leaves the OS version, GPU and drivers unchecked.
Check the dependency and recovery results separately. A platform match
does not authorize execution.

## Budget for engines

```sh
rlq --offline save --plan 250GB --for coding,writing --engine-version v1.2.3 --verify-key KEY --engine-from /absolute/external/set
rlq --offline save --plan 250GB --for vision --engine-version v1.2.3 --verify-key KEY --engine-target macos-arm64-metal
```

Use an independently verified public key. The first example reserves the additional peak storage for a new standard signed set. Without `--engine-from`, the planner requires a complete installed selection and charges zero additional bytes after verification. Select a single target with `--engine-target` or the extended set with `--all-engines`. Add `--to` to inspect a registered destination instead of the current vault. Without a version and key the cost stays unknown. Run a separate `engines add` preview for installation. No planner option installs or launches a runtime.

## Check the runtime for a model

In the Mac app, open **My models**, select a model with confirmed identity and choose **Check offline chat readiness**.

1. Leave **Context length in tokens** blank for the default, or enter the length you plan to use.
2. To check a stored runtime, expand **Check a stored runtime too**. Enter the publisher’s Ed25519 public key from an independent source. Leave the version blank for automatic selection or enter an exact version such as `v1.2.3`. Never enter a private key.
3. Choose **Check this model** and keep the drive connected. A full read can take a while. Use **Change selection** to try another context length or version.

If the check offers **Review private copy**, you can prepare the runtime without leaving this model. Check the exact version and disk space, then choose **Create private copy** or cancel. The model stays on the drive. Choose **Recheck this model** to check the same runtime and context again. The app pins the selected version for this check, even if you started with automatic selection. Copying files does not approve a runtime for chat or run a test.

“Saved for preservation only” means the copy is an archive. A runtime cannot supply missing chat inputs. If the memory estimate is too high, try a shorter context or a smaller model. Without a key the app skips runtime verification. A match confirms the stored files only. The check runs offline, saves no trust or chat history and never starts the model. Any previous generation figures describe an earlier run.

### What does the offline test do?

**No runtime in this preview qualifies for the test.** On an eligible
Apple silicon build, choosing an exact approved version with a verified
private cache makes **Review offline test…** available. The Mac dialog
shows the model, runtime and space requirements. Review those details,
enter the displayed plan hash and choose whether to save a signed
measurement. Cancel leaves the model untested.

The test asks the model to double the numbers from 1 through 10. A saved
measurement includes speed, visible token count and whether the answer
was correct. It stores no prompt or response. If you stop the test or
close the app, keep the drive connected and recheck the model before
retrying. The result may already have been saved.

### From the command line

Supply the inventory signer's public key through an independent channel. The second command limits inspection to one version.

```sh
rlq --offline run MODEL --verify-key KEY --dry-run
rlq --offline run MODEL --verify-key KEY --engine-version v1.2.3 --dry-run
```

An eligible model can return `runtime_checks_pending` with the selected version, target, commit and inventory digests. The preview checks Apple Silicon Metal or a native Ubuntu CPU target. An explicit pin never falls back. A missing target or higher minimum OS can exclude a version. Damaged data or a failed signature stops selection. No program is launched. Loader, operating system trust and isolation checks are still required.

### Chat with a stored runtime

**This preview has no approved chat runtime.** The following command shows how to request a session on a build with an approved release. Today it stops before opening a chat. You can still check readiness with the commands above.

On a Mac with an approved build, choose [**Reliquary AI → Work Offline…**](../../desktop/README.md#work-offline) before starting your chat, or launch the gallery with `RELIQUARY_OFFLINE=1 sh desktop/run` from the repository. Switching offline closes existing reviews, drafts and chats. Runtime approval is still required. Choose **Check offline chat readiness** for the stored model. If the checks pass, choose **Review private chat** and verify the model, drive and runtime in the separate approval window. Cancel if any details differ. Choose **End chat and clear** before disconnecting the drive. This chat keeps no saved history and lasts up to one hour with a limit of 16 exchanges.

For the CLI, choose a registered vault, a confirmed chat model and an exact runtime version. The runtime needs a verified private cache. Replace the example path, model, version and public key with your own.

```sh
rlq --offline --vault "/Volumes/Travel/Library" run MODEL --chat \
  --engine-version v1.2.3 --verify-key KEY --context 2048 --no-history
```

Use an interactive terminal. Add `--browser` for a single-use local link and keep the terminal open. Keep the link private. A browser extension could read the page.

Check the model ID, drive, runtime fingerprint and temporary storage before typing the displayed approval hash. Press Enter to cancel. You can’t approve chat with `--yes` or a saved plan.

The terminal accepts `/new` to clear the current conversation and `/quit` to end the session. With `--no-history`, saving is disabled. Terminal scrollback may still contain messages. If history is enabled and you omit that flag, saving a completed conversation still requires separate approval.

### Why a signed runtime can still be blocked

A signature confirms that the files match the inventory signed by the key you supplied. Reliquary AI separately checks whether this build approves that release for your computer. **This preview has no approved releases.** Downloading the files again, copying them to the cache or supplying a different key cannot add an approval.

The Mac gallery and CLI show this result when they find a signed runtime. In JSON, look for `runtime.qualification` in the run preview or in each model’s drill result.

| Value | Meaning |
| --- | --- |
| `unqualified` | Reliquary AI could not find a unique approval for this version and platform. Keep the runtime disabled. |
| `mismatch` | The signer, commit, inventories or server differs from the approved release. Stop and verify the source of your files. |
| `matched` | The release matches the approval. Exact version selection, a verified private cache, free space, loading and isolation checks are still required. |

A previous successful run never changes this result. Even a matched release can have permission for diagnostics alone. The gallery and CLI show separate approvals for private chat, comparison task files, Codex and Claude Code. If only Codex is approved, for example, the client picker offers only Codex. The two-model option for that client uses its own client approval.

For scripts, read `runtime.capabilities` in the run preview or drill outcome. Its four boolean fields are `chat`, `comparison`, `codex` and `claude_code`. Treat a missing field as unavailable. A true value describes release approval only. The app still checks the selected model, local resources, isolation and your consent before starting.

For a text model that passes the preliminary checks, the preview and offline drill show the context in tokens, the number of verified weight files, their total size and a SHA-256 for the ordered list. This digest covers the signed file names, lengths and hashes across all shards. The individual paths stay private. The preview also hashes the primary GGUF’s embedded chat template without displaying or running it.

When you supply a runtime verification key, an explicit version takes priority. Otherwise a matching signed record of generated text can select a previously working release ahead of a newer one. Reliquary AI checks the installed files again. The JSON field `generated_text` refers to historical evidence only. When a record matches, `run --dry-run` and `check --drill` show when it ran, the visible token count, measured tokens per second and whether the previous arithmetic check passed. In JSON, `runtime.previous_generation` reports speed in thousandths of a token per second. Older records can omit `chat_passed`. The private watcher can finalize signed measurements after shutdown. The public CLI still cannot launch a trusted runtime or record a live run.

When copying a model to a new vault under the same signing identity, review the signed run details included in the plan. They can include dates, context, memory class and speed. The copy excludes chat messages and preserves any existing destination state. The destination must verify the signed model acceptance and its own installed runtime before copied evidence can affect selection. A selected engine also shows its server SHA-256, signed library count and combined code size. “Required server libraries” counts the subset the server must load at startup, including indirect dependencies. The preview does not launch the engine.

A run preview or offline drill times 256 MiB of GGUF reads during verification. A drill shares one sample across eligible models on the vault. Only intact, confirmed models contribute. Smaller totals have no speed result. The observed rate can include system cache hits and excludes hashing time. It stays within the current inspection.

Below 200 MB/s, the preview compares the peak space for a fresh model copy with free space on the local profile volume. When a signed runtime is selected, the calculation includes its outstanding cache copy and temporary session files. Otherwise runtime costs remain unknown. The estimate keeps a single 2 GiB reserve. Each model is a separate option. A separate volume may still share a physical drive.

To use a faster local vault, preview `rlq copy LOCAL_VAULT --model MODEL --dry-run` with the actual destination. The copy plan checks that destination separately. Verify the original before moving an unwanted duplicate to the local vault's trash. The speed check never creates or deletes a copy.

Both this preview and the signed offline drill recheck the selected runtime's private cache if present. A damaged cache stops the review even when the drive copy is intact. A valid cache cannot replace a damaged drive copy. The JSON runtime report includes `cache_verified`, additional `cache_copy_bytes`, `cache_peak_bytes` and `cache_space_sufficient`. Space estimates allow for the 2 GiB reserve. Creating a copy still requires a separate approved `engines cache` action.

## Compare a stored runtime with the latest release

In **Local runtimes**, first verify the stored files, then choose **Check GitHub release → Check online**. The app repeats the local checks and compares signed records for the matching release. It shows the tag, source commit, missing platforms and missing publisher digests for both runtime sets. Your key, installed versions and model names stay local. A complete asset list does not establish that the binaries are safe to run.

In the CLI, run `rlq engines list --verify-key KEY --check` with an independently
confirmed public key. The CLI checks local signatures and files, then
compares matching versions with the public release. Other versions stay
local and receive no online comparison. A conflicting commit, archive
name, size or checksum stops the check with exit 6. Keep the files for
inspection and confirm the version and signer independently.

The comparison uses the signed record of the original archive. An
unlisted archive or missing checksum leaves a gap in the evidence.
A match grants no permission to launch the runtime.

## Check the whole collection offline

In the macOS gallery, open your source vault and choose **Drives → Manage → Check offline readiness**. Choose **Check this vault** to inspect all saved models. Keep the drive attached. The report separates damaged files, incomplete chat inputs, hardware limits and runtime checks. It never runs a model, changes files or grants trust.

To include stored runtimes, expand **Check a stored runtime too** and enter an independently confirmed public key. You can also specify a stable version. Leave both fields blank to skip runtime verification.

**[Save the report](#save-an-offline-drill-report) before following a link** if you want to keep it. Choose **Back to results** after saving. The Mac app offers a next step when it can match a result to exactly one model currently listed on that vault. Run the drill again after making changes.

| Result | What opens |
| --- | --- |
| Identity unconfirmed | The [model identity confirmation form](RECOVERY.md#confirm-one-model-in-a-fresh-profile) |
| Model too large or unsupported | The memory estimate form |
| Runtime missing or check pending | The [offline chat readiness form](#check-the-runtime-for-a-model) |
| Runtime verification failed | The **Local runtimes** inventory |
| Other outcomes | Model details |

In Terminal, the human-readable results and saved `report.txt` include suggested next steps. For a pending runtime check, look below the model ID in `report.txt` for missing release approval, a mismatched release, a missing cache or a local space shortage. A matching Mac release still needs live signature, loader and isolation checks. The JSON output and `report.json` keep their existing format.

```sh
rlq check --drill --verify-key KEY
rlq --json check --drill --verify-key KEY --engine-version v1.2.3
```

Use the same independently verified public key as for a single model. The drill always stays offline. It checks the stored runtime once for eligible models and keeps each model’s verification outcome separate. A wrong signer or damaged runtime produces `runtime_verification_failed` on affected rows. Without a key the drill skips runtime verification. The inspection exits 6 because it does not run a chat or test isolation. JSON results are under `error.inspection.outcomes`.

The drill also checks recovery kit folder names before and after the scan.
`error.inspection.recovery_kit` shows `missing`, `unverified` or `unreadable`.
An unreadable inventory may have changed during the scan. The drill never
uses the runtime key to check recovery media. Use `vault kits --verify-key KEY`
with an independently obtained kit key to check an archive. Keep separate
offline recovery media even when every model passes verification.

### Test offline chat separately

This preview has no production runtime approved for the test yet. A verified download or a previously successful chat cannot unlock it.

When an approved runtime is available, check the whole collection with its independently verified public key. On Apple silicon, **Review tests on this Mac** appears when an eligible model has a matching release, a verified local cache and enough space. Save your inspection first if you need a copy. Starting a test closes that inspection.

In an interactive terminal on macOS or Linux, replace the vault path and public key below. Add `--engine-version VERSION` to select one exact release.

```sh
rlq --vault /Volumes/Travel/Models check --drill --test-chat --verify-key KEY
```

Review each model separately. The test asks a fixed arithmetic question and saves a signed measurement to the vault. It does not save chat history. In Terminal, type the displayed plan hash and confirm recording. In the gallery, use the Mac confirmation dialog. Cancelling stops the remaining tests. Earlier approved measurements can remain in the vault.

Only a correct answer under verified isolation with confirmed shutdown counts as a pass. An incorrect answer fails that model. A skipped row stays untested. Terminal returns 6 for an incomplete report, including an empty vault. A changed selection or failed safety check can stop the operation before a report is available. You can [save the results](#save-an-offline-drill-report) after the test. Saving the report does not run the models again.

### Save an offline drill report

The check leaves no report files by default. In the Mac results, find **Keep a copy** and choose **Save report to vault** or **Choose another folder**. Review the destination and select **Save report**. For a read-only vault, choose a writable folder outside your vaults and private profile.

On Unix, use one of these commands in a terminal. Replace the example paths with existing absolute paths.

```sh
rlq --vault /Volumes/Travel check --drill --save-report
rlq --vault /Volumes/Travel check --drill --report-to /Volumes/Backup/Reports
```

For a chat test, include the destination in the same command. For example, to save to another folder, use the following command with your own paths and independently verified public key.

```sh
rlq --vault /Volumes/Travel check --drill --test-chat --verify-key KEY --report-to /Volumes/Backup/Reports
```

The report has its own approval after all tests finish. Cancelling this step leaves previously approved measurements in the vault. In the Mac gallery, **Back to results** shows the saved snapshot without starting another test.

Check the destination, then enter the full report plan hash shown in the terminal. Press Enter without a hash to cancel. Each review expires after five minutes. If it expires, run the check again.

Open the new `drill-<id>` folder to read `report.txt` or inspect `report.json` for detailed results. Anyone with access can see vault and model IDs, check outcomes and any collected runtime and performance details. Choose a private folder and check its sync settings.

Only rows tested in this drill show visible token counts and speed. A dash means no current measurement. The text file displays tokens per second. In JSON, divide `measurement.measured_millitokens_per_second` by 1,000 to get the same value. The separate `runtime.previous_generation` entry can describe an earlier run.

**Saving an incomplete drill still returns exit 6.** Look for “Saved both drill reports” to confirm the files were saved. A report records what the check observed at the time. Run a new check after changes. An interrupted save may leave a hidden folder ending in `.partial`. Keep it separate from completed reports.

## Fetch a runtime for a separate offline installation

This development workflow needs an eligible **latest stable** release and
independently signed inventories. The last public check found no eligible
archives. Both interfaces stop when the selected files are unavailable.

### On macOS

1. Open **Drives → Manage → Local runtimes** and select **Check GitHub release**. After you confirm, the app lists missing files. If no platform has a complete download, **Download runtime** is disabled. You can check again later or use **Add signed runtime** with a local copy.
2. Choose **Download runtime**. The app fills in the checked tag and offers only complete platform selections. Choose the platforms you need and enter the publisher’s independently verified public key.
3. Choose the signed records folder, then a separate private download location outside your vaults and profile. The app will create a new folder such as `llama-v1.2.3` there.
4. Check both paths and the signer fingerprint. **Check release** contacts GitHub for the latest release and tag. It sends the requested version and leaves the archives untouched.
5. Review the commit, file sizes, signed hashes and any missing GitHub checksums. Save the displayed staging folder name if you might need to resume. **Download runtime** rechecks the release, downloads the archives and verifies them against the signed records.
6. To install offline, choose **Add signed runtime** and select the verified folder. Installation has a separate review. Neither action launches a model.

After an interruption, repeat the same choices and enter the earlier
`.fetch-….partial` folder name in the optional field before choosing
folders. Only complete, verified archives can be reused. The old folder
stays intact.

### At the command line

With a vault selected, provide absolute paths. RECORDS contains
`source.json` and `source.json.sig`, plus `engine.json` and
`engine.json.sig` under each target name. Confirm KEY independently.
FOLDER must be a new name in a private local directory separate from
RECORDS, the vault and the local profile. Save the preview outside these
locations. Check the target list, commit, signer fingerprint, archive
hashes, missing online checksums and download size before approving.

```sh
rlq --json engines fetch VERSION --from RECORDS --to FOLDER --verify-key KEY --dry-run > fetch.json
rlq --apply-plan fetch.json --yes engines fetch VERSION --from RECORDS --to FOLDER --verify-key KEY
rlq --offline engines add VERSION --from FOLDER --verify-key KEY --dry-run
```

Use the same `--target TARGET` or `--all` on every command for a
nonstandard selection. The fetch preview contacts GitHub for metadata.
Only approval allows the archives to transfer. The source archive comes
from the exact commit on codeload.github.com. Runtime archives come from
GitHub releases and may use release-assets.githubusercontent.com.
Choose a private destination outside all vaults, sealed models, recovery
exports and the Reliquary AI profile. A disconnected drive’s remembered
location is still protected. Leave both folders in place during the transfer.
Replacing a signed record with an identical copy requires a new preview.

Keep the original signed records available until the fetch finishes. The
command reopens and authenticates them between archives and before renaming
the completed folder. If a record changes or disappears, review the current
signer and records before making a new plan.
An interruption can leave a private `.fetch-PLAN_ID.partial` folder
beside the destination. To retry, add `--resume-from .fetch-PLAN_ID.partial`
to both fetch commands with the earlier plan ID. Use the folder name alone.
Keep the same signed records, version and targets. Preview again and approve
the new plan. Use a new destination name if the original already exists.

Each complete archive must pass signature and content checks before reuse.
A short final file downloads from the beginning. The preview lists verified
archives to copy and the remaining download size. Online release checks
still apply when all archives can be copied locally. Allow space for the
full new folder because the earlier one stays untouched. If no archive is
complete, start a fresh fetch without `--resume-from`. Never install a
partial folder. Keep the completed folder through installation. Nothing
is executed.

## Store an independently signed runtime set offline

You only need this step if you have a signed bundle and its independently
verified Ed25519 public key. You can save and back up models without either.
Storing a bundle does not run it or grant its publisher ongoing trust.

### In the Mac app

1. On the destination drive, choose **Drives → Manage → Local runtimes → Add signed runtime**.
2. Enter the exact stable tag from the signed records, including the leading
   `v`. Choose one platform, **Standard** (five targets) or **Extended**
   (17 targets). A CUDA selection includes its matching runtime companion.
3. Enter the public key you confirmed separately. Choose **Choose bundle folder**
   and select the folder containing `source.json`, `source.json.sig`,
   `source.tar.gz` and the platform folders. Keep the source connected.
4. Check the destination, commit, signer fingerprint, archive hashes and
   space required. If a publisher checksum is missing, confirm the archive
   origin independently before proceeding. Cancel if anything is unexpected.
5. Choose **Store runtime**. If a complete staged copy matches, choose
   **Finish installation** to recheck and promote it. Existing versions stay
   in place. The app may create a local key for signing recovery receipts.
6. Once you see the receipt, choose **Verify stored files**. This checks
   every stored runtime on that drive with the same public key. A version
   signed by another publisher will fail that check.

### From the command line

Use an absolute external directory laid out as described in
[whole-version staging](../RUNTIME.md#whole-version-staging). Supply the
public key through a separate trusted channel. Review the version, commit,
fingerprint, archive hashes, missing publisher checksums and space estimate
before approving. Save the plan outside the source and vault.

```sh
rlq --offline --json engines add VERSION --from DIRECTORY --verify-key KEY --dry-run > add.json
rlq --offline --apply-plan add.json --yes engines add VERSION --from DIRECTORY --verify-key KEY
rlq --offline engines list --verify-key KEY
```

The default requires all five standard targets. Add the same `--target TARGET`
or `--all` to both add commands for one selected target or the extended set.
A CUDA target includes its runtime companion. This command stores one new
version with private non-executable payloads and recovery data. It refuses
existing versions, including incomplete ones. A failed write may leave
private staging data. If interrupted, inspect the vault before retrying.
If the version is absent, preview the same add command again with the
original files and signer. A new plan with `reuse_staged` set to true
rechecks a complete staged copy and shows zero new copy bytes. Review
that plan before approving it. Incomplete extractions remain separate.
After verifying the staged files, this computer signs their recovery
digests and stores the receipts in its private catalogue before moving
the version into place. It checks the installed files and receipts again.
An interrupted add may leave receipts without an installed version. Check
`engines list --verify-key KEY` before using `engines repair`. The installer creates a
local identity key if needed. Forgetting the vault removes those receipts.
A completed installation does not establish that a runtime can safely run.

## Store a conversion kit offline

On macOS or Linux, use a separately confirmed public key and an installed
llama.cpp source archive signed with that key. Select the same release and
one target triple from the recovery matrix. Keep the external
[kit directory](../EXTENSIONS.md#conversion-kit-storage) separate from
the vault and profile.

### On a Mac

1. Open **Drives → Manage → Local runtimes**. Find the release with the matching source archive and choose **Add conversion kit**. This option appears when the source is present, removal is not pending and at least one platform is missing.
2. Select the platform the kit was built for. Check the publisher’s public key against an independent source, then select **Choose kit folder**. Pick the directory containing `conversion.json`, `conversion.json.sig` and `payload`.
3. Review the drive, release, platform, signer fingerprint, space and file hashes. Select **Store conversion kit** to save the signed files with recovery data.
4. Choose **Verify stored kit**. The app checks the stored inventory and compares the kit manifest with the one you approved. Keep the matching llama.cpp source on the drive for future verification.

The kit stays offline. Storing it does not install Python, run the converter or change any model.

### With the CLI

Save the preview outside the vault, profile and kit folder.

```sh
rlq --offline --json engines add convert-kit --release VERSION --target TRIPLE --from DIRECTORY --verify-key KEY --dry-run > kit-plan.json
rlq --offline --apply-plan kit-plan.json --yes engines add convert-kit --release VERSION --target TRIPLE --from DIRECTORY --verify-key KEY
```

Review the signer fingerprint, destination, file hashes and space before
the second command. Keep the inputs stationary. The command stores
private files and repair data in `engines/convert-kit/VERSION/TRIPLE`.
An existing target blocks installation. Interrupted writes may leave
private staging data. A failure after promotion may leave a directory
that requires inspection. Python and wheel archives are scanned with expansion limits and remain compressed on disk.
The verifier checks each wheel’s identity and recorded file hashes. At least
one tag must match the kit’s Python version, ABI and target platform.
These checks cannot prove a particular operating system can load the code.
It compares the converter requirements in the signed source archive and
each wheel’s declared dependencies with the local package set for the
selected Python target. This requires no package registry access.
No environment is installed, and model conversion is unavailable.

Run `rlq --offline engines list` to locate stored conversion kits. Run
`rlq --offline engines list --verify-key KEY` with an independently
confirmed key to recheck the source, signed kit inventory, file hashes
and repair data. Keep the matching llama.cpp version on the vault.
Removing it also removes the source needed to check that kit. A missing
source blocks verification. No local kit or engine key is trusted automatically.

## Repair a stored runtime version

Keep an untouched copy on a separate drive before repairing files in place.
Use the original installation profile if available. To prepare for recovery
on another computer, [export a recovery record](#prepare-a-second-computer-for-offline-runtime-recovery)
while the installation is healthy.

### Check and repair on a Mac

1. Choose **Drives → Manage → Local runtimes** on the affected vault.
   Find the version and choose **Check and repair runtime**. If a previous
   verification failed, choose **Refresh from drive** to see the versions again.
2. Enter the publisher’s independently confirmed public key and choose
   **Review repair**. This offline check uses the original installation
   receipts. It checks the source and every installed platform together.
3. Review the damage and remaining space. If everything matches, close the
   report. If any component lacks enough recovery data, keep the files and
   look for a verified backup. Neither case offers a repair button.
4. For recoverable damage, check the destination, version and signer
   fingerprint. Choose **Repair this version** and leave the drive connected.
   After completion, choose **Verify stored files** for a separate check of
   all versions with the same key.

### Repair from the command line

Check the external signing key independently. Review the damage report
and peak space before approving the second command.

```sh
rlq --offline --json engines repair VERSION --verify-key KEY --dry-run > repair.json
rlq --offline --apply-plan repair.json --yes engines repair VERSION --verify-key KEY
```

A preview checks the source and all installed targets. Exit 6 with a
block deficit means the affected set lacks enough intact recovery blocks.
Keep the damaged files and look for a verified copy. Repair also refuses
extra payload bytes, missing signed manifests and mismatched receipts.
The command never contacts a model source or runs the stored programs.
Keep the installation profile, vault and any external receipt file in place.
If the host ID, profile lock or receipt files change during repair, the
writer stops at the next check. In-place repairs can be partly complete.
Obtain a fresh preview before retrying.

## Prepare a second computer for offline runtime recovery

Export the records while the runtime is intact, using the profile that
installed it. Choose a private folder outside all vaults and the local
profile, ideally on another physical drive. The app checks the folder
but cannot confirm that the drives are physically independent.

On macOS, open **Drives → Manage → Local runtimes** and choose **Export
recovery records** for the installed version. Enter the independently
verified runtime public key and choose **Choose export folder**. Review
the destination, signer and information in the file before choosing
**Export records**. The app creates a new file such as
`llama-v1.2.3-recovery.json`. Save the displayed SHA-256 separately from
that file. Keep a backup of the runtime itself as well.

For the CLI, set FILE to a new absolute file path in the private folder.

```sh
rlq --offline --json engines export-recovery VERSION --verify-key KEY --to FILE --dry-run > export-plan.json
rlq --offline --apply-plan export-plan.json --yes engines export-recovery VERSION --verify-key KEY --to FILE
```

For the CLI, save the SHA-256 from `data.files[0].sha256` in the preview through a
separate trusted channel. The exported file contains the installing
computer's public key, signed recovery digests, target names and vault
identifiers. Keep the private identity key on the installation computer.

On the receiving computer supply the original runtime signer and the
independently retained export digest. Never take the expected digest from
the same untrusted media as the export. Check the damage preview first.

On the receiving Mac, connect the original vault and follow these steps.

1. Go to **Drives → Manage → Local runtimes** and choose **Check and repair runtime** for the same version.
2. Choose **Use exported recovery records**. Enter the publisher’s public key and the 64 lowercase hexadecimal characters of the SHA-256 you saved separately.
3. Choose **Choose recovery file** and select the exported JSON. Check the vault, signer fingerprint, SHA-256 and damage report. Close the review if any detail differs.
4. If repair is offered, choose **Repair this version** and leave the vault and recovery file connected. Choose **Verify stored files** when it finishes.

If the record moves or is replaced after review, check it again before approving.
A matching filename or a checksum calculated from the received file alone
cannot establish trust. If you lost the independent checksum, keep the
damaged copy and use a verified backup or the original installation profile.

For the CLI, use the following commands on the receiving computer.

```sh
rlq --offline --json engines repair VERSION --verify-key KEY --recovery-file FILE --recovery-sha256 DIGEST --dry-run > restore-plan.json
rlq --offline --apply-plan restore-plan.json --yes engines repair VERSION --verify-key KEY --recovery-file FILE --recovery-sha256 DIGEST
```

The receiving profile does not adopt the installer's identity or save the
recovery receipts. Supply the evidence again for future repairs.

The Unix supervision tests start disposable copies of the test executable.
They require permission to create and signal their own process groups.
Run `cargo test --locked -p rlq-engine f25_orphan_prevention` to exercise
cancellation, leader exit, parent loss and cleanup. The test invokes the
four private helper cases itself. It does not run a model or prove that a
child is confined against leaving its group.

## Manage private runtime copies

When a drive is slow, you can prepare a private copy of one runtime
platform on this computer. The copy takes space on the computer and
stays there after you disconnect the drive. It contains no model weights.
The files have no execute permission. Preparing them does not start a
model or make the runtime trusted.

**Keep the original drive connected for every step.** Remove unwanted
private copies before deleting the original runtime. The app needs that
original to verify which files it can safely remove.

### In the Mac app

1. Go to **Drives → Manage → Local runtimes**. Find the version and
   choose **Manage private cache**.
2. Select the exact platform and enter the independently verified public
   key. Choose **Review private copy** to check the files and required
   libraries. If the checks fail, keep the original and any private copy
   in place.
3. Check the signing fingerprint, destination, file list and space needed
   on this computer. Choose **Create private copy**. If a matching copy
   exists, **Recheck existing copy** verifies it without copying again.
4. After the receipt appears, choose **Verify stored files**. The app
   checks every stored version on this drive with the same key.

To free space, choose **Review cache removal**. Check the file list and
enter the full confirmation ID. **Permanently remove private copy** skips
Trash. Your models and the original runtime remain on the drive.

If removal stopped, choose **Check interrupted removal**. Review the
remaining files or empty folders and type the new confirmation ID.
**Finish permanent cache removal** leaves any newer active copy alone.
If there is no pending removal, review the active copy instead.

### From the command line

To prepare a private data copy, substitute the exact version and target from
the listing and the independently obtained key. Use a private directory for
the saved plan, which includes the full file inventory and public fingerprint.

```sh
rlq --offline --json engines cache VERSION TARGET --verify-key KEY --dry-run > cache-plan.json
rlq --offline --apply-plan cache-plan.json --yes engines cache VERSION TARGET --verify-key KEY
```

Review the destination, fingerprint, total bytes and available space before
running the second command. The key must be supplied again at apply time.
Unresolved static imports block this action. A matching existing cache is
checked in place. A changed one stops the operation. The copy lives in
`RELIQUARY_HOME` with private, non-executable files. The command preserves
the vault, runs no engine and grants no persistent signer trust. Interrupted
copies may leave private partial directories. Keep the original vault.

To remove one complete duplicate, preview a separate permanent action while
the original vault is connected. Inspect the fingerprint and file list first.

```sh
rlq --offline --json engines clear-cache VERSION TARGET --verify-key KEY --dry-run > removal.json
rlq --offline --apply-plan removal.json --yes --permanently engines clear-cache VERSION TARGET --verify-key KEY
```

Changes to the reviewed cache, extra files or a missing or damaged original
block removal. The app moves a verified copy out of its active location
before deleting any files. If removal stops after that move, leave the
original vault connected. Preview the remaining files and inspect the
destination before giving fresh approval.

```sh
rlq --offline --json engines clear-cache VERSION TARGET --verify-key KEY --finish-removal --dry-run > remaining.json
rlq --offline --apply-plan remaining.json --yes --permanently engines clear-cache VERSION TARGET --verify-key KEY --finish-removal
```

This selects only the matching removal folder. A newer active copy, incomplete
cache builds, chat history and signing keys stay in place. If the move never
happened, preview the normal clear-cache action again. Cache plans created
before source file identities were included need a fresh preview.

The development verifier reads `engine.json`, its detached `engine.json.sig`
and a separate `payload/` directory under each version and target. The
signature is standard base64 Ed25519 over the UTF-8 bytes of
`Reliquary-ai runtime inventory v1`, a single LF and the exact JSON bytes.
Version 1 binds the release, commit, target, minimum OS, asset name, byte
count, SHA-256, optional publisher SHA-256 and a complete list of payload
paths, roles, sizes and SHA-256 values. The inert example in
[tests/runtime_inventory.py](../../tests/runtime_inventory.py) uses a disposable
test identity. Neither the example key nor its files are release material.
For protected runtime targets the verifier regenerates the expected repair
hashes from the authenticated payload and reports `recovery_verified`.
A payload with neither repair data nor checksums reports false. Partial or
inconsistent coverage fails inspection. Version-level source archives have
separate signature and recovery checks. The signed source and targets must
agree on the commit. These checks do not establish OS loader behaviour or
host compatibility.

## Remove an installed runtime

**Removal skips Trash and cannot be undone.** It deletes the selected
version’s source, all its platform files and its recovery data. Saved
models, history and computer cache copies remain. A conversion kit that
depends on the source can no longer be verified without it.

Check the affected conversion kit targets in the removal review. The CLI
also lists them under `dependent_kits` in the JSON plan when present.
The kit folders will stay on the drive. If you still need to verify a kit
offline, keep the runtime until you have another copy of its signed source.
If a kit is added, removed or replaced after review, check the drive and
start a new review.

### Remove a version on a Mac

1. Use the computer and profile that installed the runtime. Open **Drives →
   Manage → Local runtimes** on the destination vault. Find the exact
   version and choose **Remove runtime…**.
2. Enter the public key you verified independently and choose **Review
   permanent removal**. If history protects this version, first check that
   your models can use another offline runtime. Choose **Cancel** to keep
   it. **Review removal despite protection** requests a new preview for
   this operation only.
3. Check the drive, version, signer fingerprint and file list. Type the
   exact version including the leading `v`, then choose **Permanently
   remove runtime**. Keep the drive connected until you see the receipt.
4. Choose **Refresh from drive** to check the remaining versions.

If removal stops, reconnect the same drive and open **Local runtimes**.
If the version is still installed, review the full removal again. For an
**Unfinished removal**, choose **Finish permanent removal** and review the
remaining files. After the last file is gone, the app may still need to
clear empty folders or a pending record. Every retry requires a fresh
review and the exact version. Leave the staging folder untouched if
verification fails.

### Remove a version from the command line

Use the installation profile and independently verified signer. Review the exact version, source, targets and recovery files before permanent deletion.

```sh
rlq --offline --json engines remove VERSION --verify-key KEY --dry-run > removal.json
rlq --offline --apply-plan removal.json --yes --permanently engines remove VERSION --verify-key KEY
```

Recorded generations protect the engine versions they used. If the installation profile cannot verify the complete saved history, protection extends to all versions. If saved state blocks removal, first check that affected models will still have an offline runtime. Only add `--release-retention` to both commands if you accept losing that capability. Interactive removal requires typing the version. Model data, state and host cache copies remain separate.

Keep the installation profile, signing key and vault in place throughout removal. Changing the local catalogue can stop cleanup. After an interruption, check `rlq --offline engines list` with the installation profile. Repeat the preview above with the same version and signer, then review a **new** plan. If the version moved into staging, the destination identifies the original operation and the plan lists only the remaining files. An empty selection can mean only directories or a local record remain. Unexpected contents stop cleanup. Preserve the staging area and installation profile for inspection if verification fails. Resolve the pending removal before reinstalling that version or forgetting the vault.

## Verify portable programs

Stored-runtime `run`, `open`, `shrink` and `serve` provide checks or previews only. For interactive chat with an existing local provider, see [the Ollama instructions](INTEGRATIONS.md#chat-with-an-already-loaded-ollama-import). Do not run unsigned launcher templates from removable storage.
The macOS and Linux development templates reject links at the launcher,
its directory, the application directories and the executable. They set
offline mode, use a fixed system path, and pass only the home and optional
private state directory from the environment. These shell checks cannot
authenticate a drive or protect against concurrent replacement. Use an
independently trusted installation on untrusted media.

A separately trusted installation of the same release on macOS, Linux
or Windows (experimental, native trials pending) can
verify all three launchers and five portable program files without running
them. Use absolute paths and an Ed25519 public key confirmed independently
of the drive. Keep the records outside the drive tree. On Windows use exact
long names with drive letters and backslashes, such as `E:\` and
`C:\ReleaseRecords`. This check enables no Windows vault writes.
No production key or signed program set ships with this build.

```sh
rlq verify-programs --vault "$DRIVE" --from "$RELEASE_RECORDS" --verify-key "$PUBLIC_KEY"
```

Compare the reported inventory digest with your independently retained
release information. A match covers the listed bytes at inspection time.
It does not check libraries, runtime assets, OS signatures, bootability or
later changes. Stop on any discrepancy. See [release evidence](../RUNTIME.md#detached-program-evidence).
