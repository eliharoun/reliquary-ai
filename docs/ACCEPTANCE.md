# Verification and acceptance

These are requirements for executable tests and recorded evidence. They are not completed test reports. Run against disposable data only. Never unplug or corrupt a user's working drive. Make fault hooks test-only and verify their absence from release builds. Label each test with stage, requirement ID, target, scenario, expected exit, observable evidence and disallowed changes.

## Continuous integration

- On every change run format, Clippy with warnings denied, locked build and tests, cargo-deny, dependency-direction and locale checks and schema diff on Windows, macOS and Linux. Test actual x64 and arm64 for the binary vectors. Include explicit minimum-OS clean-host qualification before release. A cross-compile is build evidence only.
- Unit tests cover paths, slugs, role grouping, licence precedence, memory, archive counts and unknown fields. Use deterministic seeded property tests. Fuzz GGUF, safetensors, model.json, index.bin, SHA256SUMS and later pack parsers for at least five minutes per active parser in nightly CI. Keep a regression corpus.
- Nightly also run disposable FAT32, exFAT, NTFS, APFS and ext4 images where supported, read-only and near-full drives, removal mid-operation and sparse 30 GB files. Test deep paths, case-sensitive and insensitive volumes, unsupported locks, attached duplicates, read-only media and multi-process writers. Exercise real removable-drive faults in release qualification. Separate process death from physical power loss.
- Ordinary tests use local fixtures, loopback fake servers and blocked external egress. Pre-provision dependency and engine fixtures. Separate requested weekly public contract checks and owner-authorised manual live trials from offline CI. Never use real user credentials in tests.
- Save reproducible test outputs without personal paths or secrets. Include CLI and short alias snapshots at 80 columns, plain and colour-capable terminals, NO_COLOR, redirected streams, cancellation, screen readers and all exit codes. Validate JSON syntax, old schemas, exact stdout count, event sequencing and help visibility by stage.

## Stage 1 • Required cases

### Windows private files and locked journal appends • Task 1.4

Use `--require-flush` for both qualification commands below. Routine CI omits this flag so it can check safe handling of unsupported flushes. Qualification requires both commands to exit successfully with all four flushes acknowledged across the two suites. These acknowledgements alone cannot establish power-loss durability or authorize production writes.

Run these commands from a clean checkout on a Windows x64 host with a disposable local NTFS temporary folder and a standard user account. Use the locked dependencies already present in the offline cache.

```powershell
cargo test --offline --locked -p rlq-vault --lib windows_acl
python -B tests/windows_writer_evidence.py --require-flush
```

Record the Windows build, filesystem, account type, exit codes and test counts. Expect one descriptor policy test and twenty named native tests, all passing with exit 0. The Python check requires each native test to report success exactly once. A filter matching zero tests provides no evidence. Keep account identifiers and paths out of the report.

- Check that the exclusive empty file inherits the single user grant before writing the disposable byte. Check both the original and reopened handles after syncing.
- Changing the parent to disable inheritance, add a second grant or accept inheritance from above must stop creation with no new file.
- Changing the empty file’s permissions must invalidate both handle checks even when the identity and length stay unchanged.

- Recover the missing byte from the signed fixture into a private staging file. Verify the reconstructed bytes after syncing. Exercise invalid ranges, interruption, substitution and permission changes. No case may publish a restored file or enable vault writes.

