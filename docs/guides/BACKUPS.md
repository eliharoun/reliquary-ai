# Check files, back up and resume interrupted work

[Reliquary AI](../../README.md) · [CLI setup](CLI.md)

A successful file check tells you that this copy matches its signed record. It takes a second physical drive to protect against losing the first one. If a drive seems to be failing, stop writing to it and read the [recovery guide](RECOVERY.md).

- [Check a saved model](#check-a-saved-model)
- [Quick inspection](#quick-inspection)
- [Check history while a drive is offline](#check-history-while-a-drive-is-offline)
- [Make a second copy](#make-a-second-copy)
- [Verify both copies](#verify-both-copies)
- [Refresh a backup](#refresh-a-backup)
- [Local copy goals](#local-copy-goals)
- [Resume a partial copy](#resume-a-partial-copy)
- [After interruption](#after-interruption)

## Check a saved model

In **My models**, select a model and choose **Check files**. In the CLI, choose your source vault, find the model ID and replace `MODEL` below.

```sh
rlq --offline list
rlq --offline check MODEL --no-repair
```

A complete check reads the archive and recovery data. Exit 6 means damage was detected. Keep the original and [review recovery options](RECOVERY.md) before approving any repair.

## Quick inspection

Use `rlq check sample --quick` to compare file details with the last full check.
A missing baseline is reported as unknown. This read-only shortcut cannot
verify payload bytes or refresh the full-check date. Use `--no-repair` for a
full read. A changed signature or unexpected vault identity requires review.
Keep independent evidence and avoid replacing the original files.

## Check history while a drive is offline

In the Mac app, open **Drives → Manage → View history** for a registered
vault, even when it is disconnected. **Saved model checks** shows the
archived model names, sizes and IDs. Compare the last full pass with the
last recorded damage. An incomplete scan leaves the files unconfirmed.
Choose **Vault activity** for recorded operations and their IDs, newest
first. You can match an ID to a terminal receipt.

Both views read this computer’s profile. They do not verify files, count
backups or contact a model source. Reconnect the drive and run a check
before relying on a copy.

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

## Make a second copy

Create the backup vault in its own folder on a second physical drive. Keep it outside every other vault, sealed model, recovery export and profile. Even a new folder under another vault’s `models` directory can interfere with verification. If a destination is refused, choose a separate location and keep the originals intact.

In the gallery, choose **Make a backup**, select the vault on your second drive and review the plan. After copying, choose **Check both copies**. For CLI commands to create the destination and copy one model, see [Verify and back up](../MODEL-DOWNLOADS.md#verify-and-back-up).

To copy every saved model, open your source vault and go to **Drives → Manage → Back up all models**. Choose a different vault. Review each proposed action and the space required. Filters do not limit the list. Trash and local preferences stay behind. If the plan includes repairs, keep an untouched copy before approving. An interruption can leave some models copied. Review a fresh plan to continue.

## Verify both copies

For one model, open it and choose **Check backups**. For the entire source vault, choose **Drives → Manage → Check all backups**. Select up to eight connected backup vaults and review the drives before starting. Checking from a copy receipt checks just the destination you used.

Compare **Independent copies** with your **Copy goal**. For example, if three vaults verify but two share a disk, you have at most two independent copies. Check each destination below the counts for missing files, damage or uncertain disk separation. Only the selected vaults and source contribute to this report.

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

## Local copy goals

Use `rlq settings set copies MODEL 3 --dry-run` to preview a goal of three
independent copies. Use a positive whole number or `default` to clear it.
Approve with `--yes`. The goal follows the content ID across local vaults.
`rlq settings get` shows the settings. `rlq undo` can reverse the latest
eligible change once. Goals never create copies or suppress risk warnings.

## Resume a partial copy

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

In the macOS gallery, open the affected vault and select **Unfinished operations**. For an unverified folder, choose **Check for leftover repair files**. The app checks the signed record before offering deletion. If it cannot confirm the folder, keep it in place. After verifying the saved model, review the file names, sizes and SHA-256 values. Enter the full job ID to permanently remove the listed leftovers. If the list is empty, the review covers only the remaining folder or cleanup record.

In the terminal, use `rlq list` to find the retained staging ID. After checking the saved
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

If the drive disconnects while the app is setting aside partial repair
files, reconnect the same drive and keep the original profile. The app
checks both folders before rebuilding recovery data. Cleanup targets only
the earlier files listed in the review. It leaves newly generated recovery
data in place.

## After interruption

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

Windows `list` also checks the staging area. If it contains anything, you’ll
see separate counts for files and folders directly inside it. Reliquary AI
keeps their names private and skips the contents of those folders. A missing
staging area triggers a warning. An empty one needs no action. The reader
refuses the listing if it detects a substituted entry, an unsafe link or
more than 1,024 entries in staging.

These counts can include work in progress. Leave the files in place and
review the job on the machine that started it. Windows cannot resume or
clean up the job yet.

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
