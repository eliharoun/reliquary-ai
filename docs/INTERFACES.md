# Shared actions and user interfaces

## Action boundary

Register one typed action per operation. Use these signatures as the behavioural contract. Add an explicit direct read path for Look, with no fake approval token. Async registration may use erased wrappers generated from the same typed definitions.

```rust
pub trait Action {
    type Input: DeserializeOwned + JsonSchema;
    type Output: Serialize + JsonSchema;
    const ID: &'static str;
    const EFFECT: Effect;
    async fn plan(&self, cx: &Context, input: Self::Input) -> Result<Plan, RlqError>;
    async fn apply(&self, cx: &Context, plan: Plan, approval: Approval,
                   events: EventSink) -> Result<Self::Output, RlqError>;
}
pub enum Effect { Look, Change, Costly, Permanent }
```

Context contains authenticated caller, policy, selected vault handles, clock, filesystem and network capabilities, settings snapshot, cancellation and bounded event delivery. EFFECT is the maximum mutation/cost class. Each invocation derives its actual effect and independent flags for source network, local listener, program execution, sending private context, changing trust and permanent loss. A read label cannot grant these capabilities. Make network-free local inspection the default. Do not let clients provide their own principal, level, approval or byte counts.

## Plans and approval

1. Resolve only requested resources without mutation. Planning never creates a key, lock, vault, settings, catalogue or staged job. A Look action returns its result directly. For a new vault bind to the verified volume, existing parent and intended new directory. Under a parent-scoped creation lock, create exclusively and establish its vault ID. An explicit remote search is a network-capable read. An inspection that discovers a needed repair may offer a separate change plan.
2. Plan fields include version, unique plan_id, created_at, expires_at (30 minutes), action, typed inputs, caller, resolved immutable source identities, exact sorted file list and hashes, destination vault ID, volume and location, baseline state, action flags, effect, download, copy, peak and final disk bytes, remaining free space, repair allowance, licence, exclusions, warnings, plain summary and plan_hash. Include physical-device and last-copy evidence for destructive operations. Never hash display text as the authoritative effect.
3. Use deterministic versioned encoding for approved semantics. For example, compact UTF-8 JSON with recursively sorted object keys, sorted sets, no floats, no duplicate fields and no unknown execution fields. SHA-256 covers every effect-bearing value including material limits, policy and trust. Exclude presentation, live free-space readouts and the hash field. Check available space again separately. Bind plan ID, requester and expiry to the approval. A public digest alone is not authorisation.
4. Approval is created by a trusted interface after policy validation. Under exclusive destination lock reconstruct execution from typed inputs and pinned identities. Validate hash, caller, policy generation, trust, expiry, device, budgets, dependencies and file observations. On mismatch refuse the old approval and show a new plan. A job can continue after starting within its valid window. A paused job needs renewed approval before new work. Never silently substitute latest.
5. Record intent and operation ID before mutation. Concurrent apply of one plan can yield only one job. Replay returns the existing result or a refusal. Recovery must be idempotent across crashes. Do not consume approval on a failed preflight in a way that loses staging.
6. Started, bytes_done, file_done, checking, repairing, warning and finished events include an operation ID, monotonically increasing sequence, optional file reference, completed and total bytes and a message key. Keep terminal progress separate from results. Guarantee a final result for every normally terminated invocation.

For Unix vault action plans, the private context digest covers the selected paths, profile directory identity and local host ID when present. If the profile is absent, bind its parent directory and absence instead. Require an exclusive create for a new directory or host ID. Verify the active profile under lock, after any approval callback and before saving the catalogue. Reject older path-only approvals. An interrupted first download can offer a new preview bound to the initialized profile after checking its receipt. Recheck the binding before resolving a retry source.

| Caller | Approval |
| --- | --- |
| Human terminal | Show plan first. Default yes for ordinary Change and Costly. Default no for Permanent. Require typed target confirmation for permanent deletion. Trust changes, surprise loss or external disclosure require active human choice. |
| Menu | Same approved plan and consequences on a confirmation screen. Use typed confirmation only where necessary. |
| Script | No prompt. Omitted --yes returns the plan and exits 4. --yes accepts current Change or Costly. Permanent additionally requires --permanently. Reject incomplete or ambiguous target selections. |
| Exact script replay | --dry-run prints a plan without applying. `--apply-plan <path> --yes` accepts the previously inspected structured plan from a user-controlled file. Rebuild and validate independently. Require the same permanent flags. No execution of text or paths from an untrusted plan without destination validation. |
| Agent | Stage 4 policy only. CLI flags or tool parameters cannot confer human approval in an agent context. |

