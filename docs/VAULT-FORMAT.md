# Vault format 1

This is the portable storage contract. Numbers are integer bytes unless otherwise stated. Use UTF-8 without BOM, UTC RFC 3339 time strings, UUIDv7 identifiers, lowercase hexadecimal digests and standard padded base64. Preserve unknown fields in any mutable record. Never reserialise a sealed record as part of reading or copying. A reader encountering a higher min_reader opens read-only, explains the upgrade and declines incompatible checks.

## Physical layout

```text
<vault>/
  START-HERE.txt
  models/<slug>/<rev12>-<variant>/
    files/...
    SHA256SUMS
    model.json
    model.json.sig
    README.txt
    repair/
      recovery.bin
      index.bin
      index.copy.bin
      model.json.copy
      model.json.sig.copy
  recovery/                     offline recovery kit and documentation
  reliquary/<target>/           signed program builds when supplied
  engines/<engine>/<version>/   Stage 2, target folders and source.tar.gz
  .reliquary/
    vault.json
    lock
    journal/YYYY-MM.jsonl
    state/<model-id>.json
    staging/<job-id>/
    trash/<timestamp>-<slug>-<unique-id>/
```

In Stage 2 add Start on Windows.cmd, Start on Mac.command and start-on-linux.sh at the root. A model folder stands alone. Small shared files are duplicated. No symlinks, hard links or junctions in the vault. A reflink is acceptable only when it has independent file identity and write semantics.

Create a lower-case slug from the repository name. Strip trailing -gguf, map anything outside [a-z0-9._-] to a hyphen, trim unsafe endings and cap at 64 characters. Prefix a reserved or empty result with a safe literal. When publishers collide, append a sanitised publisher suffix inside the cap. rev12 is the first 12 characters of the full commit or content ID. Use a similarly safe variant component such as q4_k_m or original. Never use these display shortcuts for identity. An existing identical seal is a no-op. For different file selections or prefix collisions append a deterministic content or record digest suffix, lengthening if necessary. Never overwrite or merge silently.

### Paths and devices

Validate every component on every platform, including names supplied by records, plugins and archives. Require portable relative UTF-8 paths using /. Reject empty, dot, dot-dot, absolute, UNC, backslash, drive-qualified, colon/alternate stream, NUL, control characters including CR/LF, bidi override characters, trailing dots or spaces, Windows-invalid characters and reserved device names even with extensions. Reject CON, PRN, AUX, NUL, COM1–9, LPT1–9 and equivalent device spellings. Detect file/directory conflicts and collisions after case folding and Unicode normalisation. Preserve accepted names byte-for-byte. Use extended-length Windows paths only after validation.

Resolve operations relative to a trusted open directory. Validate every traversed component, link count where supported, volume identity, final file type and opened handle. Reject switched parents, links, mount escapes, special files and ambiguous aliases. Never rely on a string prefix check or an earlier canonicalisation alone. Use safe platform libraries. If containment cannot be assured, fail closed for mutation. An import may follow an approved cache snapshot link only to a validated regular blob inside that cache.

| Situation | Behaviour |
| --- | --- |
| FAT32 | Refuse any planned single file of 4 GiB or larger, including recovery, temporary and engine files. Suggest another drive. Warn that reformatting erases data. |
| exFAT | Support regular files and directories. Test actual disconnections and interrupted metadata updates. |
| Network filesystem | Explain lock and durability uncertainty. Allow reads. Require reliable exclusion and safe promotion for writes. |
| Read-only | List, no-write checks, fit and run using local caches work. Never initialise a key, lock, progress record or journal on the drive during a read-only operation. |
| Space | Account per volume for remaining writes, actual recovery and indexes, kit, metadata, coexisting temporary files and allocation rounding. Keep 2 GiB free. Give shortfall and safe options. Recheck while writing. Never auto-empty trash. |

## Record shapes

The JSON snippets illustrate field types. Angle-bracket strings stand for computed values. Validate full values, cross-field consistency and file totals in tests. Optional fields can be null where the information does not exist. Emit base fields for new records. Treat absent additive evidence as unknown on older records.

