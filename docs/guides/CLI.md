# Using the command line

[Reliquary AI](../../README.md) · [Download a model](../MODEL-DOWNLOADS.md)

Use the same vaults and private profile as the macOS gallery. For a short first run with no model download, follow the [offline example](../../README.md#try-the-cli-on-macos-or-linux).

- [Run the examples](#run-the-examples)
- [Preview a vault on Windows](#preview-a-vault-on-windows)
- [Review and approve changes](#review-and-approve-changes)
- [Find your profile](#find-your-profile)
- [Choose a vault](#choose-a-vault)
- [Set the default vault](#set-the-default-vault)
- [Paths, permissions and filesystems](#paths-permissions-and-filesystems)
- [Use the terminal menu](#use-the-terminal-menu)
- [Gateway and chat settings](#gateway-and-chat-settings)
- [Delete saved chats](#delete-saved-chats)
- [Troubleshooting](#troubleshooting)

## Run the examples

Build the CLI from the repository root. Wherever a guide says `rlq`, use `./target/debug/rlq` from that folder.

```sh
cargo build --locked -p rlq-cli --bin rlq
./target/debug/rlq --help
./target/debug/rlq vault list
```

If you followed the [quick start](../../README.md#try-the-cli-on-macos-or-linux), `"$RLQ"` still works in that terminal. For the separate recovery utility, see [recovery](RECOVERY.md).

Replace uppercase placeholders like `MODEL` and `ID` with the identifiers from `rlq list` or `rlq vault list`. Replace example paths with absolute paths to folders you control. To use a particular vault for the rest of this shell session, run the following with its actual path.

```sh
export RELIQUARY_VAULT="/absolute/path/to/your/vault"
rlq list
```

For one command, use `rlq --vault "/absolute/path/to/your/vault" list`. Run `unset RELIQUARY_VAULT` to clear your shell selection. The gallery has its own drive picker.

## Preview a vault on Windows

Windows support is experimental and read-only. From PowerShell, use a trusted
copy of the CLI and replace the example path with your vault folder.

```powershell
.\rlq.exe open --vault "E:\My Vault" --dry-run
```

The preview estimates memory from model headers. It does not verify the
model files or start chat. For a vault at the root of a drive, use
`--vault E:\`. For a folder, leave off the trailing backslash.

If two copies have the same name, use the **Model ID** shown under the
copy you want. Replace `MODEL_ID` to check that copy without repairing it.

```powershell
.\rlq.exe check MODEL_ID --no-repair --vault "E:\My Vault"
```

A match against the vault’s own records returns exit code 4 because
the identity remains unconfirmed. Damaged files return code 6. Check
the identity against independent evidence before relying on this copy.

To see which runtime folders are on the drive, run the following offline check.

```powershell
.\rlq.exe --vault "E:\My Vault" engines list
```

The list shows version and target folder names. A folder can be empty or
incomplete. To check the files, get the runtime inventory signer's public
key from an independent, trusted source. Replace the entire example key
below. A key copied from the drive cannot establish who supplied the files.

```powershell
.\rlq.exe --vault "E:\My Vault" engines list --verify-key "ed25519:..."
```

This checks the signed inventories, target files and any included source
archive offline. It also compares the libraries each program declares with
the signed files and recognised system libraries. If a reference cannot be
resolved, keep the package offline and obtain a complete copy from the
publisher. A match cannot tell you which libraries the system will load.
No runtime files are executed and no update check is made.

Read the recovery result separately for the source archive and each target.
**Recovery data is absent** means the signed files matched, but this copy
has no repair files for that set. Keep another verified copy. When recovery
files are present, the check regenerates the expected values from the signed
files in memory and checks both indexes, the checksums and the recovery
blocks. Incomplete or damaged recovery files stop the check. Nothing is
written to the drive.

In a bundle you have independently verified, **Start on Windows.cmd**
runs the same inspection without `--dry-run`. It reports that chat is
unavailable and exits with code 6. Run the preview in PowerShell to keep
the report visible.

## Review and approve changes

Use a model ID from `rlq list` for an exact selection. If a name matches several models, the command exits 4 with `MODEL_AMBIGUOUS`. The JSON error includes sorted `model_ids` and a read-only command for each match. A canonical model ID always means that identity, even if another model uses the same text as a display name.

The full CLI build provides two interchangeable commands. Use `reliquary` if `rlq` is taken, or invoke the binary by its full path. Avoid replacing an existing command. With no arguments a terminal offers a menu. For a script use `--json`. A change without approval exits 4 and includes its plan. A preview with `--dry-run` exits 0. For exact replay save the JSON preview in private storage. Repeat the command without `--dry-run` and place `--apply-plan /path/to/plan --yes` before the subcommand. Plans expire after 30 minutes. Treat plans as private because they contain local paths.

Some advanced examples use `--yes` for scripts. This approves a change. For interactive use, preview with `--dry-run`, then omit both flags and review the live prompt. A preview of a remote source can contact the host. Use `--offline` before the command to block remote requests.

## Find your profile

Your vault holds the copies. Your **profile** stores local information such as your signing key and the list of vaults you’ve registered. The gallery and CLI use the same default location.

| System | Default profile |
| --- | --- |
| macOS | `~/Library/Application Support/reliquary-ai` |
| Linux | `~/.config/reliquary-ai` or `$XDG_CONFIG_HOME/reliquary-ai` if configured |

For a separate test profile, set `RELIQUARY_HOME` to a private, absolute path outside the vault before opening either interface. Keep using the same profile to resume work. Changing the variable points to a different profile and does not migrate your keys. Protect `identity.key` and never include it in a support request.

## Choose a vault

Use `rlq vault list` to see remembered locations without selecting a vault.
On Unix, `--vault` takes precedence over `RELIQUARY_VAULT`. With neither set,
the CLI first checks for a registered vault containing the executable,
then a configured default, then a single connected registration. It checks
the original ID, key and descriptor. When several match, choose by ID, label and free space in a terminal. Scripts
receive the candidate IDs and can use an explicit path. A disconnected vault can still have a
historical inventory. Use physical paths without links for saved plans or
pass the JSON on standard input with `--apply-plan -`.

## Set the default vault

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

## Paths, permissions and filesystems

Set the example paths to physical absolute paths without links. Keep local records, input and vault separate. The parent of each new folder must exist. macOS tests used APFS. At least 2 GiB of free space must remain after the operation.

Vault creation checks the filesystem and read-only mount flag before creating the vault directory. Keep the vault root, models, recovery, control, state, staging, trash and journal folders private to their owner. The writer checks these folders before creating or replacing the lock record. It also requires owner-only read and write permissions on the lock and current journal file. Save, import, backup, removal and repair previews check storage permissions without acquiring a lock. Existing lock and current journal files must be private to their owner. A preview cannot reserve the drive or guarantee it will remain writable. Apply repeats the checks. Use `check --no-repair` for read-only inspection even when a write preview is refused.

FAT32 cannot store a single file of 4 GiB or more. Even smaller shards
can require a recovery file that exceeds this limit. On macOS and Linux
the planner checks FAT volumes through the open destination directory.
Reliquary AI refuses FAT writes. Reformatting erases data.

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

## Use the terminal menu

On a first terminal visit, review estimated space and enter the full path to a new folder or an existing vault. Leave it blank to cancel. The space list includes the system root and up to twelve recognised volume paths under /Volumes on macOS or /media, /run/media and /mnt on Linux. It can miss mounts and include internal or read-only volumes. The menu suggests at most one writable USB volume above the 2 GiB reserve. It prefers the eligible volume with the most estimated free space. On macOS it looks for single-store APFS with ownership enabled. On Linux it checks for a direct USB device using an ext filesystem or XFS. USB attachment alone cannot prove that a disk is external or independent. Confirm the drive yourself. Creation has its own preview. Choose “Finish for now” to leave the vault empty, or start a separate save. No drive contents are scanned to build the space list.

In the source vault, choose **Check backups without repairs** and enter the model name or ID. Select one backup by label and ID, or choose **Choose several backups by number** and enter up to eight different numbers separated by commas. Leave the number list blank to cancel. Read each result and the storage warning separately. Two intact copies on one disk can both be lost if that disk fails.

For **Recover onto a spare drive**, prepare an empty vault on healthy storage first with `rlq vault create "/path/to/spare"`. Start from the damaged vault, enter the model name or ID, then enter the full paths to the backup vault and the spare vault in that order. Check the source ID and both paths before answering yes. Blank answers cancel. The menu declines to replace an existing copy. Check the recovered model from the spare vault before relying on it.

The terminal menu offers Chat readiness (`rlq open --dry-run`) and Ask. Chat shows memory requirements until a verified runtime is available. Ask can review stored helper candidates or use an already loaded Ollama or LM Studio model. Choose question only or grant inspection for this request. Review the listed tools and type the exact loopback address and port to send. Press Enter to cancel. A local service can retain or forward requests. Offline mode allows previews only.

## Gateway and chat settings

In the macOS gallery, open a registered vault and go to **Drives → Chat & gateway**. These preferences apply to all vaults in this local profile. The gallery and CLI share the same settings.

- To allow future chat saves, choose **Turn on chat history**, read the plain-text storage warning, check the consent box and select **Save setting**. Turning history off leaves existing chats intact. Use **Drives → Saved chats** to review a separate deletion.
- To change the local gateway port, enter a number from 1 to 65535 and choose **Review port change**. Check both values before saving. To remove your override, choose **Use default port (8642)**.
- To free memory sooner, enter a shorter **Gateway idle timeout** and choose **Review timeout change**. A longer timeout can reduce reloads when switching models.
- If someone changes a setting in the CLI while you review it, reopen **Chat & gateway** and check the updated values before trying again.

Run `rlq settings get` to check the current values in the terminal.

The local gateway defaults to 127.0.0.1 on port 8642. Set `port = 9123` in
the private `config.toml` or preview `rlq settings set port 9123 --dry-run` with a
registered vault selected. Review the change before applying with `--yes`.
Use `settings set port default` to clear the override. A command's explicit
`serve --port` wins over the saved value. The setting affects routing previews.
It never starts a server, changes the bind address or selects a remote service.

The scheduled client gateway normally unloads an idle model after 10 minutes.
The timer starts after the last active reply ends. Memory pressure can unload an
idle model sooner. This preference applies to future gateway sessions and leaves
independently running Ollama and LM Studio services alone.

Choose a whole number from 1 to 1440 minutes. For example, preview five minutes
and then confirm the change with a registered vault selected.

```sh
rlq settings set idle-minutes 5 --dry-run
rlq settings set idle-minutes 5 --yes
```

Use `rlq settings set idle-minutes default --yes` to restore the ten-minute default.

Chat history defaults to off. Preview a change with `rlq settings set history on --dry-run`. Use `off` to disable it or `default` to remove the override. `rlq run MODEL --no-history --dry-run` shows the one-session override without changing settings. This preference covers Reliquary AI on this computer. Other providers may keep their own records. Changing this preference does not erase saved chats or start a model.

Terminal chat saves only when history was enabled at session start and you explicitly approve `/save`. Each save includes completed prompts and visible answers in a private plain-text JSON file under `RELIQUARY_HOME/chat-history`. On Apple silicon, you can [chat with a matching model already loaded in Ollama](INTEGRATIONS.md#chat-with-an-already-loaded-ollama-import). Running directly from the vault requires a verified runtime.

## Delete saved chats

On Mac, choose **Review saved chats** and then **Show in Finder** beside a completed save. Confirm to select the file without opening it. Finder previews may display messages, so check who can see your screen first. Interrupted saves can be deleted but cannot be shown this way.

Run `rlq clear-history --dry-run` to list chats across all vaults in this local profile, even with no drive connected. The preview shows each ID, file size and whether the save completed or was interrupted. It never prints the conversation.

To delete **one chat**, replace `CHAT_ID` with its exact ID from the preview. Check the selected file, then type the displayed ID when prompted. Press Enter to cancel.

```sh
rlq clear-history --chat CHAT_ID --dry-run
rlq clear-history --chat CHAT_ID
```

**Omitting `--chat` selects every saved chat and interrupted save.** To clear them all, review `rlq clear-history --dry-run` and then run `rlq clear-history`. Type the confirmation ID shown for the whole selection. Scripts require both `--yes` and `--permanently`. Keep `--chat CHAT_ID` in the script when deleting just one file.

Deletion is permanent and cannot guarantee secure erasure. If interrupted, preview again before retrying. History preferences, signing keys, caches, comparison reports and the operations log stay in place. Copies held by other providers are unaffected.

## Troubleshooting

| What you see | What to try |
| --- | --- |
| `cargo` or `swiftc` is missing | Install the [build tools](../../README.md#get-started), reopen the terminal and return to the repository root. The gallery needs macOS and Swift. |
| `rlq` is missing or `$RLQ` is empty | Rebuild if necessary and use `./target/debug/rlq` from the repository root. Shell variables last only for the current session. |
| An empty list or a missing vault | Reconnect the original drive, refresh **Drives**, and confirm you’re using the [same profile](#find-your-profile). Check `rlq vault list` before creating another vault. |
| A folder or permission error | Choose an existing, writable parent and a new folder name. Use a physical path with no symbolic links. Check [filesystem support](#paths-permissions-and-filesystems). Avoid running as root or loosening permissions. |
| Too little space | Check peak space in the preview, including temporary data and the extra 2 GiB. Try one smaller file set or a larger drive. Trash still uses space. |
| Online search is unavailable | Check whether you started with `--offline` or `RELIQUARY_OFFLINE=1`. To go online intentionally, run `unset RELIQUARY_OFFLINE` and relaunch from that shell. |
| `PLAN_CHANGED` or `CHECK_INCOMPLETE` | Keep the originals and any partial files. Reconnect the same drive, check permissions, refresh, and review a fresh plan. Stop if the location, files, or identity differ unexpectedly. |
| A download or copy stopped | Reuse the same source, profile, and vault. Follow the instructions for [downloads](SOURCES.md#retry-a-download) or [local copies](BACKUPS.md#resume-a-partial-copy). |
| A file check reports damage | Preserve the affected copy and follow the [recovery guide](RECOVERY.md). |
