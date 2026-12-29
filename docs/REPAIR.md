# Repair format and recovery algorithm

**rlq-rs-1 · frozen byte contract.** Keep the version 1 vectors unchanged. Use reed-solomon-simd exactly 3.1.0 with its default encoder and decoder at the specified counts. BLAKE3 block outputs are 32 raw bytes. SHA-256 in the seal authenticates whole files. A format dependency change requires compatibility evidence and owner approval.

## Layout and arithmetic

For each regular file in SHA256SUMS order, append ceil(length / 65536) data blocks. Start every file on its own boundary. Pad only its last block with zeros for hashing and coding. An empty file owns zero blocks and still has a length and SHA-256. Number data blocks globally from zero. Track each file's start block and length. To locate a block, find the last start at or below it and validate the resulting offset. Repeated starts occur for empty files. Reject out-of-range queries.

For a nonempty window of k data blocks, 1 ≤ k ≤ 4096, let m = max(2, ceil(k / 20)). A full 256 MiB window gives 205 recovery blocks. Each window is independent, including the tail. A zero-block model has no windows and zero recovery blocks. Use checked integer arithmetic throughout. Treat indices and byte counts as u64 until a validated bounded conversion.

```text
BLOCK = 65536
WINDOW = 4096
data_base(w) = w * WINDOW
recovery_base(w) = w * 205        for existing windows
k = min(WINDOW, total_data - data_base(w))
m = max(2, (k + 19) div 20)
recovery_bytes = 65536 * total_recovery
index_bytes = 72 + 32 * (total_data + total_recovery)
repair_payload_bytes = recovery_bytes + 2 * index_bytes
```

Add metadata, copies, filesystem allocation and temporary space separately. A contiguous, aligned 205-block hole in a full window fits if all repair blocks survive. An unaligned hole can touch an extra block. Never promise a fixed percentage of arbitrary file loss. A dead drive needs another copy.

## Binary encoding

recovery.bin concatenates the encoder's recovery shards in index order for each successive window. No prefix or padding between windows. index.bin uses the following layout. All integers are unsigned little-endian. Use a byte-identical index.copy.bin.

| Byte offset | Bytes | Value |
| --- | --- | --- |
| 0 | 8 | ASCII RELIQREP |
| 8 | 4 | Version 1 |
| 12 | 4 | 65536 |
| 16 | 4 | 4096 |
| 20 | 4 | Reserved zero |
| 24 | 8 | Total data block count D |
| 32 | 8 | Total recovery block count R |
| 40 | 32 × D | BLAKE3 of each padded data block |
| 40 + 32 × D | 32 × R | BLAKE3 of each complete recovery block |
| 40 + 32 × (D + R) | 32 | BLAKE3 of the preceding bytes in this index |

Validate exact length, magic, version, constants, reserved value, counts derived from signed lengths and closing hash. Reject trailing bytes, overlapping ranges, overflow, huge counts inconsistent with the seal and short reads. Validate the signed SHA-256 of the complete index before trusting any block hash. Use an authenticated, stable read handle or verified private snapshot. Revalidate before mutation if continuity is uncertain. A 1 TiB aligned payload has a 563,740,744-byte index. Stream its validation and page only the current window.

## Sealing procedure