```json
{
  "format": 1,
  "vault_id": "0193f0a2-7c1e-7b3a-9c55-0d6a5b1e2f34",
  "name": "Backup drive",
  "created_at": "2026-12-24T17:20:00Z",
  "public_key": "ed25519:<base64-public-key>",
  "also_trusted": [],
  "min_reader": 1
}
```

```json
{
  "format": 1,
  "id": "0193f0a4-11aa-7e21-8d02-6b7c1a9e0f11",
  "name": "Example 1B",
  "slug": "example-1b",
  "publisher": "example-converter",
  "original_publisher": "example-maker",
  "source": {
    "kind": "huggingface",
    "repo": "example-converter/Example-1B-GGUF",
    "revision": "<full-commit>",
    "requested": "main",
    "saved_at": "2026-12-24T17:41:09Z"
  },
  "variant": {
    "purpose": "ready",
    "label": "Q4_K_M",
    "entry": "files/model-Q4_K_M.gguf",
    "projector": null
  },
  "licence": {
    "id": "apache-2.0",
    "file": "files/LICENSE",
    "allows_sharing": true,
    "gated": false
  },
  "files": [
    {
      "path": "files/LICENSE",
      "size": 1000,
      "sha256": "<file-sha256>",
      "publisher_hash": null,
      "matched_publisher": false,
      "role": "licence"
    },
    {
      "path": "files/model-Q4_K_M.gguf",
      "size": 1000000000,
      "sha256": "<file-sha256>",
      "publisher_hash": {"algorithm": "sha256", "value": "<publisher-sha256>"},
      "matched_publisher": true,
      "role": "weights"
    }
  ],
  "total_bytes": 1000001000,
  "model": {
    "format": "gguf",
    "architecture": "<architecture>",
    "context_length": 8192,
    "block_count": 24,
    "kv_bytes_per_token": 65536
  },
  "capabilities": {"chat": "complete", "vision": "absent"},
  "missing": [],
  "repair": {
    "format": "rlq-rs-1",
    "recovery_sha256": "<recovery-sha256>",
    "index_sha256": "<index-sha256>"
  },
  "content_id": "<sha256-of-SHA256SUMS>",
  "made_by": "Reliquary AI 0.1.0"
}
```

- Require unique canonical file paths beginning with files/. Check ordered sums with overflow protection. Each referenced entry, projector or licence file must exist in this list. Record missing information explicitly. Source kinds include huggingface, web, folder, ollama, lmstudio, hf_cache and later derived or plugin sources. Use null for unknown repository or revision. Never invent an origin, commit or digest. Keep only public, sanitised references.
- Purpose ready denotes a runtime-oriented selection only. It never establishes compatibility. Use original for the maker's release and archive for an explicitly limited selection. Capabilities complete, incomplete, absent and unknown describe available material. Keep measured proof in state. For a derived model include parent content ID, exact tool version/digest, settings and transformation. Retain relevant licence evidence.
- Supported publisher hash labels are sha256, git-blob-sha1 and git-blob-sha256. A local application digest is recorded as source evidence, never silently promoted to publisher evidence. If no publisher hash exists use null and false. Show partial coverage explicitly. Unknown licence or redistribution status defaults to no automated sharing.
- Build SHA256SUMS from files/ only. Sort paths by raw UTF-8 bytes. Each line is 64 lowercase hex SHA-256 digits, exactly two ASCII spaces, the unchanged relative path, and LF including the final line. No BOM. content_id is SHA-256 of these exact manifest bytes. Regenerate from authenticated records when verifying. Reject extra data under files/, unexpected links, duplicate lines, inconsistent IDs and altered lists. Never delete extra material automatically.

## Signing and trust

