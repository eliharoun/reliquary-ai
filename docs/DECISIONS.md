# Decision log

Implementation baseline in specification 1.1, 24 December 2026. These are design choices. They carry no claim of release approval or measured results.

| ID | Decision | Why and consequence |
| --- | --- | --- |
| D01 | Display Reliquary-ai. Keep package and repository reliquary-ai, commands reliquary and rlq, identifiers and paths stable. | The owner renamed the product. Scripts keep short commands. Registry availability still needs checking. |
| D02 | First release stays Stage 1 with 16 public feature IDs. Incorporate the review as acceptance conditions. | The most important differentiator is an observable offline recovery. No extra roadmap phase. |
| D03 | Approve a specific typed plan, independently constrain networking, disclosure, execution and permanent effects. | A read label cannot let an agent run a program. Direct inspection and pure planning remain side-effect-free. |
| D04 | Separate completed transfer, authentic identity, publisher match, component completeness, physical protection and capability proof. | A saved model can be intact but lack its runner or projector. |
| D05 | Preserve the rlq-rs-1 layout, file checksums and both vectors. Stream indexes. Preflight every window before repair. | The last window can fail after earlier windows look recoverable. Large indexes can exceed the memory budget. |
| D06 | Reconstruct from multiple independently damaged copies into separate healthy storage. Retain original signed evidence. | Matching good blocks can supplement local recovery capacity. Never alter donors. |
| D07 | Add signature redundancy, optional off-drive evidence, model-scoped acceptance receipts and a standalone recovery kit before first release. | A rewritten drive cannot authenticate its own history. Third-party signature trust must never silently spread across a vault. |
| D08 | Give fsx separate durability protocols for locks, journals, staging, repair, metadata and promotion. Use random host IDs on shared media. | Replacing a live lock or rewriting full model files would violate safety. Computer names are private. |
| D09 | Resume only verified durable parts of the same representation. Independently hash incoming material even without publisher checksums. | A moving link, weak validator or damaged staging file must never become a trusted baseline. |
| D10 | Drive identity confidence and verified copy health take precedence over folder count. Add opt-in local discovery, priorities and incremental backup. | A cloned folder cannot justify deleting the last known healthy copy. |
| D11 | Offer an optional narrow usability preview in Stage 3. Keep full desktop in Stage 5. | Earlier user testing is valuable without displacing offline recovery and execution. |
| D12 | Require independent executable trust, scoped platform proof and measured isolation. | A generated reply, a blocked TCP call and a verified offline drill are different evidence. |
| D13 | Add explicit trash empty, exact plan replay and recovery subcommands under existing actions. | Provide necessary ways to finish workflows and avoid approval drift. |
| D14 | Keep auxiliary client and release details as version-tested adapter inputs. | External behaviour changes. A check-first item is pending until evidence is recorded. |

Append one row per material implementation choice with date, task, decision, alternatives considered, impact, evidence and any owner approval reference. Keep previous entries. Document a superseding decision instead of rewriting history.

## Implementation decisions

| ID and date | Task | Decision and alternatives | Impact and evidence |
| --- | --- | --- | --- |
| D15 2026-12-24 | 1.1 | Use a separate resolution probe instead of linking unused libraries. Keep full-graph checks including non-shipping targets. | STATUS records the rejected certificate package. No exception applied. |
| D16 2026-12-24 | 1.1 | Pin Rust 1.95.0. Use rustix for handle-relative exclusive creation and native no-replace rename with getrandom sibling names. Reject unsupported writes instead of using a check-then-rename fallback. | Local tests cover order, sibling collision and symlink refusal. Restrict use to trusted private directories. Windows pending. |
| D17 2026-12-24 | 1.2 | Use a caller-supplied recovery hash spool and stable snapshot for paged verification. Retain the exact decoder geometry instead of changing the shard size to reduce memory. | Both vectors match. The measured full-window memory excess is open in STATUS. |
| D18 2026-12-24 | 1.3 | Read only bounded format headers. Reject unknown tensor layouts, unsupported byte order and conflicting variants. Use an explicit metadata budget even on large hosts. | Malformed, truncated and overlapping fixtures fail. Helpers are excluded from primary selection. No parser result authorises execution. |
| D19 2026-12-24 | 1.3 | Keep the rejected NCSA harness dependency outside both committed graphs. Use an isolated deterministic mutation job while awaiting owner review. | The replacement passes cargo-deny but lacks coverage feedback and sanitizer instrumentation. |
| D20 2026-12-24 | 1.4 | Use caseless and unicode-normalization for collision checks only, preserving accepted UTF-8. Use jiff for UTC, UUIDv7 for IDs, base64 for portable signatures, zeroize for key buffers and ed25519-dalek strict verification. | Reject ambiguous aliases, changed pins and duplicate JSON keys. Tests and dependency audit in STATUS. |
| D21 2026-12-24 | 1.4 | Select BLAKE3 pure Rust to remove the cross-host assembler dependency. Keep the frozen erasure library and parameters. | Repeated release fixtures pass with both local architectures. |
| D22 2026-12-24 | 1.4 | Keep Linux mount IDs and Unix file identity tied to open handles. Refuse unresolved directory or lock changes. Avoid path-only Windows emulation. | Higher min_reader denies the writer before lock creation. Production host and physical-drive checks are pending. |
| D23 2026-12-24 | 1.5 | Preflight every window, then re-read affected content through an immutable snapshot interface. Emit only checked, unpadded ranges to scratch. Avoid persistent damage descriptors during read-only checks. | V07 refuses before the first callback. This does not grant in-place write authority. Scratch recovery remains separate from disk repair pending filesystem guarantees and memory resolution. |
| D24 2026-12-24 | 1.5 | Use open handle observations, per-page fingerprints anchored by the signed index hash and an unlinked patch spool. Require fresh matching preflight under lock and refuse tails. | Two disposable disk tests pass. Persistent checkpoints and broader filesystem support remain open. No change to the frozen formats or licence policy. |
| D25 2026-12-24 | 1.6 | Keep the explicit anonymous probe separate from the application. Implement transport-independent Hub resolution, range validation and sync-before-checkpoint under an exclusive part lock. | Missing trusted evidence cannot enter the resumable path. No new licence exception. Live product transport remains unavailable. |
| D26 2026-12-24 | 1.7 | Rebuild typed local plans before and after acquiring a private lock. Use an exclusive receipt per UUID and bind the home digest, target identity and capabilities. | Reject altered flags even if a supplied hash is recomputed. Replanning is required after an interrupted receipt. |
| D27 2026-12-24 | 1.8 | Restrict copies to matching locally pinned signing identities. The destination signs compact UTF-8 JSON ["rlq-accept-v1",vault UUID,model UUID,record digest,content ID,key fingerprint] with string fields. Cache at most 256 donor blocks per window and refuse larger deficits. | The decoder never rereads a donor. Distinct vault UUIDs alone supply no evidence of physical independence. Catalogue paths are historical observations with unknown backing. |