An explicit --dry-run succeeds with 0. Support piping the JSON plan data or whole response to --apply-plan. Never trust an uploaded file as proof of prior approval. Operation receipts are local and protected. If an agent also has unrestricted shell access outside this service, describe the sandbox requirement. An MCP permission level cannot constrain independent OS access.

## Command surface

Expose only working stages. Preserve the command order below for everyday help, displaying other verbs under “More commands”. Both binary names invoke identical dispatch. Every noninteractive action supports --json, --plain, --details, --vault and --offline. Meaningful changes also support --dry-run, --yes and exact replay. Interpret angle brackets as parameters and square brackets as optional. Validate unsafe combinations before effects.

| Stage | Everyday command | Action and effect |
| --- | --- | --- |
| 1 | `save <name-or-source> [--revision <ref>] [--variant <label>] [--include <glob>] [--exclude <glob>]` | search is a requested read. save is Costly. Ambiguous noninteractive requests return choices with no transfer. |
| 1 | `list [model] --verify-backup <vault-id>` | CLI Look. `backup.verify` checks current seals and requires signed destination acceptance at matching locations in the source and one to eight explicitly selected registered vaults without updating history. Repeat the option once per distinct backup. Keep the first result at the original fields and any others in `additional_backups` in request order. `copy_counts` groups selected model IDs by content, counts each verified vault once and reports the largest subset with pairwise confirmation. The source counts only when verified. A count below two is at risk. `goal_shortfall` is null without a configured goal and otherwise the nonnegative difference between that goal and the independent count. Exit 0 for all pairs verified, 6 with the report in `error.inspection` for incomplete pairs. A goal shortfall alone does not change the exit code. Selection or identity changes can abort the scan. Negative shared-storage findings never establish independence. On macOS, independence_confirmed requires matching observations before and after inspection of separate internal Apple Fabric and external physical USB disks, each with one direct APFS store for the selected volume. On Linux the check requires a direct PCIe NVMe and USB storage pair on ext or kernel exFAT, stable device numbers and disk sequences, distinct world-wide identifiers and matching driver evidence. On either platform the original directories must match. Model integrity is reported separately. This observation expires with the report. |
| 1 | `list [model]` | Local Look, including disconnected drives, recent checks, needs and priority. Connected selections with unconfirmed models show `unconfirmed_fingerprint` and omit publisher evidence for those models. |
| 1 | `check [model] [--quick or --no-repair]` | No-write inspection for these flags. A full read without a local pin returns exit 4 `IDENTITY_UNCONFIRMED` for matching files. The inspection includes `integrity_matches`, `fingerprint`, `record_sha256` and `vault_id`. Only confirmed intact seals return `intact: true`. Conflicting replicas with a valid surviving signed record return exit 6 `ALTERED`. A storage error during inspection returns CHECK_INCOMPLETE. Local messages distinguish device I/O, device unavailability, access denial and read-only filesystems when the operating system identifies them. Quick results and historical checks expose `status`. A recorded fault without a superseding pass yields `unresolved_fault` and a quick check exits 6 with `CHECK_INCOMPLETE`. Historical `recent` describes a pass within 180 days and makes no claim about current files. Reject --quick combined with recovery. Default proposes or executes approved Change for full check, checkpoints and verified repairs. Never assumes approval to contact a source. |
| 1 | `copy <drive> [--model <id>]` | Costly, incremental verified backup. Default is the current vault's sealed models. Show selection, destination and skips. |
| 2 | `fit [model] --probe-nvidia SHA256 [--nvidia-device ID --device-memory TYPE]` | Linux CLI only. Costly with execution and explicit confirmation. List validated device memory and optionally estimate fit using a single dedicated or integrated device. See RUNTIME.md for required system trust and restrictions. |
| 2 | `fit --list-devices-stdin` | Read the complete listing without opening a vault or running a program. Return only IDs and total and free memory per row. |
| 2 | `fit [model] [--context <tokens>] [--on <description> [--device-stdin <id>]]` | Local or hypothetical capacity estimate. Use `--device-stdin <id> --device-memory <type>` without `--on` to combine detected system memory with a supplied row. The result includes `supplied_device`. Supplied device listings are hypothetical and read-only. Any executable probe needs execution capability. |
| 2 | `run <model> [--engine <name>] [--no-history] [--browser]` | Local runtime execution. Account for cache, state and optional history writes. Interactive --browser currently requires a verified loaded Ollama import with --provider-folder and --provider-item. |
| 2 | `serve <model> [--port <n>]` | Change plus program and local listener. Stage 4 adds --for. Stage 5 adds explicitly approved --share. |
| 4 | `compare <tasks.yaml> [--blind] [--repeat <n>]` | Costly execution with local reports. |
| 2 | `import-ollama MODEL --provider-folder PATH` | CLI-only costly import to the approved local service. Preview separately. Applying discloses the weights, runs the verified CLI and can leave provider files. |
| 1 | `add <folder> or add --discover` | Costly import or local inventory Look. Selection may specify --source ollama, lmstudio, hf_cache or folder. |
| 1 | `remove <model> [--now]` | Change to trash or Permanent. Warn on last checked independent copy. |
| 4 | `ask <request> [--with <brain>]` | Typed action loop, each effect independently authorised. |