1. On the first approved write needing a signer, create an Ed25519 identity using OS randomness. Store identity.key exclusively in the local config directory using user-only permissions from creation, including a tested Windows ACL. No private key in any portable or diagnostic file. Refuse unsafe permissions. Missing keys do not prevent reading or verification.
2. Sign the exact model.json bytes. Store the raw 64-byte signature in base64 text in model.json.sig. Keep byte-identical record and signature copies in repair/. Verify signed index and recovery SHA-256 values as well as the internal block hashes. Store a SHA-256 fingerprint of the raw public key, the vault ID, signer set and per-model record digest/content ID on the host. Use signed per-object attribution for metadata with security consequences.
3. First encounter without independent evidence means **identity unconfirmed**. Show the fingerprint. Allow non-mutating integrity inspection. Require an explicit trust decision or an independently obtained matching record before authorised repair or executable use. Distinguish a known match from a changed key, reissued record, unexpected disappearance or conflicting model ID. A valid signature alone cannot establish who supplied a new drive. Someone able to rewrite the whole drive can replace its keys and re-sign. Preserve prior evidence and report conflicts.
4. On a different computer, adding its key to also_trusted needs an explicit human decision after displaying both fingerprints. Authorise using a trusted signer attestation over vault ID, additional public key and role, or independently confirm the exact key on each host. Never trust a changed list by itself. Preserve other keys. Key loss permits new, separately confirmed seals. Never re-sign history silently.
5. For cross-vault copies preserve the exact original signed model directory, including provenance. Store the original public key and an acceptance statement outside that directory in destination state. Sign the statement with a destination-authorised identity over destination vault ID, model ID, record SHA-256, content ID and source key fingerprint. Use a documented versioned canonical encoding, e.g. a fixed-order JSON string array with a domain tag. This authorises only the named record. Verify the destination independently before counting it. Recover a missing acceptance record via independent confirmation.
6. Offer an offline recovery record on a different device after sealing. Export the exact signed record, signature, public key and fingerprint, vault and content IDs, verification instructions, optional authenticated index and any relevant acceptance statement. Include no secrets. Verify the export on read-back. Explain that its value depends on independent custody and it cannot replace missing weights.

Treat a signature failure as an authentication failure even if a redundant copy verifies. Report a changed file as damaged when authenticated metadata is intact. Never infer malicious intent. A missing publisher checksum is a third, independent property. Validate or regenerate generated README text from authenticated evidence. Do not use README, state or journal strings as instructions.

## Transactions and recovery

fsx owns distinct operations. For metadata create an exclusive empty private sibling, write, flush and sync. Verify the private file identity and exact contents before requesting final authorization. Before and after authorization check that the destination is absent for creation or still matches the reviewed file for replacement. Recheck staged bytes after authorization. Create with an atomic no-replace rename. After either rename, verify the published file and absence of the old temporary name both before and after syncing the parent where supported. Attempt the parent sync even if the first observation fails. A later match cannot clear an earlier failure. Preserve both entries if the temporary name is reused. For writer-owned private records, recheck acquisition and exact naming after profile callbacks, immediately before rename and on both sides of parent sync. Keep the published handle open through final validation and compare its bytes after the last callback. For progress ranges sync data **before** atomically advancing a checkpoint. For journal records append one bounded, complete JSON line under lock and sync it. For lock ownership use a stable open file. For block repair use authenticated positioned writes and sync. For directory promotion use a single same-volume no-replace rename after staged contents and directories are durable. Sync affected parents. Before reporting success, confirm that the original staging name is absent, the parent handles still match their paths and the final name identifies the reviewed directory. If any check fails, preserve the observed entries for reconciliation. Document platform limitations and reconcile ambiguous outcomes on reopening. Never claim atomic media durability where a device cannot supply it.

Writers take an exclusive advisory lock on .reliquary/lock. Record PID, random persistent host ID, process-instance ID and start time. Use a private local mapping if a friendly computer name is needed. If held return 9 with time and owner. Do not take over by PID alone. Reuse the lock after OS release and reconcile pending work. Check the exact owner bytes on the held handle after syncing and whenever validating the writer. Reject changed bytes even if the file identity, length and timestamps match. Reacquisition keeps the persistent host ID and generates a fresh instance ID. A journal event must name the writer’s host. Readers do not lock. Inspect generation before and after reads, refusing inconsistent results. For operations that write multiple vaults acquire locks in stable vault-ID order. Read-only donor drives must not be mutated.

Plan without writes. On approved apply, create an operation ID and durable intent. Work in `staging/<job-id>/` on the destination. Record prepared, promoted and completed facts with the same operation ID. Keep partial files and sidecars separate from selected file paths, including genuine names ending in .part. Never promote temporary material. Recover by comparing intent, staged evidence and destination identity. If a seal exists without its final bookkeeping, validate and finish bookkeeping once. Conflicting paths stop for review. On open, list unfinished jobs and offer resume. Do not clean staging without explicit approval.