1. Resolve the exact source and file list. Capture upstream evidence. Compute an independent incoming or local-source digest even without a publisher checksum. With concurrent ranges retain ordered per-range digests. Persist checkpoints only after syncing the covered data.
2. Close or flush staged writers, sync and request cache eviction where supported. Reopen and read staged bytes in canonical order. In one ordered pass calculate unpadded file SHA-256, Git hashes where relevant, received-range comparisons, padded block hashes and repair data. File hashes always exclude synthetic padding.
3. For each window create `ReedSolomonEncoder::new(k, m, BLOCK)`. Feed each padded slice once with `add_original_shard`. Iterate `encode()?.recovery_iter()` in returned order. Stream recovery bytes and their hashes to separate temporary sinks. Keep the data hash section separate so recovery hashes never interleave with data hashes. Assemble the header, both hash sections and footer and compute whole-file SHA-256 values. Use fsx wrappers for all sinks.
4. Fail if actual sizes, input digests or publisher evidence disagree. Invalidate only the affected staged file and dependent coding checkpoints. Retry a remote mismatch once from the same approved version. Remove proven-invalid temporary data only under the stated replacement policy in the approved plan, otherwise retain it apart. On repeated mismatch stop and preserve verified work. Never treat a changed local source as the approved version.
5. Write SHA256SUMS, both indexes, recovery bytes, signed model record, signature backups and generated README.txt with source, usage, licence evidence, limitations and verification steps. Verify staged artifacts against their expected digests after durable writes. Promote only a complete model via fsx. Record the read-back check time and baseline lengths/modified times. Emit typed progress.

## Full check and repair

The atomic refusal guarantee applies to the whole selected model. A check that discovers unrepairable damage in preflight must change zero sealed bytes. This is distinct from a hardware fault after approved repair writes have begun. Such interruptions must be detectable and safe to resume. Never promise transactional rollback of in-place device writes.

### Phase A • Authenticate and assess without changing the model

1. Verify vault trust, primary record and signature against exact bytes. Try authenticated copies or an independent recovery record if unreadable. Report any readable primary that fails verification as altered. Do not silently clear a trust conflict. Require explicit resolution against independent evidence before repair. Unknown/missing authentication blocks automatic mutation.
2. Recreate canonical SHA256SUMS from trusted file records and compare content ID, remembered identities and on-drive list. Validate each index copy separately. One valid copy is enough to diagnose. If both fail, verify every file against signed lengths and SHA-256 before rebuilding. A trusted external index with matching signed digest is also acceptable. With neither valid index nor healthy files, refuse local block repair.
3. Compare actual directory membership, lengths and object types. Detect missing empty files, short files, extra bytes and unexpected entries. A long file can have perfect block hashes. Read only the recorded prefix. Treat missing or truncated blocks as erasures, including partial final blocks. Distinguish permission denied, lost device and real I/O errors. Access failures do not justify writing zeroes. On media errors prefer a rescue onto another healthy disk and advise replacing the failing drive.
4. Stream all windows including all recovery blocks regardless of data health. Recompute padded block hashes, complete file SHA-256 and recovery SHA-256 where readable. Verify recovery length. Relevant outcomes include intact, repair-data-only damage, repairable data, missing metadata, identity conflict, unreadable and unrecoverable. An unexplained whole-file mismatch with matching blocks is an integrity conflict. Stop.
5. Record bad data indices, good recovery positions and length corrections for each window. Bound working memory by streaming damage descriptors to private operation state when authorised, or repeat the scan if storage is disallowed. If any window exceeds its budget, do not begin in-place repair. Identify affected paths, exact deficit and matching copies. Offer multi-copy rescue or an approved download of the exact original bytes. Never contact a source automatically.

### Phase B • Apply only a verified plan