| Stage | More commands and extensions |
| --- | --- |
| 1 | `vault create <path> [--name <label>], vault list, vault forget <id>, vault register <path>`. Forget drops catalogue association only and preserves security pins unless separately confirmed. |
| 1 | `undo, log, settings [get or set], settings set priority <model> <normal-or-high>, trash list, trash empty [--model <id>]`. Deletion is Permanent. Plans that move or delete models include `removal_history` when another registered vault remembers the same content. Each row binds content, vault and model IDs, last sighting and check dates in Unix seconds, status, interruption and prior same-volume evidence. Rows use private records only. A changed row requires new approval. |
| 1 | `recovery discard-tails MODEL_ID` | CLI only, Permanent. Requires the exact ID, pinned identity, complete seal, no extra payload files, verified SHA-256 for every retained prefix and separate review of every suffix. Locks all affected files before changes. Revalidates both regions on each locked descriptor. Syncs and verifies the complete model before recording success. The journal uses discard_tails and the model ID. A scan remains incomplete through journal completion. No rollback across files. |
| 1 | `recovery export-tails MODEL --to NEW_FOLDER` | CLI only, Costly, local disclosure. Full inspection exposes `long_files`. Review the digest and size of each untrusted suffix beyond signed payload, recovery, index and checksum lengths. Apply requires a confirmed identity, unchanged sources and a new private destination outside the vault and local profile. Output includes numbered binary files and `tails.json` with relative paths, offsets, sizes and SHA-256. No source changes or implicit disposal. |
| 1 | `rlq-recover verify MODEL_FOLDER --evidence FOLDER` and `rlq-recover restore MODEL_FOLDER --evidence FOLDER --to NEW_FOLDER` | Both accept an optional `--identity-sha256 HASH` from independent custody. Verification reports the observed digest, local `index_valid` pair, `external_index` use and `differing_files`. Without a verified index, `damaged_blocks` and `deficit` are null. Restore can use a matching donor index. With no authenticated index anywhere it requires intact whole files and regenerates repair data against the signed digests. Malformed hashes return 2 and mismatches return 6. Restore binds the exact identity bytes, vault ID and directory identities for evidence, source, donors and destination parent. Repeat any supplied hash at apply. Earlier plans require fresh review. No local catalogue trust is created. |
| 1 | `recovery adopt <model-id> --evidence <folder> --identity-sha256 <hash>` | CLI Change with explicit trust confirmation. The digest of the exact identity.json bytes must come from independent custody and cover the vault descriptor digest. Requires a complete intact seal and matching acceptance if present. Binds the supplied command, vault, evidence directory, selected record, inventory and local destination. Writes a local pin and registration only, plus normal approval records. A plan alone cannot supply the trust reference. |
| 1 | `check <model> --from <vault> --restore-to <vault>` | For a new destination copy, preflight counts distinct positions per window. A known shortage returns exit 6 with `DAMAGED` and total `error.deficit` before approval. Each `error.deficit_windows` entry identifies the zero-based `window` and the additional distinct `blocks` needed after considering donors. Standalone restore uses the same fields. The source may lack a redundant record, signature or checksum list. At least one record and signature must verify together against the local pin. Any conflicting seal member or readable mismatched checksum list blocks new assembly. Regenerate missing checksums from the signed manifest only at the destination. Plans bind donor vault descriptors, directories, signed records, metadata and payload stamps. Plans from before this binding require a new preview when using donors. Successful single-copy assembly reports `source_bytes`, `donor_bytes` and `reconstructed_blocks`. Read counts include data and recovery blocks, including repeated reads, and exclude diagnostic and verification scans. |
| 1 | `recovery export <model> --to <folder> [--with-index], recovery verify <folder>`. Export uses a separate approved write. Plans bind `evidence_storage` (same_volume, shared_backing or unconfirmed) and the verified acceptance statement if present. Older plans require fresh review. New exports record an unsigned file inventory in identity.json for read-back and accidental loss checks. The signature checks remain mandatory. Export and verification return `identity_sha256`. New identity files include `vault_descriptor_sha256`. Legacy evidence without these additions remains readable. |
| 2 | `engines clear-cache VERSION TARGET --verify-key KEY [--finish-removal]` | CLI only. Both forms need permanent approval. The optional flag selects only the reviewed remainder of a retired private cache. Show the destination, exact surviving file list in JSON, file count and consequence. Never infer approval from an earlier deletion. |
| 2 | `engines list, engines fetch VERSION --from RECORDS --to FOLDER --verify-key KEY [--target TARGET \| --all] [--resume-from PARTIAL], engines add [--all], engines remove <version>, open, check --drill`. Runtime removal follows permanent protection. |
| 3 | `save --plan <size> --for <uses>, save --later <model>, check --sources, pack export <file>, pack save <file>, shrink <model> [--on <hardware>] [--context <tokens>] [--check-output <folder> --dry-run], engines add convert-kit, save --limit <rate> --between <time-range>` |
| 4 | `approve <plan-id>, mcp [--level look or save or full], mcp --install <client>, serve <model> --for <client>` |
| 5 | `pair <code>, pair list, pair revoke <id>, plugin install <path>, plugin list, plugin remove <id>, compress <model>, unpack <model>`. Pairing secrets must have a private interactive input option. |