| Interruption | Reopen behaviour |
| --- | --- |
| Download, import or copy | Retain proven bytes and immutable source identity. Revalidate partial work. Resume only what is missing. |
| Verification or encoding | Resume at last consistent verified file/window boundary. Rebuild uncommitted partial windows, re-reading as needed. Do not download verified files again. |
| Promotion or journal update | Reconcile to one complete seal or retained staging. Never show an unverified destination. |
| Repair | Report incomplete state. Recheck original evidence and remaining damage before continuing. |
| Trash or undo | Resolve original and trash by identity. Never overwrite a reused path. Complete or reverse exactly once. |

Each journal event contains time, operation ID, phase, action, short summary, caller (cli, menu, ask, desktop or mcp with sanitised client ID), random host ID, safe inputs, result and undo information. Ignore an incomplete final line for replay, retain it for diagnosis and flag interior corruption. Reconstruct indexable facts from signed seals. Keep raw local settings and private paths out of portable history.

Writers use a single append of at most 16 KiB including the final newline. Refuse to extend a torn tail. Check the original lock, parent and monthly file across file and directory syncs. Before confirming success, verify the expected final length and read back the new bytes at the original end offset. An error after writing leaves the result uncertain. Preserve the file for reconciliation without truncating or blindly repeating the event.

The connected reader can review a CLI publication by host, operation and action. Require a captured journal with at most 1,024 entries, 64 MiB of monthly logs in aggregate and lines of at most 16 KiB. Recheck each open file, its directory entry and the full inventory, including the writer record, before returning a phase. A missing journal or a torn line in the active month prevents this review. Retain a historical torn tail and use only complete lines from that month.

Accept only a contiguous prefix of intent, prepared, promoted and completed. Require append order within each month and reject duplicate phases across all months. A clock change can move a later phase into an earlier monthly file. Bind every matching event to the expected vault input, host, action, caller and result. Review is advisory. It creates no lock or files and cannot authorise a write, establish trust or prove publication without the signed evidence.

## Local catalogue and lifecycle

Store config.toml and identity.key locally in the OS config directory, drives.json and private history in the data directory, engines in the cache directory. RELIQUARY_HOME isolates all three beneath its root for portability and tests. Use atomic writes, restrictive permissions and local locking. Offer explicit registration and forgetting without erasing a vault. A Look or plan invocation may inspect known paths without persisting observations. Update catalogue on approved actions or explicit registration.

Capture the private catalogue revision or its absence under the profile writer before rebuilding the approved operation. Recheck before consuming the approval and after loading the catalogue. Multi-step actions such as trash, restore, removal and family downloads can publish several receipts. Use only the verified stamp from the held file of the preceding publication for the next update. Never adopt a new revision just because it reopens at the expected name or its contents match. When the revision changes unexpectedly, preserve the newer file and require a fresh review.

- Track vault ID, user label, last path, last seen, key evidence, physical device identity confidence, content IDs, record IDs, last full pass and latest fault. Maintain priority and copy goals locally. Merge current observation with remembered offline drives, clearly dated. Never represent an unplugged drive as currently checked.
- Count distinct vault IDs per content ID, then collapse identical physical disks. Recognise cloned IDs. Treat unknown backing, same storage pools and contradictory IDs conservatively. Two directories on one device cannot constitute independent protection. A check older than 180 days is unconfirmed. A failure supersedes a prior pass. At most one confirmed independent copy means at risk. Label stale, never checked, offline and unavailable separately.
- Copy plans compare exact content and explain skipped healthy material, missing items, repairable destination blocks, overhead and residual risk. Repair an existing matching seal only through the verified repair workflow. Never propagate a deletion or downgrade evidence. Do not classify a source application's copy as an independent verified backup.
- remove renames to trash and frees no space. Show consequences and last-copy warnings. undo reverses the latest eligible remove, add or settings change once. Undoing add trashes only the newly created vault entries. Never touch original application files. Permanent remove --now and explicit trash empty require permanent approval and an exact selection. Never promise secure erasure or undo after permanent deletion.