- Lock the target and revalidate approved identities, file observations, affected blocks, recovery evidence and space. A changed plan requires new approval. Do not modify an untrusted or read-only source. Abort on conflicts or a new unexpected fault.
- Bind repair and permanent tail removal to the reviewed plan ID. Recheck the private profile lock, host, selected vault, model directory and local pin during application. Keep the scan incomplete until the completion journal entry succeeds.
- Re-read affected windows, streaming intact shards into the default decoder using their zero-based within-window indices. The approved bounded implementation uses `ReedSolomonDecoder::new(k, m, 8192)` in eight consecutive rounds per window, equivalent to one 65,536-byte shard per position. Validate the complete padded block before each slice, reject changes in usable positions between rounds and concatenate each restored original in order before verifying its complete digest. The block size, encoder and stored bytes remain unchanged. Call `add_original_shard(i, bytes)` for known originals and `add_recovery_shard(j, bytes)` for intact repair shards. Supply at least k distinct usable shards. Use `decode()?.restored_original(i)` for each missing original. Convert every library failure or missing result to a typed error.
- Verify every restored padded BLAKE3 against the trusted index. Prepare the complete affected window before writing. Keep only necessary buffers. Through fsx write only damaged ranges at the recorded offsets without truncating healthy data. Trim synthetic padding. Create missing regular files safely, including zero-length files. Restore exact recorded lengths. A long file requires explicit disclosure before discarding its unexpected tail. Offer export of that tail. Treat irreversible disposal as Permanent. Sync and re-read all repaired files for full SHA-256.
- Rebuild damaged recovery or metadata from verified healthy data. Before substitution require the signed output digests to match. Preserve valid copies during replacement. If rebuild space is lacking report degraded protection and offer a separate target. Never rewrite the signed record with new hash values.
- Finish with a complete verification of all required evidence and changed data, then record state and journal. Exit 0 only after success. A repaired media read error remains a drive warning. If unsuccessful preserve evidence, mark incomplete, report with exit 6 for unresolved damage and explain recovery.

### Resuming and inspection

For an approved check store progress after each complete window in mutable state with operation ID, signed record and index digests, volume/file identities, lengths, observed timestamps, scan generation, verified windows, fault summary and UTC time. Within seven days resume from a checkpoint only if continuity is defensible. Recheck any uncertain earlier work, including same-size changes with restored timestamps. Recompute full SHA-256 when the earlier stream cannot be trusted. Without a reliable snapshot, re-read before claiming a new full pass. Never save hash contexts as an undocumented portable dependency.

`check --quick` inspects presence, length and baseline modified time. Label it a quick inspection. Missing baselines are unknown. It cannot refresh full-check dates. `check --no-repair` performs a full non-mutating inspection. Neither writes to the vault, journal or user state. Read-only drives default to inspection. Report unresolved damage with exit 6 even where repair would be possible.

## Recover from several damaged copies

Managed saves and copies carry the current scan through publication. After an interruption, scan again before using a staged folder. Require exact private output membership before promotion, after the visible scan and in the guard that commits a new local pin. A previous receipt alone cannot authorise the contents of a folder.

Before promoting a standalone restore, bind the full scan to the exact staged file observations. Require the standard archive instructions, all metadata and repair files, only directories leading to approved files, and private non-executable data with mode 0600. Repeat the scan and membership checks at the final location. Supplying copies do not inherit these destination permission requirements.

During a new save, staged copy or standalone restore, each parity or index stream checks its file identity, permissions, length and transaction guard before the first write, at intervals of at most 8 MiB per stream and before finishing. The three streams share the remaining logical byte count for parity and both indexes. Each check requires room for that balance and the 2 GiB reserve. The initial estimate also includes scratch and metadata. Read back the duplicate index and compare it with the encoder digest for new saves or the signed reference for existing seals.

Standalone restore budgets one destination allocation unit per distinct directory, rounds each payload file and the intent separately, and includes three index allocations, recovery data and a 64 MiB allowance. Keep a further 2 GiB reserve outside the displayed peak. Recheck the allocation unit and capacity after source scans and before publishing intent, accounting for the synced receipt. Before each payload patch check the remaining logical payload bytes plus the rebuild budget and reserve. Check the rebuild budget again before reconstruction of repair files and the reserve at publication. These observations cannot reserve space against concurrent writers.

For standalone restoration, bind the source, evidence, donors and destination parent to the selected paths. Keep the evidence folder outside the source and all donor folders. Do not put a supplying copy inside the evidence folder either. Check ancestry during preflight and at each location check through publication. Separate folders alone do not establish physical independence or prove the signer’s identity. Reopen the destination parent before staged payload writes. Recheck donor metadata, indexes and payload observations before the exclusive rename. Confirm the saved folder has the staged identity, scan it in full and recheck the named locations before reporting success. Leave interrupted staging untouched.