- Create a new profile relative to a held directory with the owner and protected access list specified in the [creation request](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/ntifs/nf-ntifs-ntcreatefile). Require the same [protected permissions](https://learn.microsoft.com/en-us/windows/win32/secauthz/security-descriptor-control) on the creation handle and an independent reopen with permission to read the access list. Verify the inherited permissions before writing inert bytes and after syncing.
- Insert a competing profile after the absence check. Exclusive creation must fail with the original directory, file identity and contents unchanged. A case alias must also fail.
- Move an ancestor and recreate its original path. Refuse creation through the detached handle. Both profiles must remain empty.

- Stage 16,385 disposable bytes under the protected profile. Check the name, permissions and file identity before writing and on both sides of readback. After file sync, separately change the final byte without changing length and substitute a different file containing identical bytes. Both changes must stop staging. These trials do not test Windows metadata publication or directory durability.

- Require the lock contender to report busy while the parent holds the lock, acquire it after release and exit without an explicit unlock. Require the original parent process to acquire it again. A replacement at the same name invalidates the held file.
- Change the owner record in place without changing file length or identity. Require journal refusal before any write. Release the OS lock and verify unchanged stale bytes alone cannot authorize an append. Reacquire the same file with a new instance for the same host and reject the prior ownership record.
- Use a protected profile and journal folder. Hold the original lock and confirm a second handle cannot acquire it. Check ownership, inherited permissions, exact membership and identities before and after each append. Require a fresh reopen and independent replay after each phase.
- Refuse an append to a torn tail without changing it. When another file replaces the locked name, neither the original lock nor an exclusive lock on the replacement permits an append.
- Require exactly one `RLQ_JOURNAL_FLUSH` observation from `windows_locked_append`. An `accepted` result requires replay through completion. On `unsupported`, preserve and replay the written prefix and stop before the next phase. The job can pass for a verified safe stop, but any unsupported flush blocks write qualification. Other failures and missing or misplaced evidence fail the job.

These tests use disposable directories and no signing key. A successful run covers the permission and journal primitives. Production qualification still requires integration with profile selection, protection against concurrent changes, no-replace promotion, durable readback and interruption trials on supported media.

### Windows directory promotion • Task 1.4

Use a disposable local NTFS temporary directory with a standard Windows x64 account. The isolated [test manifest](../tests/windows-promotion/Cargo.toml) pins [arcforge-platform-fs 0.3.0](https://crates.io/crates/arcforge-platform-fs/0.3.0) for its handle-based `publish_open_file` operation. Both the source and destination parent are opened before the operation. The trial passes one final component and requests no replacement. The dependency requires Rust 1.100.1. Keep the main workspace on its existing compiler and lockfile.

Prepare the compiler and dependency cache before disconnecting. Run from the repository root with cargo-deny 0.22.3 installed.

```powershell
rustup toolchain install 1.100.1 --profile minimal --component rustfmt,clippy
cargo +1.100.1 fetch --locked --manifest-path tests/windows-promotion/Cargo.toml
cargo +1.100.1 deny --manifest-path tests/windows-promotion/Cargo.toml --target x86_64-pc-windows-msvc --locked --config deny.toml check
python -B tests/windows_writer_evidence.py --promotion --require-flush
```

Record the OS and filesystem, exit codes, seven portable results and seventeen named native checks including three directory flush observations. The portable tests cover exact owner and permission descriptors, destination review on both sides of authorization, the identity transition, the first error at every step from stage sync through final readback and the separate restart sequence. Keep paths and account details private. Require all of the following.

For disposable metadata files, use the same isolated manifest and enforce a single cooperating writer. No personal or signing data is permitted.

- Create the metadata destination with a protected owner-only access list. Use the same creation and descriptor checks as the profile trials. Check the parent and inherited file grant before writing any bytes. Require both held and independently reopened files to retain their reviewed permissions through publication and fresh recovery reads.
- During authorization, separately narrow owner permissions on the staged file, prior record and destination directory. Verify that the targeted object retained its identity and that the policy check detects the change. Require a permission denial before rename. Independently read back both original files and verify identities, bytes and exact directory membership.
- Hold an exclusive OS lock on the private writer file. Require a second publisher to report contention before authorization. Reacquiring the same file after release must write a fresh trial token. Refuse missing or wrong lock identities during recovery without creating or truncating a file.
- Substitute another independently locked file at the registered name during authorization. A publisher holding the former lock must stop before rename. After a child exits, require a fresh acquisition of the original file by identity before confirming recovery. These checks cannot exclude a process that disregards the lock.

- Create a file under its final name from the held sibling. Repeat with a competing file inserted after review. The atomic create must preserve the competitor and leave the staged bytes intact.
- Replace a reviewed record and check the final identity and contents. Substitute a byte-identical file at either name during authorization and require refusal with both entries retained.
- Simulate a lost response after successful creation and replacement. A fresh read must identify the original staged file at the destination, with the old name absent. Record an unacknowledged operation without retrying.

- For both creation and replacement, terminate the child immediately before rename and in a separate trial immediately after the OS reports success. Require the expected child exit code. Reopen the parent and files with new handles. Before rename, require the original staged file and unchanged prior destination or confirmed absence. After rename, require the staged identity and bytes under the final name alone. Never repeat a rename to recover an acknowledgement.
- On recovery after rename, verify the exact result before and after a fresh parent sync. Require one `RLQ_METADATA_FLUSH` marker from `exit_after_metadata`. Only `accepted` records OS acknowledgement for both create and replace. An `unsupported` result on either operation blocks qualification, even if the controller verified the files and exited successfully. Unexpected sync failures, changed files or missing observations fail the trial.

These cases measure rename behavior and process interruption on disposable data. They do not measure physical power loss. The replacement API cannot require the destination to match a specific file ID at the instant it replaces it. Keep production Windows writes disabled until concurrent changes are controlled and protected publication, parent sync and restart behavior are qualified on native systems.

For directory promotion, require the following outcomes.

Reopen the stage with rename rights and the destination with child creation
rights. Compare both identities against the still-open creation handles before
releasing those handles. Reject substitution of either directory. If a test
fails, the evidence checker may show a fixed `RLQ_STEP` and error category.
These are diagnostic hints only. Never paste the raw test output, which can
include private account and path data.

- A successful move preserves the original directory identity and bytes and removes the original name.
- A directory inserted at the destination after review retains its identity and contents. The source stays in place.
- Replacing the staging name at the last instant cannot substitute another payload. Only the original open directory may move. Treat the unexpected second entry as an uncertain outcome.
- Detaching and replacing the destination during approval stops the operation before either directory receives a payload.
- Losing the acknowledgement after a successful move leaves the destination intact and prevents a blind retry.
- A child exits before the move. Reopen both parents and verify the original directory and payload remain only in staging.
- A child exits immediately after the move. Reopen both parents and verify the same directory and payload are present only under the destination name. Require the expected child exit code in both cases.

The flush probe uses [write-capable handles](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-flushfilebuffers) to the exact staging directory and both parents. It syncs the stage before attempting promotion, then the destination parent, then the source parent. Check the printed `RLQ_DIRECTORY_FLUSH` result even if the test job succeeds.

| Observation | Required interpretation |
| --- | --- |
| `accepted` | All three sync calls returned success. Fresh handles confirmed the move and payload. This records OS acknowledgement only. |
| `unsupported_stage` | Stop before rename. The original staging tree must remain intact. |
| `unsupported_destination` or `unsupported_source` | Stop after rename. Reopen the original payload at the destination and preserve it for reconciliation. |

After the child exits just after rename, require a separate `RLQ_RECOVERY_FLUSH` result. Reopen both parents with write access. Verify the original identities, exact membership, payload and absence of the old name before, between and after syncing the destination and then the source. Never rename again. Require `accepted`, `unsupported_destination` or `unsupported_source` from this test alone. A stage sync is invalid here because the directory has already moved.

An unsupported result from any probe blocks write qualification. The test checks safe refusal and can succeed on a host without directory flushing. A missing or malformed observation, failed identity check or unexpected I/O error fails the test job. Never infer power-loss durability from these trials. Journal recovery, physical media and native production integration remain separate requirements.

### Unix writer ownership • Task 1.4

Run `cargo test --offline --locked -p rlq-vault --test transactions -- writer_ contention_reports` and `cargo test --offline --locked -p rlq-vault --lib ownership_readback`. A truncated record or same-size change of the instance UUID must invalidate the guard without changing the journal. Simulate coarse timestamps by matching the expected stamp after an overwrite and require byte comparison to catch the change. Reject an invalid host before creating a lock and a different event host before creating a log. Verify that a fresh acquisition retains the host ID and changes the instance ID. Never include the host ID in contention reports.

Run `cargo test --offline --locked -p rlq-vault --lib private_record_rechecks` for both creation and replacement of usage and drive records. A byte-identical substitute for the writer lock during profile validation must leave the original record or absence unchanged. An edit during the last profile check must prevent a success receipt and preserve the changed bytes.

### Local drive catalogue • Task 1.4

Run `cargo test --offline --locked -p rlq-actions --features https --lib catalogue_writer`. Confirm three successive saves under one writer, then test loss of profile authority, a writer for another directory, first creation by another caller, a byte-identical replacement, a change during staging and a replacement after sync. Require the intervening file to survive. In the gallery approval test, replace the catalogue after the locked review. No operation may start and no approval receipt may be written. Exercise undo, deletion, engine and kit removal, preference changes and multi-entry saves through their ordinary workflows as well.

### Unix journal appends • Task 1.4

Run `cargo test --offline --locked -p rlq-vault --lib journal`. Require successful replay after multiple appends. Confirm that a revoked lock, torn tail, malformed line or oversized line prevents the append. Replace the lock, journal folder and month file separately during sync, including byte-identical replacements. Refuse a success receipt if the file length or appended bytes changed or the parent sync failed. Preserve the observed file without retry or truncation.

### Unix directory promotion • Task 1.4

Run `cargo test --offline --locked -p rlq-vault --lib promotion` on macOS and Linux. Expect five passing tests including the ordered sync and restart failure cases. The ignored child runs twice under its controller, exiting with 81 before the rename and 82 after it, before syncing the parents. Verify exact file bytes, identities and membership from new handles. If another directory appears at the staging name after rename, require an error and preserve both directories. Run `cargo test --offline --locked -p rlq-vault --lib c09_c10_c17_c18` for saves and copies. Exit after the rename before either parent sync, restart and exit after the destination sync, then restart again and exit after both syncs. Require the original visible identity, an empty staging directory, the prepared phase and no pin at each of those boundaries. Complete only after a fresh authentication and both syncs. A successful process-exit trial does not establish power-loss durability.

For interrupted engine or recovery kit removal, run `cargo test --offline --locked -p rlq-vault --lib runtime_removal`. Verify the approved remainder stays intact if the original name returns, the source parent changes after review or authority is lost during restart. A visible retired directory must pass destination and source syncs before cleanup. If the stage is already absent, never move or unlink a replacement.

### Interrupted model and repair cleanup

Run `cargo test --offline --locked -p rlq-vault --lib -- runtime_removal c01_c06_c07_c08_c16 fsx::directory::recovery`. Check both signed model locations, including trash. Verify a returning source name, a substituted parent, changed approval or unexpected receipt type blocks the unlink. A ticket from an older profile lacks source identity. Require bounded checks of all eligible current parents with no payload traversal outside the selection. This cannot identify a parent that was detached before review.

Interrupt the encoder as it moves unfinished repair data, before any parent flush. Stop again after both flushes before rebuilding. Require intact original bytes, the same retained directory identity and no duplicate move. Confirm that cleanup leaves the new repair files intact, and an empty remainder still needs the reviewed directory or a signed absence checkpoint. Test the desktop path with `python3 -B tests/gallery_finish.py` after building both the CLI and the HTTPS gallery worker.

### Codec and recovery

Start each row from fresh fixtures. “Wipe” overwrites existing data bytes with zeroes without changing length. Use nonzero deterministic test bytes. For refusal assert the entire sealed directory matches its damaged pre-check snapshot. Include independent file comparisons in addition to internal status.

| ID | Setup | Expected observation |
| --- | --- | --- |
| V01 | Both golden fixtures | File hashes, content IDs, counts, index lengths and both binary hashes match repair-vectors.json. |
| V02 | Vector 1, delete b.json and flip a byte in d.bin | Two blocks restored. Include empty file in final checksum verification. |
| V03 | Vector 2, wipe 12 MiB at offset 7,340,035 | 193 damaged blocks, exact restoration. |
| V04 | Vector 2, wipe 13 MiB at offset 7,340,032 | 208 bad, 205 intact recovery blocks, exit 6 and zero sealed writes. |
| V05 | 280 MiB file truncated to 279 MiB | Last window has 384 blocks and 20 recovery blocks. Rebuild 16 and restore exact length. |
| V06 | 64 MiB file with 40 of 52 recovery blocks and 12 data blocks wiped | Twelve intact recovery blocks suffice. Rebuild data and recovery. Repeat with 13 data blocks and refuse. |
| V07 | Vector 2, one bad original in first window and 37 in second | Second window has 36 repair blocks. Refuse before writing the first. |
| V08 | 1 GiB plus 1 MiB, damage two then three blocks in final window | Final window holds 16 originals and two repair blocks. First restores, second refuses. |
| V09 | Missing empty file, missing whole small file, appended data, unexpected extra file, sparse hole and shortened last block separately | Detect all. Preserve unrelated data. Require approval for unexpected tail disposal. |
| V10 | Damage primary index, backup index, both indexes, recovery only, extra recovery bytes and checksum list separately | Restore solely from authenticated evidence. If both indexes fail and payload is damaged, stop unless an independent valid index exists. |
| V11 | Corrupt a primary record or signature with valid backup, change also_trusted, replace all drive keys, replace an existing model ID | Distinguish failed authentication, unknown first encounter and conflict with remembered/off-drive evidence. No silent re-signing. |
| V12 | Interrupt after each full window, alter a previously scanned block preserving file size and time, retry within and beyond seven days | No stale full pass. Expired or uncertain progress is rechecked. Quick and no-repair modes write nothing. |
| V13 | Inject real read-error responses versus missing files, read-only, permission denied and disconnected volumes | No destructive repair attempt on ambiguous failures. Offer distinct healthy target and replacement warning for media faults. |
| V14 | Generate random multi-file layouts, empty sets, partial blocks and mixed data/recovery loss | Within every window's available coverage recover exactly. If any window exceeds it fail without changing the model. |
| V15 | Count/header overflow, wrong version, reserved field, truncation, hash order, trailing bytes and synthetic 1 TiB index | Reject malformed inputs before unbounded allocation. Stream a valid large index. |
| V16 | Alter staged data before sealing when origin gives no hash. Change a local file during import. | Incoming evidence detects mismatch. Never promote altered bytes as baseline. |

### Two damaged copies • F11, F13

1. Use vector 2 with two matching sealed copies A and B and a separate empty destination C. Disable external traffic. Keep identical authenticated block geometry and intact recovery data.
2. In the first window wipe original blocks 112 through 319 inclusive in A and 512 through 719 in B. Both have 208 missing. Verify each independently refuses local repair and saves no changes to the seal.
3. Recover A to C with B as donor. Three distinct originals at the missing positions suffice. In this controlled test use the verified donor index and instrument reads during recovery. Request only 3 × 65,536 = 196,608 bytes of donor model payload, excluding metadata and prior diagnostic scans. Use A's 205 intact recovery blocks for the remainder. Verify C with every signed digest and an independent SHA-256 tool. Compare A and B to their damaged pre-operation snapshots.
4. For the negative case, keep A's damaged range. Reset B, then wipe 114 through 321 in B. Only 112 and 113 are available from B among A's missing data. B's identical recovery positions add no new equations. Report one additional distinct block needed. Exit 6. C must not contain a published model.
5. Repeat with a mismatching donor content ID, duplicate donor, bad donor block and device removal. Refuse conflicts, count unique positions only, protect donors and leave any progress in staging.

### Source, integrity and approvals

- A fake source records requests and can interrupt at arbitrary byte offsets. Run 20 deterministic cut positions across zero, first and last bytes, 8 MiB sync boundaries, range edges, middle and final chunks. Assert exact commit URLs, no unnecessary refetch of proven ranges and final byte equality. Assert the shared cap of eight connections and three files. Inject normal and expired link redirects, cross-origin redirects, wrong body length, ignored ranges, changed strong validators, same-sized weak validator changes, compressed representation, wrong start/end/total and changed branch.
- Exercise 401, 403, 404, 410, 416, 429, 451, 5xx, DNS failure, private-or-missing ambiguity and access indicators in a success response. Assert no alternative request after a restriction. Verify both Retry-After forms, bounded retry, ten-failure pause, wrong publisher data retry exactly once, cancellation and no leaked synthetic credential in any stream, job or portable file.
- Test more than 40 invalid path forms. Include mixed separators, UNC, traversal, device names with extensions, control codes, alternate streams, Unicode collisions, newline injection into checksum entries, concurrent link substitution, nested junctions and hard-linked files. Check no outside object was modified. Confirm malformed headers, notebooks, scripts and an inert marker-producing pickle fixture cannot trigger code execution.
- Test no writes in planning and read-only checks, with filesystem monitoring. Change inputs, file lists, revision, approval deadline, destination drive at the same path, trust or policy after planning. Assert refusal. Apply one authorised plan concurrently twice. Exactly one operation may execute. Require permanent flags or typed approval, never accept --yes alone. Confirm last-copy warnings include offline and stale evidence.
- Check two folders on one disk, cloned vault IDs, unknown device identity, stale full check after 180 days, prior success followed by failure and disconnected inventory. Refresh a missing backup without parallel deletions. Simulate an original-name conflict on undo. Test imported files by digest and metadata before and after. Check active lock owner, stale process, reused PID and lock replacement.
- Exercise source-independent adoption on a new host, loss of local identity and reconstruction with and without the independent record. Verify that foreign signers authorised for one copy cannot approve another. Corrupt each generated metadata type. Prevent informational files from controlling execution.

### Crash matrix

For each point force process exit in a test build, inspect the disk, open twice, resume or reconcile and compare to an uninterrupted reference. Verify operation IDs prevent duplicate entries, no false complete flags exist, no healthy file was overwritten and log replay remains bounded.

| ID | Kill immediately after | Required recovery |
| --- | --- | --- |
| C01 | Durable save intent | Discoverable resumable job |
| C02 | Unsynced partial range write | Ignore untrusted bytes |
| C03 | Range sync before checkpoint | Revalidate or repeat only uncommitted range |
| C04 | Checkpoint replacement | Reuse validated checkpoint |
| C05 | Last file transfer before verification | Resume verification |
| C06 | First verified file | Reconcile digest and unfinished window |
| C07 | Recovery window write | Rebuild uncommitted output |
| C08 | Index complete, prior to signing | No visible seal |
| C09 | Complete staged seal | Verify and promote once |
| C10 | Final rename before journal result | Confirm seal and repair bookkeeping |
| C11 | First check progress record | Resume safe work or recheck |
| C12 | Preflight finds later unrepairable window | No repair writes |
| C13 | First restored block sync | Reassess remaining damage |
| C14 | Length restoration before final hash | Recheck whole file |
| C15 | Recovery replacement before state update | Verify both data and protection |
| C16 | First staged copy file | Reuse verified file |
| C17 | Copy verified before promotion | Publish once after revalidation |
| C18 | Copy promotion before catalogue update | Reconcile receipt and physical identity |
| C19 | Trash rename before journal completion | Find original ID in trash and offer undo once |
| C20 | Undo rename before completion | Confirm one restored model and no repeated undo |

### End-to-end release rehearsal

Use an isolated RELIQUARY_HOME and disposable source, destination and healthy rescue volumes. Automate from the public CLI with the local fake Hub. Set up one valid model fixture of at least 1 GiB with licence, template and independent SHA-256. Keep parser-valid and codec-only fixtures separate.

1. Create and register two vaults, preview the save without approval, inspect plan and apply the exact plan. Disconnect midway after at least one durable checkpoint. Restart with the same job and confirm reused bytes. Repeat a physical disconnect on disposable media in supervised qualification.
2. Compare the seal using sha256sum -c SHA256SUMS or platform equivalent. Disconnect all network access. Wipe an aligned 10 MiB range wholly within a full window. Run a no-write check and confirm damage and exit 6. Approve repair and require exit 0 and independent checksum success.
3. Copy to a different physical disk, verify destination, detach it, show remembered state and risk. Remove the source to trash, undo and compare. Demonstrate restoration with only the emergency kit and signed evidence. Run V07 and both donor cases separately.
4. Repeat manually on each supported OS with an authorised public model meeting the size target. Record exact commit, licence evidence, hardware class, bytes reused, transfer, memory, timing, digest and outcome without sensitive details. Each OS needs actual evidence.

## Later-stage acceptance

| Stage | Required evidence |
| --- | --- |
| 2 | Real llama.cpp with a pinned tiny test GGUF such as a verified stories260K build for lifecycle tests and a suitable capable model for semantic tests. Include missing libraries, unsafe archives and expansion limits, tampered binary plus changed adjacent checksum, cache swap, injection-safe paths, orphan termination, correct platform selection, unsupported context, and different-OS offline startup. |
| 2 | Reject missing tokens, foreign Host or Origin and reused chat links. Prove streaming, backpressure, listener scope, response escaping, history off and report privacy. Run isolation probe controls. An unsealed host cannot claim enforced isolation. Test text success with vision failure. A 16 GB unified-memory host cannot fit a 24 GB workload by double counting. |
| 3 | Prove exact planner limits, failure-of-either-drive output, opt-in change alerts once per transition, hostile pack rejection, overnight rate behaviour including sleep/time changes, two-client switching, conversion offline and original byte preservation. Verify language-only changes. Record all five unaided user sessions with consent and no identifying data. |
| 4 | Test look-only and privileged client separation, quota races, midnight rollover, replay, cancellation, malicious tool text, detachment, stdio cleanliness and interrupt under 400 ms. Test both installed clients, local routing and 100-case acceptance. Validate blind report anonymity before reveal, escaping and stable repeat output. |
| 5 | Independently authored plugin, blocked direct writes, changed executable digest, expired pairing, wrong fingerprint, revocation, read-only partner library, lossless independent unpack, full desktop accessibility, community opt-in and zero default sharing traffic. |

## Performance and reporting

Targets on a documented machine are under 200 ms for a warm local list of 500 models, under 150 ms to an interactive menu, at least 0.5 GB/s per core encoding excluding disk, peak memory below 500 MB for sealing and checking including damaged windows, and a stripped main binary below 40 MB. Measure cold and warm results separately. Include peak allocations, decoder buffers, duplicate indexes, disk I/O and p50/p95 latency. No stale cache can qualify as a fresh full check. Report misses and decisions honestly. Never present a design target as measured evidence.

### Linux exFAT vault trial

Use only a disposable, empty directory on a test volume. Keep TMPDIR on a private native filesystem. Do not use a real collection. Review the mount requirements in README first. The Linux path checks the open directory against [kernel mount records](https://docs.kernel.org/filesystems/proc.html#proc-pid-mountinfo-information-about-mounts) and [the kernel exFAT mount options](https://github.com/torvalds/linux/blob/master/fs/exfat/super.c). The filesystem must support [no-replace rename](https://github.com/torvalds/linux/blob/master/fs/exfat/namei.c). A refused operation must never retry with an overwriting rename.

Set `RLQ_TEST_EXFAT` to that directory's physical absolute path. Run `cargo test --locked -p rlq-vault --test transactions linux_exfat_vault_roundtrip -- --ignored`. Verify the named test executed. It refuses a nonempty directory and requires a separate local profile. It creates one randomly named vault, checks credential and second-writer refusal, saves and reopens a synthetic model, rejects a case alias, damages a disposable block, repairs it and compares the original bytes. The test leaves its vault for inspection.

Repeat creation preview separately on read-only, more permissive, duplicate and userspace mounts. Expect rejection before the vault appears. Repeat safe ejection, reconnection, interrupted metadata update and supervised device-fault tests separately. Do not infer drive durability, physical independence or offline runtime support from a successful regular-file trial.

### Direct Linux disk evidence

Set `RLQ_TEST_NVME` and `RLQ_TEST_USB` to physical absolute directories on known independent disposable drives, one directly attached PCIe NVMe and one USB mass-storage device. Run `cargo test --locked -p rlq-vault --lib direct_linux_pair -- --ignored` on Linux. Confirm the named test actually runs. This read-only check expects the same pair to be confirmed in either order and rejects a swapped observation or one volume used twice. Check both whole devices and partitions. Follow with an authenticated backup verification and inspect the two integrity results independently of the disk finding.

For the SATA case set `RLQ_TEST_SATA` to a directory on a directly attached AHCI disk with a 64-bit NAA-5 identifier and `RLQ_TEST_USB` to an independent USB disk. Run `cargo test --locked -p rlq-vault --lib direct_linux_sata_pair -- --ignored` on Linux. Check the named test count. Perform the same whole-device, partition and backup verification trials. Both opt-in tests check that the supplied disks use the specified transports. The synthetic sysfs fixtures do not establish native support.

The SATA check matches the [PCI AHCI class](https://github.com/torvalds/linux/blob/master/include/linux/pci_ids.h) and [controller driver](https://github.com/torvalds/linux/blob/master/drivers/ata/ahci.c). It checks the direct [ATA port](https://github.com/torvalds/linux/blob/master/drivers/ata/libata-transport.c), [SCSI host and disk identifier](https://github.com/torvalds/linux/blob/master/drivers/ata/libata-scsi.c). Other controller classes, additional targets, unrecognised identifiers and two non-USB devices remain unconfirmed.

The implementation uses [kernel disk sequence numbers](https://github.com/torvalds/linux/blob/master/Documentation/ABI/stable/sysfs-block), [NVMe namespace identifiers](https://github.com/torvalds/linux/blob/master/drivers/nvme/host/sysfs.c) and [SCSI device identifiers](https://github.com/torvalds/linux/blob/master/drivers/scsi/scsi_sysfs.c). Do not publish those values. Test missing identifiers, stacked devices and device replacement during a scan. Ambiguous evidence must not yield `independence_confirmed`.