Use stable model IDs when names collide. Support an exact ID in every model selector. Refuse ambiguous writes. List candidate IDs and safe next commands. Use --plan only for Stage 3 space planning. Avoid interpreting provisional selections as approvals.

## Terminal and dashboard

- With a TTY and no arguments open the keyboard menu. First use asks where to keep models and whether to save now. List volumes with free space and recommend a suitable external drive. First-use USB suggestions require a supported writable filesystem and estimated free space above the reserve. Use the largest eligible candidate among the examined volumes. Linux checks the kernel USB ancestry. macOS checks the physical inventory, mount and permissions with a shared two-second deadline for diskutil. If no candidate qualifies, show the uncertainty. Never select automatically or count this as backup evidence. Use a combined creation preview and approval if needed. At most three onboarding questions. Never force a download, email, account or model scan. With no TTY show usage or structured guidance without blocking.
- Opening an existing vault shows needs first, including last copy, failed checks, missing components, stale evidence, resumes and low space. Inventory is local and lightweight. Group by distinct content ID. Use a single primary health category in order of severity. Show independent badges for publisher evidence, run readiness, priority and offline location. Every warning points at an action.
- For example, “Qwen has one checked copy on Travel. If this drive fails, you could lose it. Connect Archive to make a second copy.” Offer “Make a backup”, “Check and repair”, “Review unfinished saves” and “View models” as appropriate. No scans of entire drives, unrequested network calls or surprise writes on open.
- Menu entries include Save a model, My models, Check and repair, Copy to another drive, Settings and Help. Add Chat in Stage 2 and Ask in Stage 4. Include approved local discovery under Save. Show equivalent commands. Use arrows, Enter and an obvious cancel action. Preserve screen-reader operation and focus.
- In a save plan show maker, uploader, selection, relevant uses, licence sentence, source verification coverage, missing assets, itemised space, approved target and whether the machine is likely to fit. Separate “Can store” from “Expected to run” and “Tested offline”. Never infer measured speed or accuracy from a label.
- Default to plain, short Canadian or British English at 80 columns. Use decimal GB and MB for public drive sizes. Preserve exact bytes in JSON and label binary units accurately. Respect NO_COLOR and --plain. No colour-only state, redraws, spinners or control escapes for plain, non-terminal or JSON output. Use “repair data”, “graphics memory”, “how much text it can keep in mind” and “this file differs from the published copy”. Use “compressed” with a qualified quality trade-off, never a guaranteed loss.
- Config priority is explicit flags, environment, running program's containing vault, configured default, only known connected vault, then an interactive selection or structured ambiguity. Apply the last three selection steps to vault choice only. RELIQUARY_VAULT, RELIQUARY_HOME, RELIQUARY_OFFLINE=1, HF_TOKEN and HF_ENDPOINT override config. Offline is a hard deny for external traffic. Never let a per-action fallback undo it. Config supports default vault, language, source-check opt-in, history, port, agent limits and local priorities as their stages ship.

