# Reliquary AI

This development build saves local folders, checks signed archives and repairs recoverable damage offline. Stages 1–4 have development work in place. All four acceptance gates remain open. Keep your originals and use disposable copies for testing. Native Windows writes and model execution are unavailable. See [the test ledger](docs/STATUS.md) before relying on this build.

Start with [Download and store Qwen, DeepSeek and other public models](docs/MODEL-DOWNLOADS.md).

On macOS, launch the [optional desktop gallery](desktop/README.md) with `./desktop/run`. To build without opening a window, use `./desktop/run --build-only`. The local app is `target/debug/Reliquary AI.app`. Open **Browse** for the bundled catalog. **Search Hugging Face** looks up a name, and **Browse online** shows popular or recently updated repositories without requiring a query. Start with disposable copies. Saving, copying and repairing use real vault actions after review.

Use `rlq vault list` to see remembered locations without selecting a vault.
On Unix, `--vault` takes precedence over `RELIQUARY_VAULT`. With neither set,
the CLI first checks for a registered vault containing the executable,
then a configured default, then a single connected registration. It checks
the original ID, key and descriptor. When several match, choose by ID, label and free space in a terminal. Scripts
receive the candidate IDs and can use an explicit path. A disconnected vault can still have a
historical inventory. Use physical paths without links for saved plans or
pass the JSON on standard input with `--apply-plan -`.

On Unix, preview a default with
`rlq --vault /path/to/registered-vault settings set default-vault current --dry-run`.
Review the ID and repeat with `--yes` to apply. Use `none` in place of
`current` to clear the setting before forgetting that vault. Check
`rlq settings get` for the current ID. Use `rlq --vault /path/to/registered-vault undo`
on the same vault to reverse the most recent settings change.

For manual setup, put `default_vault = "VAULT-ID"` in the private
`config.toml` beside `identity.key`. Replace VAULT-ID with the registered ID
from `rlq vault list`. Use a regular file owned by you with mode 0600 and
no links. Remove the default setting to clear it.
If the default is disconnected, `list` can show its history. Other operations
requiring that vault stop until you reconnect it or specify another vault.

The local gateway defaults to 127.0.0.1 on port 8642. Set `port = 9123` in
the same file or preview `rlq settings set port 9123 --dry-run` with a
registered vault selected. Review the change before applying with `--yes`.
Use `settings set port default` to clear the override. A command's explicit
`serve --port` wins over the saved value. The setting affects routing previews.
It never starts a server, changes the bind address or selects a remote service.

Chat history defaults to off. Preview a change with `rlq settings set history on --dry-run`. Use `off` to disable it or `default` to remove the override. `rlq run MODEL --no-history --dry-run` shows the one-session override without changing settings. This preference covers Reliquary AI on this computer. Other providers may keep their own records. Changing this preference does not erase saved chats or start a model.

The terminal chat adapter only saves when history was enabled at session start and you explicitly approve `/save`. Each save includes completed prompts and visible answers in a private plain-text JSON file under `RELIQUARY_HOME/chat-history`. The adapter has been tested with synthetic replies. Live chat still needs a verified runtime.

Use `rlq clear-history --dry-run` to review **all local chat files for all vaults**, including interrupted saves, even with no drive connected. Run `rlq clear-history` and type the displayed confirmation ID to delete them. Scripts require both `--yes` and `--permanently`. No transcript contents are printed. After an interruption, review the remaining files with a new preview. The command leaves history preferences, signing keys, caches, comparison reports and the operations log in place. Deletion cannot guarantee secure erasure.



## Try a local archive

Build with the pinned Rust toolchain from the workspace root. The commands below use a Unix shell and an existing private directory on a supported local filesystem. Set the example paths to physical absolute paths without links. Keep local records, input and vault separate. The parent of each new folder must exist. macOS tests used APFS. At least 2 GiB of free space must remain after the operation.

Vault creation checks the filesystem and read-only mount flag before creating the vault directory. Keep the vault root, models, recovery, control, state, staging, trash and journal folders private to their owner. The writer checks these folders before creating or replacing the lock record. It also requires owner-only read and write permissions on the lock and current journal file. Save, import, backup, removal and repair previews check storage permissions without acquiring a lock. Existing lock and current journal files must be private to their owner. A preview cannot reserve the drive or guarantee it will remain writable. Apply repeats the checks. Use `check --no-repair` for read-only inspection even when a write preview is refused.

FAT32 cannot store a single file of 4 GiB or more. Even smaller shards
can require a recovery file that exceeds this limit. On macOS and Linux
the planner checks FAT volumes through the open destination directory.
This development build refuses FAT writes. Reformatting erases data.

Linux has an experimental path for regular vault data on a private kernel
exFAT mount. It has not passed a native media trial. Keep an independent
verified copy. For qualification, use a disposable volume mounted once at
its filesystem root. The mount must be writable with `nodev,nosuid,noexec`,
the current non-root user as owner, `fmask=0177,dmask=0077`,
`iocharset=utf8` and `errors=remount-ro`. The check requires matching
mount and device evidence and refuses delegated timestamp changes.
Other exFAT configurations, including macOS, remain unsupported for writes.
Use native private storage for the local profile, keys, credentials,
runtime cache, chat and client settings. An exFAT mount does not protect
data when someone moves the drive to another computer.

```sh
cargo build --locked --release
export RELIQUARY_HOME=/path/to/private/records
export RELIQUARY_VAULT=/path/to/private/archive
export RELIQUARY_OFFLINE=1
target/release/rlq vault create --name Archive --dry-run
target/release/rlq vault create --name Archive --yes
target/release/rlq add /path/to/input --discover
target/release/rlq save /path/to/input --name sample --dry-run
target/release/rlq save /path/to/input --name sample --yes
target/release/rlq list
target/release/rlq check sample --no-repair
```

If a local save or a copy from an intact model stops midway through a
file, review the same operation again. With the original profile and
unchanged source, the writer compares the staged prefix byte for byte
and appends only the missing suffix under an exclusive file lock.
A mismatch keeps the old staging folder separate and starts a new one.
A copy from a damaged source can receive blocks out of order. With a
verified recovery index, a retry first reconstructs the expected bytes
without writing. It can then fill missing ranges and zero-filled gaps in
private staging, including a file that already has its final length.
Conflicting nonzero data or more than 65,536 gaps trigger a fresh stage.
Local saves, imports and managed backups recheck staged content and show
the remaining copy bytes. Space estimates deduct verified complete files
and whole allocation units inside matching ranges. Missing blocks, recovery
data and generation history still need space. Only a plan for the same
destination can count staged bytes. Keep the same profile and staging files
when applying a saved plan. Source and donor read totals exclude the extra
verification pass.

If a save or copy stops while writing recovery data, review and approve
the same operation again. With the same private profile and unchanged
input, the writer can recheck and reuse the staged payload files. It
keeps unfinished recovery streams in a separate staging folder and
rebuilds protection before publishing. The retained folder can still
appear as unfinished work after the model passes verification. Allow
space to rebuild protection. No staging data is automatically deleted.

Use `rlq list` to find the retained staging ID. After checking the saved
model, preview `rlq recovery discard-repair JOB_ID --dry-run` with the
full ID and the original profile. Review the destination, names, sizes and
SHA-256 digests. Omit `--dry-run` and type the ID to permanently remove
only that retained folder. Scripts require both `--yes` and
`--permanently`. If interrupted, review the remainder again. An empty
selection can mean only the folder or the cleanup record remains. The
original profile keeps a signed checkpoint before removing the empty
folder, so `rlq list` can still show the job until you finish cleanup.
The original signed receipt stays in the private profile. This command cannot remove
active save or copy jobs, download checkpoints, or older staging folders
without a signed retention receipt.

On a first terminal visit, review estimated space and enter the full path to a new folder or an existing vault. Leave it blank to cancel. The space list includes the system root and up to twelve recognised volume paths under /Volumes on macOS or /media, /run/media and /mnt on Linux. It can miss mounts and include internal or read-only volumes. The menu suggests at most one writable USB volume above the 2 GiB reserve. It prefers the eligible volume with the most estimated free space. On macOS it looks for single-store APFS with ownership enabled. On Linux it checks for a direct USB device using an ext filesystem or XFS. USB attachment alone cannot prove that a disk is external or independent. Confirm the drive yourself. Creation has its own preview. Choose “Finish for now” to leave the vault empty, or start a separate save. No drive contents are scanned to build the space list.

In the source vault, choose **Check backups without repairs** and enter the model name or ID. Select one backup by label and ID, or choose **Choose several backups by number** and enter up to eight different numbers separated by commas. Leave the number list blank to cancel. Read each result and the storage warning separately. Two intact copies on one disk can both be lost if that disk fails.

For **Recover onto a spare drive**, prepare an empty vault on healthy storage first with `rlq vault create "/path/to/spare"`. Start from the damaged vault, enter the model name or ID, then enter the full paths to the backup vault and the spare vault in that order. Check the source ID and both paths before answering yes. Blank answers cancel. The menu declines to replace an existing copy. Check the recovered model from the spare vault before relying on it.

The terminal menu offers Chat readiness (`rlq open --dry-run`) and Ask. Chat shows memory requirements until a verified runtime is available. Ask can review stored helper candidates or use an already loaded Ollama or LM Studio model. Choose question only or grant inspection for this request. Review the listed tools and type the exact loopback address and port to send. Press Enter to cancel. A local service can retain or forward requests. Offline mode allows previews only.