Expose `reliquary check <model> --from <vault> --restore-to <healthy-vault>` with repeatable --from. This is a Costly change. Keep the source and donors read-only. Use an existing distinct destination vault or guide the user through a separately approved vault create. Reject aliases and warn if independence cannot be verified. A failing source requires a physically independent target. Use a resumable staged output and preserve the original seal.

1. Authorise against one trusted reference record. Require matching content ID, ordered paths, lengths and codec geometry. Verify donor bytes against the reference index at their exact positions. Never trust a donor's self-reported health. Resolve trust conflicts separately.
2. For each window let b be bad original blocks and g usable distinct recovery positions. The minimum additional distinct data blocks required is max(0, b − g). Matching verified replacement recovery positions can also increase g. Count duplicates once. Prefer locally available verified blocks with low read cost. Stop fetching replacements once enough exist.
3. Use decoder indices from the reference, verify results, copy known-good bytes into the new folder, recreate missing repair material and verify all complete file hashes and signed metadata. Preserve original identity via the copy acceptance policy. Report bytes read by source, donor payload separately, reconstructed blocks and verification results.
4. If evidence is insufficient, report which windows still need data. Never publish a partial rescue. Keep resumable staging only under the approved job. No source writes on success or failure. See ACCEPTANCE.md for the 192 KiB case.

## Recovery destination checks

Recovery record and extra-byte exports use the same ancestor checks as standalone restore. Check remembered vault paths using the local catalogue without opening disconnected drives. Revalidate the held and named parent before staging, before each member, at intervals of at most 8 MiB within long copies and around publication. Keep interrupted staging separate from the requested result. Never put an export inside an existing extra-byte folder marked by `tails.json`.

Both interfaces inspect the held destination parent and its ancestors before approval and during restore through the final check. Reject vault markers, model records, backup seal or repair material, profile markers and recognizable recovery exports. Check names without following links to possible records. The desktop also excludes remembered vault paths. Standalone recovery must work without a catalogue or profile. It cannot identify a tree stripped of every marker or detect changes that disappear between checks. If a check fails, preserve the intent and any staged data for inspection.

## Golden vectors

The adjacent repair-vectors.json is normative. It includes the file hashes and content IDs in addition to both original binary-format vectors. A .gguf filename in these fixtures is synthetic random data for codec testing only. It must never enter an engine.

```rust
fn fixture_chunk(state: &mut u64) -> [u8; 8] {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *state = x;
    x.to_le_bytes()
}
```

Reset state to the specified unsigned seed per file. Append successive eight-byte chunks, cutting the last to the exact length. Use wrapping 64-bit semantics. Both binary digests below are BLAKE3 of the entire emitted file including the footer where present.

| Vector | Files as name, seed, byte length | Data / windows / recovery | Index bytes |
| --- | --- | --- | --- |
| 1 | a.bin 1 200000, b.json 2 17, c.empty 3 0, d.bin 4 196608 | 8 / 1 / 2 | 392 |
| 2 | model.gguf 5 314572800 | 4800 / 2 / 241 | 161384 |

```text
1 recovery 9e07ab161727c0c7f57ca91b63b949f0e9acdc35af4fc293a90d315ed38e3bc9
1 index    3e921a0b950d776625b7278534d15e0eba4120d29b25ef3694544bfc30d8f6c3
2 recovery cfbd1d12a0d1f9420a151faa73a6c9d1c608fb15ceee3740e201830a00c4d57d
2 index    ea4826a766baa324de7ae31d335ba06f061c42bd83fd30cf91112d9499051825
```

The supplied 1.0 prototype's reported throughput of 0.6–0.9 GB/s per core is context only. Measure actual encoding, damaged-window decoding, durable I/O and peak memory separately. The reference behaviour above replaces the prototype's unchecked indexing and whole-window buffering. Never modify golden digests to accommodate an implementation failure.