## Stable results

One JSON object on stdout, typed progress as JSON Lines on stderr, no prompts, no terminal controls. Include parse and validation failures. Preserve this convention for command setup and teardown. Streaming protocol modes MCP and gateway use their own transports, never inject human or CLI envelopes into a protocol stream. For run --json return one final response for a bounded supplied prompt. Disable interactive modes in JSON unless a separate documented protocol is selected. Detach long-running JSON serve jobs safely and return a job receipt without leaking keys.

```json
{"ok":true,"action":"list","schema":1,"data":{"models":[]},"warnings":[]}
```

```json
{"ok":false,"action":"save","schema":1,"error":{"code":"NOT_ENOUGH_SPACE","message":"There is too little space on this drive.","safe":"Your saved models are unchanged.","needed_bytes":23205000000,"free_bytes":9000000000,"next":["reliquary vault list"]},"warnings":[]}
```

Generate input, output, plan, event and error schemas from the action types into docs/schema/. Use stable string IDs and explicit units. Success includes typed data. Failure includes error.code, message, safe, next and applicable details including needed/free bytes, affected files, phase, retryability, choices or plan. NEEDS_APPROVAL includes the exact plan. New optional fields are allowed within schema 1. Removal, changed meaning, tighter enum contracts or type changes require migration and a new major schema. Compare generated schemas with committed baselines and old response fixtures.

| Exit | Representative stable code | Meaning |
| --- | --- | --- |
| 0 | OK | Completed or fully repaired. A requested quick check states its limits. |
| 1 | `INTERNAL_ERROR` | Unexpected failure, safe state and next step required |
| 2 | `INVALID_INPUT` | Invalid invocation or unsupported option |
| 3 | `NOT_FOUND` | Model, drive, item or local reference missing |
| 4 | `NEEDS_APPROVAL, PLAN_CHANGED, PLAN_EXPIRED` | Approval, exact selection, trust confirmation or replan required |
| 5 | `SOURCE_UNAVAILABLE, TRANSFER_PAUSED` | Source or transfer failed. Preserve resumable work. |
| 6 | DAMAGED, ALTERED, CHECK_INCOMPLETE, DRILL_FAILED | Damage, failed authenticity, unreliable check or required offline proof failure |
| 7 | DOES_NOT_FIT | Requested execution exceeds machine capacity |
| 8 | NOT_ENOUGH_SPACE | Space or filesystem file-size limit |
| 9 | VAULT_BUSY | Writer lock held. Report anonymised owner and start time. |
| 10 | SOURCE_RESTRICTED | Access requirement, terms or identity restriction |
| 130 | CANCELLED | User interruption |

On Unix, a contended vault writer can report `error.owner` (a 16-character hexadecimal pseudonym for this acquisition) and `error.started_at` (UTC). Both fields describe the last stable record observed during contention. Treat them as untrusted hints. The file can still show the previous writer briefly during a handoff. Never use this information to signal a process or take ownership. Omit both fields for unreadable, changing or malformed records and for private profile locks. Keep exit 9 in each case.

For batch checks include every model and any unexamined items. If any required verification fails return 6 even when other models pass. For multiple failures return the principal blocking reason and include the rest in data or error details. Never return success for a partially completed request.

### Family previews and combined saves

A bare `save NAME` is an anonymous metadata lookup that works before storage setup. For curated aliases the search result contains an ordered chat and original pair, their individual revisions, uploaders, makers, selected bytes and licences. The family field reports the combined download and any additional image bytes. Use `--variant chat`, `--variant original`, `--variant both` or the supported `--variant images` refinement. Family plans use the ordered pack_items array for exact per-source evidence and totals. Each entry must independently pass verification before sealing. Successful model_ids follow request order. On a later failure the CLI preserves the failure status and reports sealed public references and whether the selection is incomplete. Review the catalogue before approving a retry.