To check a backup now, find the destination ID with `rlq vault list`. Run
`rlq list MODEL --verify-backup VAULT_ID` from the source vault. Omit MODEL
to check every listed model. This reads the files on both sides and can take
time. The registered destination must have a valid signed acceptance statement
for each copy. It leaves both vaults and remembered checks unchanged. Exit 6 means at
least one pair could not be verified. Check the separate disk finding as well.
Two valid copies can still be on the same physical drive.

Repeat the option to check up to eight distinct registered backups at once.
For example, substitute your two backup vault IDs in this command.

```sh
rlq list MODEL --verify-backup FIRST_ID --verify-backup SECOND_ID
```

The report groups models with identical content and counts each verified
vault once, including the source if verified. The independent count is the
largest group for which every pair has confirmed disk separation. Three
verified vaults on one drive count as one copy. Unknown disk relationships
cannot increase that count. If you set a copy goal, the report shows how
many more independent copies you need. Zero or one confirmed copy is at
risk even if your goal is lower. This check never changes your records.

The explicit backup check compares disk evidence before and after reading the
vaults. On macOS it recognises a single-store APFS pair across internal Apple
Fabric and external USB disks. On Linux it recognises a USB mass-storage disk paired with either a direct
PCIe NVMe disk or a SATA disk on a direct AHCI port. The SATA case requires
a 64-bit NAA-5 world wide name. Both filesystems must be ext or kernel exFAT. The
Linux check requires distinct device identifiers and stable kernel disk
sequence numbers. It does not count a stacked volume or a path name as proof.
An inconclusive result means you still need to verify physical separation.
The finding applies only to that check. A virtual machine, storage controller
or misleading device firmware can hide shared hardware.

Use a model ID from `rlq list` for an exact selection. If a name matches several models, the command exits 4 with `MODEL_AMBIGUOUS`. The JSON error includes sorted `model_ids` and a read-only command for each match. A canonical model ID always means that identity, even if another model uses the same text as a display name.

The two main commands are interchangeable. Use `reliquary` if `rlq` is taken, or invoke the binary by its full path. Avoid replacing an existing command. With no arguments a terminal offers a menu. For a script use `--json`. A change without approval exits 4 and includes its plan. A preview with `--dry-run` exits 0. For exact replay save the JSON preview in private storage. Repeat the command without `--dry-run` and place `--apply-plan /path/to/plan --yes` before the subcommand. Plans expire after 30 minutes. Treat plans as private because they contain local paths.

A no-repair check exits 6 on detected damage. Preserve the damaged source. Review `check sample --dry-run` before considering `check sample --yes`. Stop if a drive is unreliable. Keep separate verified copies on independent hardware. Create a second vault with the same local identity and use `copy /path/to/second --model sample` to preview the copy. A remembered path or a second directory does not prove physical independence. Removal moves one entry to trash. It releases no space. Preview `undo --dry-run` before approving. It can restore an eligible removal, move a newly imported entry to trash or restore the previous backup priority. It never removes the original imported files. Reusing an existing archive does not create an undo target.

## Local development commands through Stage 4

Use a separately selected test vault and the current build. Running `cargo build --locked --workspace` produces the debug binaries. Existing release binaries may predate these commands.

