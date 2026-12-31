# Prepare for damage and recover files

[Reliquary AI](../../README.md) · [CLI setup](CLI.md)

**If a drive is failing, stop writing to it.** Keep the originals, any other copies and your private profile. Use healthy storage for the recovered files. A full check reads all files in the selected archive.

- **Before anything goes wrong**, keep a [verified backup](BACKUPS.md) and export the signed records to separate storage. Those records identify the files. They cannot replace missing weights.
- **If a check finds damage**, open **Check and repair** in the gallery to inspect the report. In the CLI, use `rlq check MODEL --no-repair` to inspect and `rlq check MODEL --dry-run` to review possible repairs. If there is no safe repair, preserve the damaged copy and try a verified donor or backup.
- **If the original computer is gone**, use separately retained evidence with [the Mac app or the recovery utility](#recover-to-a-separate-folder). Never rely on a key supplied only by the damaged drive.

**In this guide**

- [Prepare for recovery](#prepare-for-recovery)
- [Check every model on a drive](#check-every-model-on-a-drive)
- [Inspect a model before deciding whether to trust it](#inspect-a-model-before-deciding-whether-to-trust-it)
- [Confirm one model in a fresh profile](#confirm-one-model-in-a-fresh-profile)
- [Preserve extra bytes before recovery](#preserve-extra-bytes-before-recovery)
- [Combine damaged copies into a healthy vault](#combine-damaged-copies-into-a-healthy-vault)
- [Build the recovery utility](#build-the-recovery-utility)
- [Recover to a separate folder](#recover-to-a-separate-folder)
- [Store a signed offline recovery kit](#store-a-signed-offline-recovery-kit)
- [Remove a recovery kit](#remove-a-recovery-kit)

## Prepare for recovery

Export recovery evidence for each model while its files still pass a full check. This includes the signed record, recovery instructions and, with `--with-index`, a copy of the repair index. The export can identify the archive even if you lose your computer. You still need a separate copy of the weights.

For recovery records and extra bytes, pick a private folder outside all vaults, sealed models, previous exports and your Reliquary AI profile. A disconnected vault’s remembered location is still protected. If the app refuses a destination, choose a different folder and review a new preview. Leave existing records in place.

**On macOS**, open a confirmed model in **My models** and choose **Export recovery records**. Choose a private folder on another physical drive. Review the new destination, storage warning and file list before approving. Keep the SHA-256 from the receipt somewhere separate.

To verify, open **Drives → Verify recovery records**. Paste the SHA-256 you kept and select the new folder containing `identity.json`. If you leave the field empty, you can check the signature but cannot compare against your saved reference. Verification does not establish local trust or require the original drive.

**In the CLI**, use the same registered vault and private profile you used to save the model.

1. Choose a new destination folder under a private directory on a **different physical drive**. Confirm the drives are separate even if the preview shows no warning.
2. Replace `sample` with a model ID from `rlq list` and replace the example path. Run each command separately. Review the first preview before approving the export. Add `--json` before `recovery` for individual file sizes and SHA-256 hashes.
3. Keep both folders connected until the export finishes. Verify the resulting folder and compare the reported model and vault IDs with the originals.

```sh
rlq recovery export sample --to /other/private/evidence --with-index --dry-run
rlq recovery export sample --to /other/private/evidence --with-index
rlq recovery verify /other/private/evidence
```

Keep the **SHA-256 of identity.json** separately from both the vault and the evidence folder. You can use it to [confirm the model on a new computer](#confirm-one-model-in-a-fresh-profile). Keep a trusted copy of the [recovery utility](#build-the-recovery-utility) too. A signature or inventory stored only on the same drive cannot tell you who supplied it.

The estimate rounds file sizes up to whole allocation units. Use a fresh preview for older plans. If an export stops early, it may leave a folder named after the operation ID. Verify any final folder separately before relying on it.

## Check every model on a drive

In the Mac gallery, select the drive, open **Check and repair** and choose **Check all models**. Review the drive and copy count, then choose **Start check**. This includes copies hidden by filters. Keep the drive connected while Reliquary reads the model files, records and recovery data. Large collections can take hours.

In the CLI, replace the example path with your vault folder and leave out the model name.

```sh
rlq --offline --vault "/Volumes/Travel/My Vault" check --no-repair
```

Each saved copy has its own result and model ID, even when two copies have identical content. The check leaves trash, files, trust settings and saved check history alone.

- **Exit 0** means all copies passed with confirmed identities.
- **Exit 3** means there were no live models to check in an empty vault.
- **Exit 4** means the files matched but at least one identity still needs [independent confirmation](#inspect-a-model-before-deciding-whether-to-trust-it). Windows read-only checks cannot confirm identities.
- **Exit 6** means you should read the diagnostic before proceeding. For a damaged copy, open that result and choose **Check files**, or run `rlq check MODEL --no-repair` with its ID and the same vault. Preserve the originals before considering repairs.

If the drive changes or a read fails, wait until the drive is stable and repeat the check. An incomplete scan cannot tell you which other copies are healthy.

## Inspect a model before deciding whether to trust it

Run `rlq --vault /path/to/vault check MODEL_ID --no-repair` even if this
computer has never seen the vault. The command reads the payload and repair
data without saving trust or changing the archive. If all bytes match but
the signer is unconfirmed, it shows the key fingerprint and record digest
and exits 4. In JSON, `error.inspection.integrity_matches` is true and
`intact` is false. Compare the identifiers with independent evidence.
A matching signature by itself cannot identify who supplied the vault.

Damage or a conflict between signed record replicas exits 6. Keep the
originals for recovery. Registering the drive alone does not authorize repair.

## Confirm one model in a fresh profile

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

### In the Mac app

1. Choose **Open an existing vault** and register the original vault. Registration alone leaves the models unconfirmed.
2. On the registration receipt, choose **Verify recovery records**. You can also start from **Drives → Verify recovery records**. Enter the SHA-256 you kept separately when you exported the records and choose the folder containing `identity.json`.
3. Choose **Find matching model**. This option appears only when the reference matches and the registered vault is connected. It selects the exact model on that vault even if you have duplicate copies.
4. If the model is unconfirmed, the **Confirm model identity** form opens with the SHA-256 you entered. Select **Choose recovery folder** and pick the same folder again. Keep the drive connected while the app checks the model and signed evidence.
5. Compare the vault and model IDs, signer fingerprint and record digest with your saved records. If anything differs, cancel. Otherwise type the model ID exactly and choose **Confirm model identity**.

You can also open the intact model directly in **My models → Confirm model identity**. Enter your separately saved SHA-256, select the recovery folder and follow the same review.

After confirmation, choose [**Check offline chat readiness**](RUNTIMES.md#check-the-runtime-for-a-model) on the receipt to open the form. Opening it runs no checks and starts no model.

This updates the local profile for one model. It leaves the vault and recovery folder unchanged. Repeat with a separate export and reference for each additional model. If your copy is damaged, see [Recover to a separate folder](#recover-to-a-separate-folder).

### In the terminal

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

## Preserve extra bytes before recovery

### In the Mac app

1. Open **My models**, select the affected model and choose **Check files**.
   If the signed record confirms that files are longer than expected, choose
   **Choose a folder to save extra bytes**.
2. Pick a private folder outside the vault and the Reliquary AI profile.
   Check the destination, filenames, extra byte counts and SHA-256 values.
   Select the consent checkbox and choose **Save extra bytes**. The app
   creates a new `extra-MODEL_ID` folder. It leaves the model unchanged.
3. Keep the exported files private. The numbered files contain unverified
   data. Never run them. Use `tails.json` to match each file to its original
   path, byte offset and checksum.
4. If you want to remove those bytes, run **Check files** again and choose
   **Review removal of extra bytes**. Compare the review with your export.
   Only proceed if they match. Enter the full model ID and choose
   **Permanently remove extra bytes**.

Reliquary AI verifies the data it will keep before shortening any file.
If verification fails, keep the originals and recover from a separate copy.
If removal is interrupted, check the model again before retrying.

### In the terminal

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

## Combine damaged copies into a healthy vault

Choose an existing healthy destination vault on separate physical storage with no copy of this model. Keep the source and donors connected and unchanged. Use the local profile that knows their identities. The destination must share the source signing identity.

**On Mac**

1. In **My models**, select the damaged model and choose **Check files**. If the report shows damage, choose **Recover to a spare**.
2. Select up to 32 connected backup vaults in the order you want them read. Each needs one confirmed matching copy. A previously recorded location is a hint. The app checks the files again.
3. Select **Choose a spare**, pick the separate destination, then select **Review recovery**. If a repair window needs more blocks, use **Change backups** to add another copy. Your earlier selections stay checked.
4. Check the backup order, spare path and vault ID before approving. The receipt shows how much was read from each side and how many blocks were reconstructed. Choose **Check both copies** and inspect the new copy separately. The source will still show its original damage.

**From the command line**

```sh
rlq --vault /path/to/source check MODEL --from /path/to/donor --restore-to /path/to/healthy --dry-run
```

Repeat `--from` for additional matching vaults. Review the destination and storage warnings before approving. A preview can read the damaged files and the donor blocks needed to fill gaps. If repair is impossible with the supplied blocks, exit 6 reports how many additional distinct positions you need across all repair windows. In standalone verification, `repair_blocks_damaged` counts damaged recovery blocks. The `deficit_windows` field identifies shortages by window, starting at zero. Check each window separately because spare recovery blocks cannot move between windows. Without a verified index, counts are unknown. A matching donor can supply a verified index. When every index is missing, recovery requires every original file to match its signed length and SHA-256.

For a new single-model copy, `source_bytes` and `donor_bytes` measure data and parity reads while assembling the new copy, including rereads. They exclude metadata, diagnostics and final verification. `reconstructed_blocks` counts original blocks rebuilt using parity. After recovery, run `rlq --vault /path/to/healthy check MODEL --no-repair` to check the result independently.

## Build the recovery utility

From a trusted checkout on a healthy computer, build the separate recovery utility. The examples below use `rlq-recover` for this executable. Use `./target/debug/rlq-recover` in its place from the repository root.

```sh
cargo build --locked -p rlq-cli --bin rlq-recover --no-default-features
```

### Keep a copy from the Mac app

If you [installed the Mac app from source](../../desktop/README.md#install-and-update-the-mac-app) with `./desktop/run --install`, you already have `rlq-recover` built for your Mac’s processor architecture. The installer leaves `PATH` unchanged. This local build does not include a signed recovery kit.

**Using Finder**

1. In a trusted installation, choose **Reliquary AI → Copy Recovery Files…**. Record the full SHA-256 of `rlq-recover` separately from both copies, for example on paper.
2. Click **Copy Files**. This places two file references on the clipboard. In Finder, open a fresh empty folder on a separate healthy drive and press **Command-V**. Wait for both `rlq-recover` and `recovery.txt` to finish copying.
3. Choose **Reliquary AI → Verify Recovery Files…** and select the folder containing both files. The app compares `rlq-recover` and `recovery.txt` with this build without launching either file.
4. Independently check the utility. In Terminal, type `shasum -a 256` followed by a space. Drag the pasted `rlq-recover` from Finder into Terminal and press Return. Compare the entire hash with your record. If it differs, do not run the copy.

**If verification fails**, keep the originals. Use the trusted build that supplied the files, since a newer build may have different contents. Your account must own both files. Neither may be a symbolic or hard link or allow group or other users to write. The owner must be able to execute `rlq-recover`, and `recovery.txt` must have no execute permissions. If your drive cannot preserve Unix permissions, try a fresh copy on a drive that supports them.

**Using Terminal**

From a trusted installation, record the utility’s SHA-256 separately from both copies. Replace `HealthyDrive` with the name of a separate mounted drive. Choose a new folder name each time to preserve older copies.

```sh
contents="$HOME/Applications/Reliquary AI.app/Contents"
utility="$contents/MacOS/rlq-recover"
backup="/Volumes/HealthyDrive/Recovery tools"
shasum -a 256 "$utility"
mkdir -m 700 "$backup" &&
  cp -n "$utility" "$contents/Resources/locales/en/recovery.txt" "$backup/"
```

This also saves `recovery.txt` for offline use. Before running the copy, use `shasum -a 256 "$backup/rlq-recover"` and check that the full hash matches your trusted record. Use `"$backup/rlq-recover"` in place of `rlq-recover` below. Keep the separate hash of `identity.json` for checking the model records.

## Recover to a separate folder

For either method, choose a private folder on healthy storage outside all vaults, sealed model folders, exported records and the Reliquary AI profile. A new subfolder under a vault’s `models` folder is still inside that vault. If the destination is refused, choose another location. Keep existing records in place, even if they look damaged.

### In the Mac app

You can check and restore a sealed folder even on a Mac with no registered drives. You need the folder, the exported recovery records and the SHA-256 of `identity.json` that you kept separately. If you have only the damaged drive, do not use a digest copied from it as independent confirmation.

1. Open **Drives → Restore to a folder**. Paste your saved SHA-256 and click **Choose exported records**. Select the export folder containing `identity.json`.
2. Click **Choose sealed model**. Select the folder containing `files` and `repair`, usually under `models` in the original vault. Do not select the weights file or the entire vault.
3. Choose **Check against records**. You can close the report without writing anything. If the records conflict, keep the original files and locate the matching export.
4. Use **Add a backup folder** for each additional sealed copy of the same signed record, up to 32. Choose **Check combined coverage** to see whether the copies cover the damaged blocks before choosing a destination. If the check shows a shortage, add a copy with intact blocks in the listed repair window and check again. A zero shortage means you can try a restore. Your original remains unchanged.
5. Choose **Test recovery** to try rebuilding missing blocks in memory. The app needs a verified repair index in the records or one of the selected copies. A successful check leaves the damage report in place. No files have been restored yet.
6. Choose a private destination folder outside any vault on healthy storage. The app will create **Recovered model** inside it. If that name already exists, choose another parent folder.
7. Choose **Review folder restore**. Check the paths, digest and required space. **Cancel** returns to the selection without writing. **Restore new copy** creates and checks the recovered folder.

**Check one model by selecting its vault.** After step 1, click **Choose vault**, select the folder containing `models`, then choose **Check vault against records**. The signed export identifies the single model to check. You can mix **Add backup vault** and **Add sealed folder** for up to 32 additional copies. The app checks sealed folders first. Choose **Check combined coverage** and then **Test recovery** to verify the reconstructed files against their signed hashes in memory. Nothing is written. To create a recovered copy, start again and follow the sealed model steps above.

The destination parent must belong to you and deny access to other users. If you need a fresh private folder, replace `HealthyDrive` with the name of your mounted drive and run the following in Terminal. Choose the newly created **Recovery** folder in the picker. If that folder already exists, choose a new name.

```sh
mkdir -m 700 "/Volumes/HealthyDrive/Recovery"
```

Keep the small hidden `.rlq-restore-….intent` file beside the result. The restored folder stays outside your library. To check it again, repeat steps 1–3 and select **Recovered model** as the sealed folder. The check does not add a trusted identity to your profile.

### With the recovery utility

Locate the sealed folder under `models` using the location in `list --json`. It contains `model.json`, `SHA256SUMS`, `repair` and `files`. To inspect a folder in its original vault without an export, run `rlq-recover verify /vault/models/SLUG/REVISION` with the actual absolute folder path. The tool reads the public key from that vault and checks both signed records, payload, checksums, indexes and recovery data. Matching bytes return exit 4 with the signer fingerprint and `IDENTITY_UNCONFIRMED`. A changed vault could supply a different key and record together. Compare the fingerprint and record digest against separately held evidence. Detached folders and copies signed under another vault key need `--evidence`.

Restoration requires the exported evidence. Use a fresh path on healthy storage. Add `--from /path/to/other/sealed-folder` to restore from an additional copy of the exact signed record. No original signing key or catalogue is required.

Experimental Windows builds support read-only `rlq-recover verify` and `rlq-recover estimate`. Use exact local paths with drive letters and backslashes. Windows restoration remains unavailable pending secure write support. Keep both trees stationary while checking. The [Windows Server 2022 smoke test](https://github.com/eliharoun/reliquary-ai/actions/runs/52291415749/job/161715638566) passed on an earlier build. Windows 10 qualification remains pending.

```powershell
rlq-recover verify 'E:\models\example' --evidence 'C:\ReleaseRecords\Model' --identity-sha256 $RetainedDigest
```

If you know the model ID but not its folder, use the full lowercase UUID from your records and the absolute path to the vault root. For example, in PowerShell with your own model ID and retained digest:

```powershell
rlq-recover verify $ModelId --vault 'E:\' --evidence 'C:\ReleaseRecords\Model' --identity-sha256 $RetainedDigest
```

This read-only check needs no local profile. Keep the evidence and any `--from` donor folders outside the selected vault. You can add `--test-recovery` to check reconstruction without saving files. If the catalogue is missing or lists the same ID twice, inspect the exact sealed folder with the evidence and digest instead.

If a backup vault contains the same signed model, add `--from-vault` with the root of that vault. The utility finds the model by ID even if its folder name differs. This example tests reconstruction in memory without writing to either drive.

```powershell
rlq-recover verify $ModelId --vault 'E:\' --from-vault 'F:\' --evidence 'C:\ReleaseRecords\Model' --identity-sha256 $RetainedDigest --test-recovery
```

You can combine `--from-vault` and `--from` for up to 32 additional copies. Use separate, non-overlapping locations. Each vault must identify exactly one copy of the model, with the same signed record and signer. A re-import under a different ID does not qualify. The exit code still describes the primary copy. [Read the recovery test result](#test-recovery-without-writing-files) before deciding whether to restore.

#### Estimate space before choosing a recovery drive

Use the evidence export and the SHA-256 of `identity.json` you kept separately. You can estimate space even when the original drive is disconnected. Supply the destination filesystem’s allocation unit in bytes. For example, for a 4 KiB allocation unit, run

```sh
rlq-recover estimate /records/model-evidence \
  --identity-sha256 "$RETAINED_DIGEST" --allocation-unit 4096
```

In PowerShell, the equivalent command is

```powershell
rlq-recover estimate 'C:\ReleaseRecords\Model' --identity-sha256 $RetainedDigest --allocation-unit 4096
```

Compare the **required bytes** with free space on the intended destination. This figure already includes the estimated peak allocation and a 2 GiB reserve. The payload alone leaves out temporary files, repair data and allocation rounding. If you are comparing filesystems, repeat the estimate with each allocation unit.

The estimate reads only the export. It cannot confirm that the model is recoverable or that a particular drive has enough room. Run the checks below before planning a restore.

#### Check whether damaged copies can help each other

Before you restore, you can measure how many blocks are still missing across your copies. Use the SHA-256 of `identity.json` that you saved separately when you exported the evidence. Keep all drives connected and avoid changing any files during the check.

```sh
rlq-recover verify /drive-a/sealed-model \
  --evidence /records/model-evidence --identity-sha256 "$RETAINED_DIGEST" \
  --from /drive-b/sealed-model --from /drive-c/sealed-model
```

On Windows, add `--from 'F:\models\example'` to the PowerShell command above. Repeat `--from` for up to 32 other sealed folders. Each must have the same signed record and both copies of its signature and manifest. Use separate, non-overlapping folders. At least one authenticated index must survive in the export, the original folder or another copy.

Read **Missing blocks after combining copies** separately from the first folder’s result. Zero means the available blocks cover each recovery window. The utility has not reconstructed or written any files. A positive count means you need more distinct good blocks in the listed windows. A second copy with the same damage may add nothing.

The original folder still returns exit 6 if damaged. With `--json`, look for `donor_coverage` in `error.inspection` when damaged or in `data` when intact. If the combined count is absent, the check did not establish coverage. Keep every copy until you have restored and verified the result on healthy storage.

#### Test recovery without writing files

Add `--test-recovery` to try reconstructing missing blocks in memory. You need the exported evidence, its independently saved digest and at least one authenticated repair index. You can start with just the original folder and add `--from` for each matching copy.

```sh
rlq-recover verify /drive-a/sealed-model --test-recovery \
  --evidence /records/model-evidence --identity-sha256 "$RETAINED_DIGEST" \
  --from /drive-b/sealed-model
```

A successful test means every data block matched the index and the data assembled in memory matched each signed file length and SHA-256 digest. The test can reread part of a damaged repair window to check file contents in order. Zero blocks rebuilt using parity can mean another copy supplied the missing data directly. A shortage means you need additional intact blocks. Keep all copies until you have restored and verified the complete files.

A damaged original still returns exit 6. With `--json`, read `recovery_test` in `error.inspection` for a damaged original or in `data` for an intact one. Check `blocks_verified` before using `reconstructed_blocks`. A missing result means verification was inconclusive.

#### Restore to a new folder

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

**In the Mac app**

1. Connect the vault and open **Drives → Manage → Recovery kits**. You can also open **Recovery kits** from the receipt after creating a vault or backing up a model. Adding a kit always has its own review.
2. Choose **Add a kit**. Enter the independently verified public key including its `ed25519:` prefix. Select **Choose kit folder** and pick the folder with the three files.
3. Check the drive, kit ID, key, required space and missing platforms. **Cancel** leaves the vault untouched. Choose **Store kit** to save the signed archive or **Reuse verified kit** if an identical copy is already there.
4. Disconnect the original media and select **View kits**. The list shows unverified IDs. Choose **Verify kit** for the ID you stored, re-enter your independent public key and choose **Check signature and files**. Compare the archive SHA-256 and platform list with the publisher’s information.

A successful check does not run the archive or establish that the recovery tool works on your computer. Test your recovery procedure separately.

**From the command line**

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

## Remove a recovery kit

**Removal skips Trash and is permanent.** Keep an independently verified copy of the recovery utility and its public key before removing a kit. Check that any replacement works on the computers you may need for recovery. A second folder in the list does not prove that another kit works.

Use the original local profile with its signing key and the registered vault. You also need the publisher’s public verification key, obtained separately. Removal checks the selected kit and leaves the models, other kits, recovery guides and original distribution folder in place.

In the Mac app, open **Drives → Manage → Recovery kits**. Choose **Remove kit…** beside the full kit ID, enter the public key and select **Review kit removal**. Compare the vault, kit ID and file hashes. If they match, type the full kit ID and choose **Permanently delete kit**.

In the macOS or Linux terminal, set `KIT_ID` to the entire ID from `vault kits` and `PUBLIC_KEY` to the matching public key. Start with a preview.

```sh
rlq --offline --vault /path/to/vault vault remove-kit "$KIT_ID" --verify-key "$PUBLIC_KEY" --dry-run
```

After checking the preview, repeat without `--dry-run` and type the full ID at the prompt. Scripts must include all three flags `--yes --permanently --confirm-id "$KIT_ID"`. When applying a saved preview, repeat the command with the same ID and verification key.

If interrupted, reconnect the original vault using the same profile. Choose **Finish removal** or look for pending IDs in `vault kits` and run a new preview with the same ID and key. Review the remaining files and approve again. If all files are already gone, the final step clears the record and any empty staging folder. If verification fails, leave the staging folder alone and keep your original media.