| Command | Current behaviour |
| --- | --- |
| `rlq fit sample --on "32GB Mac"` | Estimate memory without running a model. |
| `rlq check --drill` | Check signed files offline and report outcomes. Exit 6 means the drill is incomplete. |
| `rlq save --plan 250GB --for coding,writing` | Review dated model recommendations and backup costs offline. Add `--to /path/to/registered-vault` for checked replica status, volume-loss risks and a budget capped by current free space. The planner reserves backup space on a selected vault only when the system confirms separate physical disks. Without a destination, the estimate assumes a hypothetical second drive. By default, smaller high-priority backups get space first at their estimated peak byte cost. Use `--broader` to cover requested uses first. Only optional selections use whole-GB rounding. The estimate never counts a proposed copy as verified. Refresh each pinned choice with the displayed dry run in the intended vault. Add a [signed engine estimate](#budget-for-engines) to include runtime costs. |
| `rlq save --later OWNER/MODEL --dry-run` | Preview a private wish. Approve separately to store it. |
| `rlq check --sources --dry-run` | Review the repositories and revisions that would be sent for public metadata checks. Approval permits a network request and private history update. |
| `rlq pack export /absolute/path/pack.toml --dry-run` | Preview export of checked public Hub selections. A local-only entry blocks export. Replacing a reviewed file, even with identical bytes, requires a fresh preview and approval. Keep the pack private unless you choose to share it. |
| `rlq pack save /absolute/path/pack.toml --dry-run` | Review all pinned entries, licences and total download. Add `--index 1` to select only the first. This requests public metadata. Each model is sealed independently. If a later entry fails, inspect `rlq list` and approve a fresh plan to retry. |
| `rlq ask "What fits?" --dry-run` | Show unqualified helper candidates without transmitting the request. |
| `rlq compare tasks.yaml --model first --model second --repeat 2 --blind --dry-run` | Validate the local task file and count models passing preliminary chat and memory checks. Add `--runtime-key ed25519:PUBLIC_KEY --engine-version v1.2.3` to check an exact signed inventory. Neither check authorises inference or writes reports. |

Automatic source checks are off by default. In a registered vault, run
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

Use `--limit 5MB/s` on a Hub or direct HTTPS save. The limit applies to payload bytes and allows short bursts after checkpoint writes. Hub and resumable direct saves also accept `--between 22:00-07:00`. For a direct save, supply `--sha256 DIGEST` and use a server that supports byte ranges with a strong ETag. The client checks the window even while waiting for response headers or stalled payloads. It closes the interrupted transfer, retains completed checkpoints and checks the source again before resuming. Constrained transfers use one stream. The local time window applies to weight transfers. Metadata requests can occur while planning. Keep the process open during a scheduled pause.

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
Check an output folder separately. Its provenance cannot be inferred from
a quantizer present on the drive.

Use `rlq shrink MODEL --on "16GB Mac" --context 4096 --dry-run` to
check a target machine. Omit `--on` to use currently available memory.
For eligible GGUF inputs with known context and attention settings,
the preview shows the largest smaller weight file allowed by the fit
estimate and a separate limit after storage checks. The storage estimate
assumes one GGUF, retained licence and model card files, protection data,
metadata, a temporary index and the safety reserve on this vault.
Actual conversion needs additional workspace. A positive limit cannot
guarantee that a compatible quantization exists.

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

Stored-runtime `run`, `open`, `shrink` and `serve` provide checks or previews only. For interactive chat with an existing local provider, see the Ollama instructions below. Do not run unsigned launcher templates from removable storage.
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
later changes. Stop on any discrepancy. See [release evidence](docs/RUNTIME.md#detached-program-evidence).

### Local MCP inspection and offline jobs

Keep the same private profile and vault connected during an MCP session. If you move or replace the profile, start a new session and review a fresh plan. Earlier vault-only requests cannot be reused for delegation or helper previews.

Keep untrusted agents confined to the stdio channel. An agent with shell, terminal or private home access could impersonate the operator. On Unix, adding `--level save --allow-inventory` lets the session retain up to 32 previews and submit a signed private request with `request_approval`. In a separate trusted terminal, run `rlq approve PLAN_ID` and review the displayed caller, vault and effects. Enter the exact ID to record a single approval. Press Enter to cancel. Approval alone makes no vault changes.

On a default Unix build, start `rlq mcp --vault /absolute/test/vault --level look` through a trusted stdio client. By default the tool list is empty. Adding `--allow-inventory` discloses confirmed IDs, counts, sizes, estimates and protection warnings to that client. The `plan_check`, `plan_shrink` and `plan_remove` tools may read an entire confirmed model to calculate a preview. Preview IDs are temporary and cannot approve or apply changes. Client software may transmit those results elsewhere. Look sessions cannot apply changes or execute models. Network access is off by default. `rlq mcp --install codex --vault /absolute/test/vault --dry-run` previews the look-only registration and leaves client configuration unchanged. Review the proposed entry before removing `--dry-run`. The installer requires an existing private Codex profile (`CODEX_HOME` or `~/.codex`) and a trusted local Reliquary AI executable. It appends the tested server entry to config.toml after approval and refuses to overwrite an existing entry. The profile must be owned by you with mode 0700 and any existing settings file must be private. Close other settings editors first. Codex will know the program and vault paths. Grant `--allow-inventory` only if the client may read those results.

With inventory permission, `plan_set` accepts a size such as `250GB` and comma-separated uses such as `code,writing`. It returns coverage gaps and aggregate space estimates without file names, model IDs or repositories. Remaining bytes subtract the reserve, proposed backups and new models. A reserve shortfall means the capacity is too small even before adding data. Engine space is unknown and the separate-device estimate is independent. This preview never selects a drive, even with `--copy-to`.

Close settings editors before approving installation. If the client settings file changes or is replaced, preview the registration again, even if the visible text is identical.

For Claude Code, run `rlq mcp --install claude-code --vault /absolute/test/vault --dry-run`. Review the client, scope, arguments, permissions and vault identity before approving. The installer writes only the user-level stdio entry in `.claude.json` under the configured `CLAUDE_CONFIG_DIR` or your home directory. That directory must already be private (0700) and any existing settings file must be private, with no symbolic link or additional hard link. If using a separate profile, point both programs at the same private directory. Close the client before applying changes. Registration shares the program and vault paths with the client and makes the server available across projects. The initial tool list is empty unless you explicitly grant inventory access.

Isolated registration tests covered Claude Code 2.1.358, earlier Claude Code 2.1.153 and Codex 0.138.0 on Apple Silicon. The installer edits the settings directly without starting the client. It reports the tested version and cannot establish which version you run. The installed Codex app-server and Claude Code 2.1.358 also exercised read-only planning and separately approved local folder imports in disposable profiles. These tests used scripted inputs and a test terminal. The installer always registers look access.

For Claude Code, `rlq serve MODEL --for claude-code --dry-run` previews a text-only session with tools, MCP configuration and slash commands disabled. The isolated 2.1.358 and 2.1.153 clients received synthetic streamed answers through the local gateway. It discards the additional environment message sent by 2.1.358 in a single print request. The main prompt can still contain client instructions and local information. The text adapter checks the streamed reply against the requested model and token limit. Tool events, extra fields or incomplete streams interrupt the reply. Any text already displayed may be partial. Actual generation and interactive tool use remain unverified. This preview never launches a client or creates a credential.

Use `rlq serve MODEL --for codex --dry-run` to inspect the Codex routing arguments. An isolated Codex 0.138.0 client received a single synthetic streamed answer with a read-only sandbox and a disposable profile. The text adapter strips the three remaining built-in tool definitions and rejects tool calls. The client can include its instructions and working directory in the local prompt. Never treat the preview as proof of client isolation or model compatibility.

To authorise one external search, review the exact public term and recipient before starting the server. For example, `rlq mcp --vault /absolute/test/vault --allow-search qwen --disclose-to huggingface.co` allows `search_models` with only the term `qwen`. It grants no inventory access. The server sends the term anonymously, refuses metadata redirects, returns up to three untrusted repository IDs and caches the result for the session. A search term is visible in the launch arguments. Never include secrets. Offline mode disables the tool.

For a pinned archive, add `--allow-inventory --allow-save OWNER/REPO@COMMIT --disclose-to huggingface.co`. Replace COMMIT with the exact 40-character lowercase revision. Only that repository and commit can be passed to `plan_save`. This authorises anonymous metadata disclosure to Hugging Face, including revalidation during review. The separate approval covers the archive and file requests to approved delivery hosts. Credentials, arbitrary URLs, branches and model execution are unavailable to this tool. The worker reserves the payload plus one full retry allowance, checks the remaining balance before reopening a stream and charges bytes received across attempts. Verified checkpoints can be reused. Use offline mode to disable both network tools.

In a save session, use `apply_plan` with the approved plan ID to start a pinned archive download, offline check, move to trash, approved folder import or backup copy. Use the returned job ID with `get_job`. Only the originating MCP session can inspect or cancel the job through tools. On Linux and macOS the worker runs in its own process group and can finish after the client disconnects. From a trusted terminal, use `rlq job PLAN_ID` to check its private signed status after disconnecting. The status command never retries an action. Use an independently trusted local executable outside the vault. On macOS, the executable and its ancestors must be owned by root or the current user and deny group and other writes. Use `cancel_job` during preflight or while copying payloads. A `cancelling` response means the worker still needs to stop. Poll for the final state. Sealing and in-place repair cannot be interrupted through this tool. A new approved attempt can reuse verified complete files. Copies reserve the planned byte count and charge only payload bytes entering the transfer buffer, including partial attempts. After a crash the next ledger operation reconciles signed final measurements or charges the full reservation when the transfer is uncertain. A `needs_review` result calls for local inspection before a fresh plan. Keep the original profile in place until all jobs settle. A moved profile, changed host ID or unsafe usage file can leave bytes reserved until the next accounting check in the original profile. The shared limit is 50,000,000,000 bytes per UTC day. To exceed it, the operator must also type the displayed combined byte total in the separate terminal. This exception applies only to the exact request and reviewed ledger. A changed budget or UTC rollover invalidates the exception. A new review is required if another job consumes the remaining budget before dispatch.

Only an operator starting a session with `--level full --allow-inventory` can enable permanent removal requests. The `plan_remove` tool still defaults to trash. In a full session, `now: true` requests irreversible removal of one confirmed model. The terminal displays the loss warning and remembered backup evidence. Type the plan ID and then the exact model ID to approve that one action. Press Enter at either prompt to cancel. Permanent removal cannot be undone and does not guarantee secure erasure.

See the [usability exercise](docs/USABILITY.md) and [helper evaluation guide](evals/ask/README.md) for qualification procedures.

## Archive files from Hugging Face

Search by name without creating a vault. For a curated name, Reliquary AI requests public metadata for two pinned repositories on Hugging Face. Other names send the search term to the Hub. Search does not use your token or download weights.

| Name | Chat selection | Original publisher |
| --- | --- | --- |
| `qwen` | Qwen2.5 1.5B Instruct Q4_K_M | Qwen |
| `qwen-coder` | Qwen2.5 Coder 1.5B Instruct Q4_K_M | Qwen |
| `qwen3.5` | Qwen3.5 2B Q4_K_M uploaded by unsloth | Qwen |
| `smolvlm` | SmolVLM 500M Instruct Q8_0 uploaded by ggml-org | HuggingFaceTB |

Use the existing vault and private home above for saves. Compare the chat and publisher selections, then preview one option.

```sh
rlq save qwen
rlq save qwen --variant chat --dry-run
rlq save qwen --variant original --dry-run
rlq save qwen --variant both --dry-run
rlq save smolvlm --variant images --dry-run
```

The images selection adds the matching F16 projector. Both saves the text chat selection and original files as two separate seals. Review the total space and each revision before approving. If a later transfer fails, check the reported sealed sources and run `rlq list` before retrying with fresh approval. These are file selections. Real chat and image generation remain unqualified.

When you retry a Hub, family or pack save, the CLI still checks access and metadata online. It can skip downloading an exact copy already sealed on this vault, even if you removed the transfer cache. It reads the local files and recovery data again, which can take time. Review the remaining download size and approve a fresh plan. If verification reports damage, check the existing copy before retrying.

For a different revision, filtering, schedules or optional authentication, specify a repository directly.

```sh
unset RELIQUARY_OFFLINE
target/release/rlq save Qwen3-0.6B
target/release/rlq save Qwen/Qwen3-0.6B --revision main --dry-run
```

Check the uploader, commit, byte counts and paths in the preview. The default archive includes all files, possibly multiple weight formats. Repeat `--include '*.safetensors'` or `--exclude '*.bin'` with different patterns to narrow selection. Exclusions win. A single star matches within a path component, a double star can cross directories and a question mark matches one character within a component. Use the same arguments for approval. Pin the full commit for retries. On Unix press Ctrl+C once to cancel an active remote download (exit 130). A second press stops immediately. Repeat the preview and approve a new plan for the same pinned selection. The previous approval is single-use, and previously synced parts are checked before reuse. A failed publisher check, a corrupted checkpointed range or an ignored resume offset can cause one fresh transfer of that file at the same pinned revision. The plan reserves up to one additional copy for retries. A second failure stops the save. Retained parts consume space. For unconstrained digest-pinned Hub files above 256 MiB, up to four 8 MiB requests run concurrently for one file at a time. Only complete, validated batches reach the checkpoint writer. A short stream retries from the last synced 8 MiB boundary. A server that ignores a range triggers an isolated single-stream attempt. A 416 response rechecks the pinned revision and requires a new plan. Connection and stream errors share a ten-failure limit between checkpoints. Backoff adds jitter and honours longer server waits. Access restrictions stop the operation.

Choose a smaller set with `--variant gguf` for one preferred GGUF family, an exact label such as `--variant Q4_K_M`, or an exact GGUF path. Use `--variant original` for the repository’s safetensors and related files. This describes the files in that repository. It does not establish who created them. These selections retain companion files and reject filters that would remove required parts. A missing shard, conflicting GGUF headers or inconsistent safetensors index blocks that selection. Use the default `--variant archive` for inert preservation of incomplete or unrecognised formats.

The preview groups omitted files by reason and shows their combined size. Use `--details` or `--json` for each path and exact byte count. The public reference points to the pinned repository. For Apache 2.0, MIT and CC BY 4.0 labels, the preview includes a local reminder and a link to the licence. No licence site is contacted. For other labels, review the terms in the repository. Make a new preview if an older plan lacks these fields.

Licence labels never filter local saves. Check the terms yourself before use or sharing. Private and gated repositories, unsupported origins and files without usable publisher evidence are unavailable in this build. A selected archive may lack required companions. It carries no execution or compatibility guarantee. Set `RELIQUARY_OFFLINE=1` to disable remote requests or build with `cargo build -p rlq-cli --no-default-features --locked --release` for local use.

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

Anonymous requests ignore `HF_TOKEN`. For an authorised request, add `--use-hf-token` after `save OWNER/MODEL` in both preview and approval. This sends the environment token to the official Hub immediately for metadata, including during preview. On Unix, also pass `--allow-hf-token-file` to permit the private `~/.cache/huggingface/token` file when the environment variable is absent. The two flags together authorise use during preview. A present but invalid environment token stops the request. Changing the credential source requires a new plan. Redirects receive no token. Keep the token out of arguments and plan files. This option does not enable private archives or accept gated terms.

## Prepare for recovery

After a save or import, the CLI offers a separate recovery export. Run it once
per model while the archive still passes a full check. Preview the example
below with `--dry-run` in place of `--yes`. A same-volume warning means
one failure could destroy both the archive and the evidence. Even without
that warning, confirm the destination is physically separate.

The JSON preview lists each evidence file, its size and its SHA-256.
The total includes the recovery guide and identity record. Storage estimates
round each file up to a full allocation unit. Use a fresh preview for older
export plans. Keep the source and destination folders in place until the
command reports success. A failed export may leave a folder named with the
operation ID. Verify any final folder separately before relying on it.

The evidence identifies the signed archive. It cannot restore missing model
weights by itself. New exports include recovery instructions and the signed
destination acceptance statement when one is present. A local inventory
helps detect accidental loss of these files and the requested index.
Keep the whole export under independent control. Someone able to replace
it can replace the inventory too.

Choose a new folder under a parent directory private to you. Replace the example paths below. Keep the resulting evidence safe, together with a trusted copy of the recovery executable. Files obtained from an untrusted drive alone cannot establish its identity.

```sh
target/release/rlq recovery export sample --to /other/private/evidence --with-index --yes
target/release/rlq recovery verify /other/private/evidence
```

### Inspect a model before deciding whether to trust it

Run `rlq --vault /path/to/vault check MODEL_ID --no-repair` even if this
computer has never seen the vault. The command reads the payload and repair
data without saving trust or changing the archive. If all bytes match but
the signer is unconfirmed, it shows the key fingerprint and record digest
and exits 4. In JSON, `error.inspection.integrity_matches` is true and
`intact` is false. Compare the identifiers with independent evidence.
A matching signature by itself cannot identify who supplied the vault.

Damage or a conflict between signed record replicas exits 6. Keep the
originals for recovery. Registering the drive alone does not authorize repair.

### Confirm one model in a fresh profile

Keep the SHA-256 of `identity.json` printed at export time in a trusted
location separate from both drives. The JSON field is `identity_sha256`.
On a new computer, replace HASH with your separately saved digest and run
`rlq recovery verify FOLDER --identity-sha256 HASH`. A match returns exit 0
and `reference_matches: true` in JSON. A mismatch returns exit 6. Without
the option, the command prints the observed digest for manual comparison.
Neither command changes local trust.
Windows support for this read-only command is experimental. Use an absolute
local path such as `C:\ReleaseRecords\Model`. Native Windows trials are
pending. This checks the exported records only. It cannot confirm the
model files, adopt a signer or restore a model.
A hash obtained only from the folder you are checking cannot establish its
origin. If you lost the independent reference, leave the identity unconfirmed.

For an intact model, replace the placeholders with the exact model ID,
absolute paths and your previously retained 64-character lowercase hash.

```sh
rlq --vault /path/to/vault recovery adopt MODEL_ID --evidence /other/private/evidence --identity-sha256 HASH --dry-run
```

Compare the vault and model IDs, signer fingerprint and record digest with
your evidence. To approve, repeat the command without `--dry-run` at a
terminal or replace it with `--yes` in a script. To apply an exact saved plan,
repeat the full command with the independent reference and place
`--apply-plan PLAN_FILE --yes` before `recovery` instead of using `--dry-run`.
Keep the reviewed files in place. If you replace an evidence file, even
with a byte-for-byte copy, inspect the new evidence and make a fresh plan.

The operation reads the complete seal, registers the vault and remembers
only that model's identity in the local profile. It does not copy a signing
key, confirm other models, write to the vault or authorize execution. Future
repairs require separate approval. Keep the original export. Older exports
without a vault descriptor digest still work for verification and recovery.
They cannot establish the descriptor for this command.

### Combine damaged copies into a healthy vault

Choose an existing healthy destination vault on separate physical storage with no copy of this model. Keep the source and donors connected and unchanged. Use the local profile that knows their identities. The destination must share the source signing identity.

```sh
rlq --vault /path/to/source check MODEL --from /path/to/donor --restore-to /path/to/healthy --dry-run
```

Repeat `--from` for additional matching vaults. Review the destination and storage warnings before approving. A preview can read the damaged files and the donor blocks needed to fill gaps. If repair is impossible with the supplied blocks, exit 6 reports how many additional distinct positions you need across all repair windows. An unverified or missing index cannot support a block count. A matching donor can supply a verified index. When every index is missing, recovery requires every original file to match its signed length and SHA-256.

For a new single-model copy, `source_bytes` and `donor_bytes` measure data and parity reads while assembling the new copy, including rereads. They exclude metadata, diagnostics and final verification. `reconstructed_blocks` counts original blocks rebuilt using parity. After recovery, run `rlq --vault /path/to/healthy check MODEL --no-repair` to check the result independently.

### Recover to a separate folder

Locate the sealed folder under `models` using the location in `list --json`. It contains `model.json`, `SHA256SUMS`, `repair` and `files`. To inspect a folder in its original vault without an export, run `rlq-recover verify /vault/models/SLUG/REVISION` with the actual absolute folder path. The tool reads the public key from that vault and checks both signed records, payload, checksums, indexes and recovery data. Matching bytes return exit 4 with the signer fingerprint and `IDENTITY_UNCONFIRMED`. A changed vault could supply a different key and record together. Compare the fingerprint and record digest against separately held evidence. Detached folders and copies signed under another vault key need `--evidence`.

Restoration requires the exported evidence. Use a fresh path on healthy storage. Add `--from /path/to/other/sealed-folder` to restore from an additional copy of the exact signed record. No original signing key or catalogue is required.

Experimental Windows builds support read-only `rlq-recover verify`. Use exact local paths with drive letters and backslashes. Windows restoration remains unavailable pending secure write support. Keep both trees stationary while checking. The [Windows Server 2022 smoke test](https://github.com/eliharoun/reliquary-ai/actions/runs/52291415749/job/161715638566) passed on an earlier build. Windows 10 qualification remains pending.

```powershell
rlq-recover verify 'E:\models\example' --evidence 'C:\ReleaseRecords\Model' --identity-sha256 $RetainedDigest
```

If both local copies of `model.json` are missing, the separate export can
supply the signed record. The tool compares each surviving record and
signature with the export. A conflict stops restoration. Keep the originals
and locate independently held evidence for the same model.

If both local indexes fail, verification uses the exported index to count damaged blocks. Without an authenticated index, only whole-file checks are possible. Restore can also use the surviving index of an explicitly supplied matching donor. If every index is missing or damaged, restore can still rebuild the seal in a new folder when every signed file length and SHA-256 matches. Otherwise it refuses before approval. Recovery previews may read the payload again to check whether the available blocks suffice.

The restore preview includes space for folders, rounded file sizes and
repair work. Keep another 2 GiB free on the destination. Restoration
checks available space again before recording intent and during staging.

A restore plan can be used once. Its 30-minute approval window must still
be open when the tool records intent after checking the source and donors.
If it expires during those checks, review a fresh plan. Once intent is
recorded, the restore can continue beyond that window.

The tool locks the private destination
parent and leaves a small `.rlq-restore-<operation ID>.intent` file beside
the restored folder. It contains only the approved plan digest. Keep it
in place even if you move the result. If restoration stops after that file
appears, preserve any staging folder and review a fresh plan. A preview or
a failed preflight creates no intent file.

Keep the source, evidence, donor folders and destination parent in place until the restore finishes. Replacing a reviewed evidence file, even with an identical copy, requires a fresh plan. If a folder moves, stop and inspect the original location before retrying. A failed restore can leave an unpublished folder named with the operation ID. A failure detected after the final rename can leave a result that needs separate verification.

The decoder keeps up to 16 MiB of donor blocks in memory per repair window. Larger repairs can reread additional positions from the selected donor. Each read must match the authenticated block hash. The restore result includes those repeated reads in `donor_bytes`. Diagnostic scans and preview reads are separate.

If you kept the SHA-256 of `identity.json` separately at export, add `--identity-sha256 HASH` to each command below. Use the 64 lowercase hexadecimal characters from your independent copy. A checksum taken from the folder you are checking cannot establish its origin. When using `--apply-plan`, repeat the same checksum on the command line. If you move or replace the evidence, review a new plan.

```sh
rlq-recover verify /path/to/sealed-folder --evidence /other/private/evidence
rlq-recover restore /path/to/sealed-folder --evidence /other/private/evidence --to /healthy/private/result --dry-run
rlq-recover restore /path/to/sealed-folder --evidence /other/private/evidence --to /healthy/private/result --yes
```

After recovery, run `shasum -a 256 -c SHA256SUMS` on macOS or `sha256sum -c SHA256SUMS` on Linux from inside the verified result. The payload is under `files`. Avoid executing scripts or trusting model code. A checksum comparison checks bytes against the supplied list. Independently protected evidence is needed to authenticate that list.

## Store a signed offline recovery kit

Use an independently obtained **public** verification key. Never use a key
just because it came with the archive. The CLI expects an absolute directory
containing `kit.json`, `kit.sig` and `kit.tar.gz`. Keep it outside the vault
and private state. No production key or official kit has been distributed.

```sh
rlq vault create /path/to/new-vault --kit /path/to/media --kit-key "$PUBLIC_KEY" --dry-run
rlq --offline --vault /path/to/existing-vault vault add-kit --kit /path/to/media --kit-key "$PUBLIC_KEY" --dry-run
rlq copy /path/to/backup --kit /path/to/media --kit-key "$PUBLIC_KEY" --dry-run
```

On Unix, use `vault add-kit` to add a kit after setup or retry an interrupted
installation without copying a model or registering the vault. The preview
shows the kit ID for later verification. For a saved preview, repeat the
subcommand with the same media and independently checked key when applying
the plan. Up to 256 distinct kits can be stored. Reusing an identical verified
kit still works at that limit.

Review the signing key, platforms, missing builds, archive size and total
space. Repeat the complete command with `--yes` instead of `--dry-run` to
approve. The program checks the signature and checksum before copying and
again before and after publishing a new directory under `recovery/`. An
identical verified kit uses no additional archive space. Existing conflicting
files stop installation. Keep the source folder and all three files in place
during installation. Stored files must belong to the current user with
mode 0600 in a private kit folder. The installer refuses to reuse a kit
with executable or shared files and leaves it untouched.
An interrupted operation can leave a new vault,
verified model copies or unpublished staging behind. Inspect the outcome
before approving another copy.

On Unix you can check an installed kit after disconnecting the original
media. Use a public key you confirmed independently of the vault.

```sh
rlq --offline --vault /path/to/vault vault kits
rlq --offline --vault /path/to/vault vault kits --verify-key "$PUBLIC_KEY" --id "$KIT_ID"
```

The first command lists unverified directory IDs. Copy a full ID from that
list into `KIT_ID`, or omit `--id "$KIT_ID"` when there is just one kit.
The second command checks the signature, archive size, SHA-256 and private
file permissions. It reports the platforms listed in the signed record
and any missing builds. A missing kit returns exit 3. Failed authentication
returns exit 4. Keep your original recovery media if a check fails.

The kit stays compressed. Platform names describe the signer's inventory.
Independently verify and test the utility on each recovery computer. Keep a
trusted utility, public verification key and model evidence off the vault.

## Private rehearsal

For a local Cargo install from a verified rehearsal kit, start in the extracted `source` folder. Check both command names on your PATH first. On Unix use `command -v reliquary` and `command -v rlq`. If only `rlq` is free, use the short name alone in a new private prefix.

```sh
cargo install --frozen --path crates/rlq-cli --root /path/to/new-private-prefix --bin rlq
/path/to/new-private-prefix/bin/rlq --version
```

If only `reliquary` is free, substitute `reliquary` in both lines. If neither is free, stop and keep using the verified executable by its full path. Avoid `--force`. Cargo checks the installation prefix and can miss a command elsewhere on PATH. Do not add a directory that shadows an existing command. This is a private source installation with the pinned toolchain and native build tools. There is no published registry package.

With Python 3.11 or newer, the Python cryptography package, OpenSSH signing tools and the product dependencies already cached, run `python3 tests/rehearsal.py` after the release build and workspace licence check. The script builds from a vendored tree with an empty Cargo home, tests a disposable signing key and places checked results in `target/rehearsal-*/verified` after all checks finish. Use the printed directory name. The script cleans up the temporary Cargo build, unpacked source and dependency copies on normal exit and handled failures. The archive retains the offline source and dependencies. From a trusted rehearsal kit's `source` directory, run `cargo build --frozen --release -p rlq-cli --no-default-features --bin rlq-recover` with the pinned toolchain and native build tools already installed. The private test verifies the signed inventory again after unpacking, then uses the extracted executable to check, detect damage and restore a disposable sample with the original catalogue hidden. On macOS these recovery commands run with networking denied. The executable appears in `target/release`. The rehearsal key is disposable. There is no production release identity or certified installation package.

## Stage 2 development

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

### Budget for engines

```sh
rlq --offline save --plan 250GB --for coding,writing --engine-version v1.2.3 --verify-key KEY --engine-from /absolute/external/set
rlq --offline save --plan 250GB --for vision --engine-version v1.2.3 --verify-key KEY --engine-target macos-arm64-metal
```

Use an independently verified public key. The first example reserves the additional peak storage for a new standard signed set. Without `--engine-from`, the planner requires a complete installed selection and charges zero additional bytes after verification. Select a single target with `--engine-target` or the extended set with `--all-engines`. Add `--to` to inspect a registered destination instead of the current vault. Without a version and key the cost stays unknown. Run a separate `engines add` preview for installation. No planner option installs or launches a runtime.

### Check the runtime for a model

Supply the inventory signer's public key through an independent channel. The second command limits inspection to one version.

```sh
rlq --offline run MODEL --verify-key KEY --dry-run
rlq --offline run MODEL --verify-key KEY --engine-version v1.2.3 --dry-run
```

An eligible model can return `runtime_checks_pending` with the selected version, target, commit and inventory digests. The preview checks Apple Silicon Metal or a native Ubuntu CPU target. An explicit pin never falls back. A missing target or higher minimum OS can exclude a version. Damaged data or a failed signature stops selection. No program is launched. Loader, operating system trust and isolation checks are still required.

For a text model that passes the preliminary checks, the preview and offline drill show the context in tokens, the number of verified weight files, their total size and a SHA-256 for the ordered list. This digest covers the signed file names, lengths and hashes across all shards. The individual paths stay private. The preview also hashes the primary GGUF’s embedded chat template without displaying or running it.

When you supply a runtime verification key, an explicit version takes priority. Otherwise a matching signed record of generated text can select a previously working release ahead of a newer one. Reliquary AI checks the installed files again. The JSON field `generated_text` refers to historical evidence only. When a record matches, `run --dry-run` and `check --drill` show when it ran, the visible token count, measured tokens per second and whether the previous arithmetic check passed. In JSON, `runtime.previous_generation` reports speed in thousandths of a token per second. Older records can omit `chat_passed`. The private watcher can finalize signed measurements after shutdown. The public CLI still cannot launch a trusted runtime or record a live run.

When copying a model to a new vault under the same signing identity, review the signed run details included in the plan. They can include dates, context, memory class and speed. The copy excludes chat messages and preserves any existing destination state. The destination must verify the signed model acceptance and its own installed runtime before copied evidence can affect selection. A selected engine also shows its server SHA-256, signed library count and combined code size. “Required server libraries” counts the subset the server must load at startup, including indirect dependencies. The preview does not launch the engine.

A run preview or offline drill times 256 MiB of GGUF reads during verification. A drill shares one sample across eligible models on the vault. Only intact, confirmed models contribute. Smaller totals have no speed result. The observed rate can include system cache hits and excludes hashing time. It stays within the current inspection.

Below 200 MB/s, the preview compares the peak space for a fresh model copy with free space on the local profile volume. When a signed runtime is selected, the calculation includes its outstanding cache copy and temporary session files. Otherwise runtime costs remain unknown. The estimate keeps a single 2 GiB reserve. Each model is a separate option. A separate volume may still share a physical drive.

To use a faster local vault, preview `rlq copy LOCAL_VAULT --model MODEL --dry-run` with the actual destination. The copy plan checks that destination separately. Verify the original before moving an unwanted duplicate to the local vault's trash. The speed check never creates or deletes a copy.

Both this preview and the signed offline drill recheck the selected runtime's private cache if present. A damaged cache stops the review even when the drive copy is intact. A valid cache cannot replace a damaged drive copy. The JSON runtime report includes `cache_verified`, additional `cache_copy_bytes`, `cache_peak_bytes` and `cache_space_sufficient`. Space estimates allow for the 2 GiB reserve. Creating a copy still requires a separate approved `engines cache` action.

### Compare a stored runtime with the latest release

Run `rlq engines list --verify-key KEY --check` with an independently
confirmed public key. The CLI checks local signatures and files, then
compares matching versions with the public release. Other versions stay
local and receive no online comparison. A conflicting commit, archive
name, size or checksum stops the check with exit 6. Keep the files for
inspection and confirm the version and signer independently.

The comparison uses the signed record of the original archive. An
unlisted archive or missing checksum leaves a gap in the evidence.
A match grants no permission to launch the runtime.

### Check the whole collection offline

```sh
rlq check --drill --verify-key KEY
rlq --json check --drill --verify-key KEY --engine-version v1.2.3
```

Use the same independently verified public key as for a single model. The drill always stays offline. It checks the stored runtime once for eligible models and keeps each model’s verification outcome separate. A wrong signer or damaged runtime produces `runtime_verification_failed` on affected rows. Without a key the drill skips runtime verification. The current drill exits 6 because generation and isolation tests are pending. JSON results are under `error.inspection.outcomes`.

The drill also checks recovery kit folder names before and after the scan.
`error.inspection.recovery_kit` shows `missing`, `unverified` or `unreadable`.
An unreadable inventory may have changed during the scan. The drill never
uses the runtime key to check recovery media. Use `vault kits --verify-key KEY`
with an independently obtained kit key to check an archive. Keep separate
offline recovery media even when every model passes verification.

### Fetch a runtime for a separate offline installation

This development workflow needs an eligible **latest stable** release and
independently signed inventories. The last public check found no eligible
archives. The command stops when the selected files are unavailable.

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

### Store an independently signed runtime set offline

Use an absolute external directory laid out as described in
[whole-version staging](docs/RUNTIME.md#whole-version-staging). Supply the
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

### Store a conversion kit offline

On macOS or Linux, use a separately confirmed public key and an installed
llama.cpp source archive signed with that key. Select the same release and
one target triple from the recovery matrix. Keep the external
[kit directory](docs/EXTENSIONS.md#conversion-kit-storage) separate from
the vault and profile. Save the preview outside all three.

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

### Repair a stored runtime version

By default, use the installation computer with its original private catalogue
and identity. For recovery on another computer, export the recovery record
while the installation is healthy. Check the external signing key independently. Review the damage
report and peak space before approving the second command.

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

### Prepare a second computer for offline runtime recovery

On the installation computer, choose a new absolute file path in a private
directory outside the vault and local profile. Keep the record on separate
media. The software checks path separation only. It cannot prove that the
media are physically independent.

```sh
rlq --offline --json engines export-recovery VERSION --verify-key KEY --to FILE --dry-run > export-plan.json
rlq --offline --apply-plan export-plan.json --yes engines export-recovery VERSION --verify-key KEY --to FILE
```

Save the SHA-256 from `data.files[0].sha256` in the preview through a
separate trusted channel. The exported file contains the installing
computer's public key, signed recovery digests, target names and vault
identifiers. Keep the private identity key on the installation computer.

On the receiving computer supply the original runtime signer and the
independently retained export digest. Never take the expected digest from
the same untrusted media as the export. Check the damage preview first.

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
[tests/runtime_inventory.py](tests/runtime_inventory.py) uses a disposable
test identity. Neither the example key nor its files are release material.
For protected runtime targets the verifier regenerates the expected repair
hashes from the authenticated payload and reports `recovery_verified`.
A payload with neither repair data nor checksums reports false. Partial or
inconsistent coverage fails inspection. Version-level source archives have
separate signature and recovery checks. The signed source and targets must
agree on the commit. These checks do not establish OS loader behaviour or
host compatibility.

### Remove an installed runtime

Use the installation profile and independently verified signer. Review the exact version, source, targets and recovery files before permanent deletion.

```sh
rlq --offline --json engines remove VERSION --verify-key KEY --dry-run > removal.json
rlq --offline --apply-plan removal.json --yes --permanently engines remove VERSION --verify-key KEY
```

Recorded generations protect the engine versions they used. If the installation profile cannot verify the complete saved history, protection extends to all versions. If saved state blocks removal, first check that affected models will still have an offline runtime. Only add `--release-retention` to both commands if you accept losing that capability. Interactive removal requires typing the version. Model data, state and host cache copies remain separate.

Keep the installation profile, signing key and vault in place throughout removal. Changing the local catalogue can stop cleanup. After an interruption, check `rlq --offline engines list` with the installation profile. Repeat the preview above with the same version and signer, then review a **new** plan. If the version moved into staging, the destination identifies the original operation and the plan lists only the remaining files. An empty selection can mean only directories or a local record remain. Unexpected contents stop cleanup. Preserve the staging area and installation profile for inspection if verification fails. Resolve the pending removal before reinstalling that version or forgetting the vault.

### Compare a provider weight without importing it

For a confirmed, intact single-file chat GGUF that fits this host, preview
the weight storage required by a provider. With no folder specified,
Reliquary AI skips the provider weight scan. To compare bytes, choose the exact
external model folder for LM Studio or the models root and relative
manifest for Ollama.

```sh
rlq run MODEL --dry-run --engine lmstudio --provider-folder /path/to/model
rlq run MODEL --dry-run --engine ollama --provider-folder /path/to/models --provider-item manifests/registry.example/user/model/latest
```

The check reads model bytes and compares SHA-256. A matching weight does
not qualify the provider, template or settings. LM Studio defaults to a
copy estimate. Add `--connected-drive` to preview an external link that
requires the drive to remain attached. The estimate covers weight bytes
only. On Apple Silicon an Ollama preview also checks the CLI in
`/Applications/Ollama.app` against the exact build tested with an isolated
import. A match shows `tested_cli_version`. This check never starts Ollama,
connects to a server or authorizes an import. Use the separate command below to request an import.

### Import into local Ollama

The HTTPS build on Apple Silicon supports the tested Ollama 0.35.1 CLI.
Start your trusted local service separately. Confirm it listens on
`127.0.0.1:11434`, cloud forwarding is disabled and the folder is its
existing private models root on APFS with a user-owned `blobs` directory.
The service can keep or forward weights. Its version response cannot authenticate the listener or establish
the folder it uses. Only proceed if you trust it with the full model.

Choose one intact, confirmed single-file chat GGUF that fits the host.
Set `STORE` to the absolute models root and replace `MODEL` with its
Reliquary AI model ID. Check the destination tag, copy size and peak storage before
approving. The dry run makes no connection.

```sh
rlq --json import-ollama MODEL --provider-folder "$STORE" --dry-run > import-plan.json
rlq --apply-plan import-plan.json --yes import-ollama MODEL --provider-folder "$STORE"
```

The second command checks the store before staging and again before
upload. Each check creates a fresh 32-byte random blob and removes it
after checking whether the service can see it. A mismatch stops the import.
This helps detect a wrong folder, even for an empty collection. It cannot
authenticate the listener. A crash may leave the temporary blob behind.

Reliquary AI then sends a verified private copy to Ollama. The original
stays in the vault. The result names the new `reliquary/<plan-id>` tag
after matching the tag digest to the stored manifest and checking the
blobs and original. A failed or interrupted import can leave provider data. Check the tag before making a
fresh plan. Offline mode refuses this command. No inference runs.

### Chat with an already loaded Ollama import

On the same supported build, independently verify the local service,
disable cloud forwarding and load the exact imported tag in Ollama first.
Use its actual context length. The service can keep or forward prompts
and earlier turns even when Reliquary AI history is off. The development
tests used simulated replies. Live inference is still unqualified.

Replace MODEL with the vault model ID and PLAN_ID with the ID in the tag
returned by the import. Run in a private terminal. Omit `--browser` for
terminal chat.

```sh
rlq run MODEL --engine ollama --provider-folder "$STORE" \
  --provider-item manifests/registry.ollama.ai/reliquary/PLAN_ID/latest \
  --context 4096 --no-history --browser
```

Check the tag and type the displayed service address to allow this
session. Open the one-time browser link privately within one minute.
Use the tab that opened the link. The server checks both its private
cookie and a second value kept in that page. Reloading the page loses
that value. Stop the session in the terminal and start a new one to reconnect.
End the session on the page or press Ctrl+C in the terminal. Closing the
tab alone may leave the listener running until the one-hour limit.
Terminal chat accepts `/help`, `/new`, `/save` and `/quit`. To save a
conversation, enable local history before starting, omit `--no-history`
and approve the requested save in the terminal. Clearing the page only
clears the displayed conversation.

### Estimate memory without starting a model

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

On a registered vault, `rlq fit --remember --dry-run` previews a local
capacity comparison. Approve it with `rlq fit --remember --yes`. The first
update lists eligible chat models that fit installed memory. Later updates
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

## Reading order

1. [Agent operating rules](AGENTS.md)
2. [Product, architecture and engineering rules](docs/SPEC.md)
3. [Vault, identity, copies and transactions](docs/VAULT-FORMAT.md)
4. [Repair format, recovery procedure and vectors](docs/REPAIR.md) and [machine-readable vectors](docs/repair-vectors.json)
5. [Source resolution, transfer, formats and imports](docs/SOURCES.md)
6. [Actions, approval, terminal, menu and output](docs/INTERFACES.md)
7. [Stage 2 runtime and offline proof](docs/RUNTIME.md)
8. [Stages 3 to 5](docs/EXTENSIONS.md)
9. [Ordered work, feature ownership and stage gates](docs/BUILD.md)
10. [Test cases, security checks and release qualification](docs/ACCEPTANCE.md)
11. [External checks, packaging and release ownership](docs/RELEASE.md)
12. [Decision log](docs/DECISIONS.md) and [progress ledger](docs/STATUS.md)

For future UI work, start with the [approved Slate Blue gallery handoff](docs/ui/HANDOFF.md).
It includes both themes, workflow mockups, design tokens and local artwork. The desktop preview remains design-only.

## Quick inspection

Use `rlq check sample --quick` to compare file details with the last full check.
A missing baseline is reported as unknown. This read-only shortcut cannot
verify payload bytes or refresh the full-check date. Use `--no-repair` for a
full read. A changed signature or unexpected vault identity requires review.
Keep independent evidence and avoid replacing the original files.

### Check history while a drive is offline

Use `rlq vault list` for remembered drive labels and dates, or `rlq list MODEL`
for a disconnected vault you selected. The dates use UTC. The last full pass
and most recent confirmed damage are separate entries. A successful repair
preserves the damage report. A later interruption leaves a warning.
A quick check exits 6 if recorded damage has no matching later full pass.
Use `rlq check MODEL --no-repair` to inspect the files without writing.
Review `rlq check MODEL --dry-run` before approving a check that can repair
damage and update the local history. A recent date on a disconnected drive
describes the last recorded pass only. The JSON
`checks` array includes the vault, model and record IDs and damage counts.
Quick checks, previews and `--no-repair` never record new damage. Historical
entries cannot confirm that a separate backup is healthy.

### Preserve extra bytes before recovery

If a full check reports extra bytes, keep the originals. Preview a private
export outside the vault and Reliquary AI home. Choose a new folder under a
private directory you control.

```sh
rlq recovery export-tails MODEL --to /private/location/extra --dry-run
```

Review the affected files, sizes and SHA-256 values. Repeat the command
with `--yes` in place of `--dry-run` to save the extra bytes. The `tails.json`
file maps each numbered binary file to its original relative path and byte
offset. Keep this data private and do not execute it. The hashes check the
export against the preview. The model signature does not cover these bytes.

Keep the selected output folder’s parent in place throughout the export.
The writer stops if it detects a change to the parent, the vault or the
private permissions of an output file. Inspect any unfinished folder before
retrying. The export leaves the source untouched. Ordinary repair refuses to discard
extra bytes. Keep the original when recovering a separate copy.

If you decide to permanently remove the extra bytes, preview
`rlq recovery discard-tails MODEL_ID --dry-run`. Use the full model ID.
Compare the paths, byte counts and hashes to your export. This action can
shorten files only when all retained data verifies against the signed
record. Other damage needs separate recovery. Interactive approval
requires typing the displayed ID. Scripts require both `--yes` and
`--permanently`. An interruption may leave some files shortened.
Inspect again and review a fresh plan before retrying.

### Review other copies before removing a model

Use `rlq remove MODEL --dry-run` to review the copies remembered on this
computer. Permanent removal and trash previews include the same history.
For each matching copy, look for the last sighting, last full check, any
recorded damage or interruption and a same-volume warning. Missing local
identity evidence leaves the copy unconfirmed. A remembered entry may be
offline. These previews never inspect the other drives or count remembered
copies as independent protection.

Verify the backup separately with `rlq list MODEL --verify-backup VAULT_ID`.
If the displayed history changes after a preview, review a new plan before
proceeding.

## Refresh a backup

From the source vault, preview `rlq copy /path/to/backup --dry-run` to check every
sealed model, or add `--model ID` for a single model. Review the byte totals
and per-model decisions before replacing `--dry-run` with `--yes`. Each model
is committed separately. Keep the approving profile, source, destination and donor vaults in place. A change can stop publication or repair and leave partial work. If interrupted, repeat the preview and approve a new
plan. Completed copies are rechecked and their payloads are skipped.
A damaged source requiring rescue needs a separate check before a bulk copy.
The plan distinguishes a new copy from a verified destination, a local repair
and recovery of a missing local identity record. If the destination changed,
review a fresh preview. The copy command never mirrors deletions.

`rlq list` compares current file details with the last recorded full check.
A check older than 180 days is stale. When a remembered vault is disconnected,
the list shows its last inventory and marks it offline. Another folder on the
same volume does not protect against drive failure.

Copy previews and the space planner also check for shared storage across
volumes. On macOS it traces mounted snapshots, APFS volumes and ordinary
partitions back to their parent disks. For example, an exFAT partition
and an APFS volume can share a single external drive.
On Linux it follows block devices, partitions and stacked device mappings
in sysfs. A detected overlap excludes the destination from proposed
independent backups. You can still explicitly copy there. In JSON,
`shared_backing_detected: false` means no overlap was detected. Incomplete
device information, storage pools and virtual devices can hide shared
hardware. Use the separate `--verify-backup` check for current disk evidence.

### Local copy goals

Use `rlq settings set copies MODEL 3 --dry-run` to preview a goal of three
independent copies. Use a positive whole number or `default` to clear it.
Approve with `--yes`. The goal follows the content ID across local vaults.
`rlq settings get` shows the settings. `rlq undo` can reverse the latest
eligible change once. Goals never create copies or suppress risk warnings.

## Discover existing models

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

### Save a public HTTPS file

Use a public link with a non-sensitive path and filename. Previewing contacts the server. The following example uses a placeholder domain. Replace it with the publisher's direct binary URL and supply a trusted SHA-256 digest when available.

```sh
rlq --vault /path/to/vault save https://models.example/weights.bin --name sample --sha256 "$DIGEST" --dry-run
rlq --vault /path/to/vault save https://models.example/weights.bin --name sample --sha256 "$DIGEST" --yes
```

Omit the digest option when no independent checksum exists. In that case an intact seal confirms only the bytes originally received. This saves one file for preservation. It does not fetch companions. With an independent SHA-256, a strong ETag and byte-range support, repeat the save to reuse verified 8 MiB checkpoints. Other interrupted transfers restart from byte zero in separate staging. A direct-file plan allows up to one additional file size across all ranges and full-stream retries. Bytes already received count even if the connection broke during the first few kilobytes. The client rechecks access and the reviewed metadata before opening another full stream. It pauses if the remaining allowance cannot cover a complete file or after ten consecutive transient failures. Staged data may remain. Preview and approve each new location separately. Stop at a sign-in, permission or terms requirement and resolve it with the publisher.

A supplied SHA-256 allows one fresh download if the checksum differs. The plan
shows the extra allowance. A second mismatch leaves both attempts unpublished.

### Check an alternative for a missing public Hub file

Use only an independently authorised, public HTTPS location. The example
requires a full Hub commit, one exact Hub path, a matching filename and the
published SHA-256. Previewing contacts the Hub first. A private repository,
access challenge or ambiguous absence stops the request.

```sh
rlq save https://models.example/weights.bin --alternative-for OWNER/REPO --revision "$COMMIT" --include folder/weights.bin --sha256 "$DIGEST" --dry-run
```

Review the separate plan before approval. The Hub must still publish the
same digest and file size and report the pinned object missing. A successful
save creates a web archive. It never replaces a Hub selection. If access
requires permission, use the official repository page to resolve it.

## Private rehearsal artifacts

The rehearsal also produces a private host archive and a signed checksum
list. In its output directory, use an independently retained copy of the
test signers file for the following checks. A key supplied only alongside
an untrusted download cannot establish authenticity.

```sh
ssh-keygen -Y verify -f /trusted/test-signers -I fixture -n rlq-native -s native.sha256.sig < native.sha256
shasum -a 256 -c native.sha256
ssh-keygen -Y verify -f /trusted/test-signers -I fixture -n rlq-rehearsal -s artifacts.json.sig < artifacts.json
```

Stop on any failure. The last command authenticates the kit inventory.
The rehearsal verifies each kit file against that inventory before testing
the extracted utility. These test signatures are for local development only.

### After interruption

On the original machine, use `rlq list` with the same local records and
vault. The list can show unfinished archive or copy jobs even if the
interruption happened before a staging folder was created. Check the drive
first. On healthy storage preview the same source, selection and destination
and approve a fresh plan. The program checks completed files before reusing
them. If the final rename already happened it verifies the existing seal
and its location before finishing the local record. Changed prepared
archives, conflicting locations and changed trust evidence stop recovery.
A retry checks the recorded steps against the original job and verifies
the files before recording any missing steps. Conflicting journal entries
or a partial final line in the active month can block the retry. Preserve
the journal for diagnosis. Do not edit the log to force a retry.

Save, copy and retained repair cleanup check the journal before starting
work that may need replay. The limit is 1,024 directory entries and 64 MiB
of monthly data, including room for pending records. Recovery checks all
months again after reading them. Replacing a month with an identical file
during replay stops the retry.

On a connected vault, the dashboard and `rlq list` check monthly journal
files without changing them. The JSON `journal` report counts files with
an incomplete last line (`torn`) or a malformed record or month (`invalid`).
A scan that encounters unsafe or changing files, more than 1,024 monthly
files or more than 64 MiB of journal data reports `incomplete`. Counts can
then be partial. These checks cover record structure. The model list still
comes from vault records and a journal entry never authorises recovery.

On experimental Windows builds, use `rlq --vault E:\Vault list` with your
absolute vault path. A missing journal or a scan over 64 MiB produces an
incomplete report. If the reader cannot establish a stable inventory, it
refuses the listing. This includes journals with more than 1,024 entries.
The reader leaves damaged lines in place and shows only counts.

An “Unfinished download” warning identifies the latest approved attempt for
a selection on this machine. Use `rlq list --offline` to review it without
network access. Preview the original selection again before approving a
retry. A warning alone cannot authorise a transfer or prove any byte is
reusable. It clears after the matching selection is sealed. Pack entries
are tracked separately. Local hints store no source URL or credential.

An “Unverified staging folder” warning means this machine has no matching
save or copy record for a job folder. This can happen on another machine,
after an early interruption, when a retry needed a fresh folder or when a
different folder now has the same name. Listing checks the folder identity
against local records without opening its contents. This warning cannot
identify the model or establish whether any data is reusable.
Keep the folder untouched and check the original machine's records.
Keep the approving profile, original source folder and selected vault in place through copying and sealing. If a change stops the operation, inspect the vault before approving a new attempt.

Incomplete temporary data can still occupy space. Never move it into
`models` manually.

Keep your original profile and vault connected during repair and permanent tail removal. A change can stop the operation after some writes. Review the remaining damage and any extra bytes before approving another attempt.

A check interrupted after writing progress leaves a private scan record.
Repeat the check. Without an immutable snapshot it rereads the full model.
Until an approved check finishes, a quick check reports the interruption
and exits with code 6 even when the file details still match. The previous
full-check date is historical. Quick checks and read-only checks leave this
warning in place.

### Manage a library

In the [macOS gallery](desktop/README.md) choose **Drives → Manage**. Open a vault to rename it, change its default status or manage model trash. **Forget vault** disconnects the folder and preserves files. **Move to Trash** moves the entire folder on the same drive. Neither frees space. Clear the default first. Keep the original profile and drive for recovery.

| Action | CLI |
| --- | --- |
| Find vault IDs, paths and Trash status | `rlq vault list` |
| Set a local name | `rlq vault rename ID "Travel"` or `rlq rename MODEL_ID "Research"` |
| Remove a local name | Repeat the rename with `""` |
| Clear the default | `rlq --vault PATH settings set default-vault none` |
| Disconnect without moving files | `rlq vault forget ID` |
| Trash or restore a vault | `rlq vault trash ID` or `rlq vault restore ID` |
| Review permanent vault removal | `rlq vault purge ID --dry-run` |
| Trash or restore one model | `rlq remove MODEL_ID` or `rlq trash restore --model MODEL_ID` |
| Manage collections | `rlq library list`, `rlq library create NAME`, `rlq library rename NAME NEW`, `rlq library delete NAME` |
| Toggle favorite or membership | `rlq library favorite MODEL_ID` or `rlq library membership NAME MODEL_ID` |
| Save, change or remove a repository bookmark | `rlq save --later OWNER/MODEL`, `rlq library wish OWNER/MODEL NEW/MODEL`, `rlq library wish OWNER/MODEL` |

With multiple vaults, use `--vault PATH` for model and collection commands. Local model names follow content across copies. Signed names, IDs and paths stay unchanged. Use IDs for unambiguous CLI selection. Deleting a collection leaves its models in place.

**Permanent vault deletion** is available only after moving a vault to Trash. Review the entire file list, including recovery data and any other files. Check a separate backup first. Remove `--dry-run` and type the full vault ID when prompted. Scripts require `--yes --permanently --confirm-id ID`. An interrupted purge can require a fresh review of the remaining files. Restore never overwrites another folder. A changed folder, unsafe file, pending operation or changed drive identity may block deletion. Trash is local to this application, separate from the operating system’s trash.

### Permanent deletion

Use ordinary `remove MODEL` to retain the ability to undo. To preview
permanent removal use `remove MODEL --now --dry-run`. Preview an exact trash
entry with `trash empty --model ID --dry-run`. Omitting the model selects all
catalogued trash on the selected vault. Review each ID, size and last check.
A historical copy may be stale or offline. Keep the approving profile and vault in place during removal, undo and cleanup. If either changes, inspect the current location of each model before approving a new plan.

Interactive deletion requires typing the displayed model ID for one item
or the vault ID for a batch. In a script both `--yes` and `--permanently`
are required, including when applying an approved plan. Only intact,
authenticated entries with private, unlinked contents are eligible.
Permanent deletion cannot be undone. It makes no guarantee of secure
erasure or space reclaimed. A device failure can leave an incomplete batch
or residual files in private staging. Stop and inspect the drive before
attempting further changes. Use `rlq list` to check for a staging warning.
A staged item may still occupy space. The catalogue checks the move against
the approval receipt and archive identity. It never resumes deletion while
reading the catalogue. Preview the remaining trash again and approve the new
selection separately. Leave staged files alone if any evidence conflicts.

Resolve interrupted moves and permanent deletions before forgetting a vault.
For new removals, `trash list` includes local interrupted deletion hints by
vault and model ID. A hint can survive a completed unlink. On the original
host, select that vault and run `trash finish --model ID --dry-run`. Review
the remaining selection and approve permanent deletion again to finish just
that staged item. If the staging folder is already absent, the preview names
`RELIQUARY_HOME/drives.json` and clears only the local recovery record on
approval. A replacement appearing before application invalidates that plan.
This requires the original private signing identity, signed
ticket and approval receipt. Missing files are allowed after the catalogue
update. Extra files, changed contents, substituted directories and unsigned
older staging are refused. There is no automatic cleanup on restart.

### Optional MCP inspection permissions

With `--allow-inventory`, the person starting a look session can also supply
these options. Each exposes additional data to the client.

- `--allow-log` exposes up to 50 recent action types in the selected vault.
- `--copy-to /absolute/backup` permits a copy preview for that registered
  destination. It discloses the mode, byte estimates and backup risk.
- `--add-from /absolute/folder` reads the local folder at startup and permits
  a preview of that exact snapshot. It discloses file count and byte estimates.

The client cannot change those paths. A changed source requires a new
session. With inventory permission, `plan_shrink` accepts a confirmed
`model_id` to inspect weight eligibility without detecting local hardware.
Supply `on` (for example `"4GB"`) and optionally `context` (for example
`512`) to estimate the weight limit and repair costs on a hypothetical
machine using the selected vault’s storage budget. A zero limit means no
positive size fits. A missing target means no budget was calculated.
The preview ID cannot authorise conversion.
None of these flags grants access to apply, execute or contact a network.

### Review signed helper evaluations

On Unix, obtain the current history digest and the observer's public key through an independent trusted channel. Use a dedicated observer key. The CLI rejects known vault signers in that role. Prepare the [private evaluation folder](evals/ask/README.md#signed-history-review). Replace the path, key and digest in this example.

```sh
rlq --offline ask "Review helper candidates" --dry-run \
  --evaluation-from /absolute/private/evidence \
  --verify-key ed25519:PUBLIC_KEY --evaluation-sha256 SHA256
```

This preview checks both candidate histories and ranks passing candidates by installed size. It shows the last three run scores, any change of evaluation environment and up to three failed cases per run. Use `--json` for the full list of failed case IDs and reasons. A high score cannot override an unsafe action or a violation of the step limit. To compare a signed native runtime with the winning history, add `--runtime-key ed25519:RUNTIME_PUBLIC_KEY --engine-version v1.2.3` using the independent runtime signer and the exact installed release. A manifest match covers the inventory only. The evaluated hardware, settings, loader and isolation still need verification.

The ordinary `rlq --offline ask "Review helper candidates" --dry-run` preview works without histories. For each missing pinned entry, the network-enabled build suggests a separate Hugging Face metadata preview with an exact revision and GGUF filename. Running that command online sends the repository and revision to Hugging Face. Compare its selected weight hash and size against the candidate in `--json` output. Review companions, licence and peak space before approving any download. The local minimum includes the weight, transfer workspace, a retry, metadata allowance and the 2 GiB reserve. Companions and the runtime can require more space.

An intact archive can contain matching bytes without designating that GGUF as its primary chat entry. Before returning either result, the preview rechecks the vault generation, local profile, model pins and file observations for the supporting archives. If an observed change invalidates the scan, request a new preview. The stricter check also verifies the repository, revision, entry path, publisher digest and chat metadata against the signed record. The preview never selects a running helper or sends the question. A ranking does not prove that a model is available, safe to run or verified on this computer.

### Preview a model comparison

Create a local task file using the [YAML example](docs/EXTENSIONS.md#47-compare).
Replace the sample model names with two distinct saved models.

```sh
rlq --offline compare tasks.yaml --model first --model second --repeat 2 --blind --dry-run
```

The preview counts eligible models and shows the planned responses and
maximum total output tokens for the requested set. Two tasks, two models
and two repeats would require eight responses. The preview reads local
files and sends no prompts. CLI execution remains unavailable pending a
qualified runtime. The host interface requires separate approval for a
comparison, optional local AI judging and saving a report.

### Review an external helper

Use a sample question for a preview. A shell can retain command arguments.

```sh
rlq --offline ask "What is a GGUF file?" --with claude --dry-run
rlq --offline ask "Which models fit?" --with codex --allow-inventory --dry-run
```

The preview shows the client version used in isolated tests and the inspections the helper could request. By default the inspection list is empty. Adding `--allow-inventory` includes access to identifiers, sizes and planning results. Adding `--allow-log` also includes recent action names. No prompt is printed, no client starts and nothing is sent. The version shown does not identify your installation. The CLI refuses remote delivery while the actual recipient and transport are unverified. Neither `--yes` nor an MCP registration grants disclosure permission.

### Ask a local provider

Use an already loaded model and a service you trust. Check the exact model identifier and port in your local service. Run a preview first.

```sh
rlq ask "Which saved models fit?" --with ollama --local-model demo:latest --disclose-to 127.0.0.1:11434 --allow-inventory --dry-run
rlq ask "What is a GGUF file?" --with lmstudio --local-model owner/demo --disclose-to 127.0.0.1:1234 --dry-run
```

Replace the example identifiers. Removing `--dry-run` sends the request to the selected local port. The provider can log or forward it. Disable cloud features and verify the listener first. Reliquary AI checks the [Ollama running models](https://docs.ollama.com/api/ps) or [LM Studio loaded instances](https://lmstudio.ai/docs/developer/rest/list) before each prompt and after each response. Remote-service fields anywhere in the provider inventory or reply, conflicting model names and malformed provider envelopes stop the dialogue. The check applies to structured fields, leaving ordinary answer text alone. A change in the selected model, vault generation, private profile or approved inspection location also stops the dialogue. Start a new request after resolving the change. The model checks rely on the provider's own report. No credential, proxy, redirect or automatic fallback is used. Offline mode refuses this connection.

Only add `--allow-inventory` to share read-only details of the selected vault, including identifiers, sizes, fit estimates and change previews. Previews can read an entire model. Replies are untrusted text. No model reply can approve a change. Installed provider qualification remains pending.

With inventory access, add `--allow-log` for recent action names, `--add-from /absolute/folder` for a folder preview, or `--copy-to /absolute/backup` for a registered backup vault. Review the permitted inspections with `--dry-run`. Folder and backup paths stay in the host. Counts, sizes, warnings and identifiers can reach the provider. The host lists completed inspections separately from generated text and stops after six steps. If no final reply arrives, the summary counts inspections, rejected replies, previews requiring approval and blocked previews. Counts include repeated inspections. The suggested commands come from a fixed list of read-only CLI operations. Review any proposed changes separately.

To share progress for one job, add `--allow-inventory --allow-job PLAN_ID`. The host checks the signed request and claim against the selected vault. The provider can request the current state, phase and byte counts. It cannot select another job, receive the job or approval ID from this inspection, or cancel the job.

To estimate a previously requested public archive without contacting its source, add `--allow-inventory --cached-save PLAN_ID`. Select a signed, pinned archive request from the same vault. This shares the repository name, revision, age and cost information with the selected provider. It grants no download permission. Refresh the metadata and review a new plan before saving. Cached estimates cannot establish current availability, disk space or access.
