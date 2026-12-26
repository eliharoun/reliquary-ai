# Ordered delivery and traceability

Complete tasks in the listed order. Each task owns code, automated tests, integration into the current build and a local commit. A local pass permits integration work within the same stage, with cross-platform acceptance pending. No task is accepted until the matrix clears. If a required dependency or test fails, repair it before dependent work. Do not start another stage until all tasks and its gate pass. Stage 1 is the entire first release. Gate success is never release permission.

## Stage 1 • Safe vault

| Task | Implementation | Evidence required |
| --- | --- | --- |
| 1.1 | Bootstrap root files, workspace, edition, CI, supply-chain checks, licence and security files, localisation, empty CLI, fsx and dependency test. | Empty commands compile on all three systems. Test sync ordering, temporary paths, no-overwrite and secret-safe errors. |
| 1.2 | Implement the pure rlq-rs-1 codec, streaming index and fixture generator. | Match both vectors byte-for-byte, deterministic random damage tests, malformed index rejection and memory evidence. |
| 1.3 | Implement hostile input parsers, labels, file roles, variants and completeness. | Parser fixtures, missing shards, helper ambiguity, embedded templates and fuzz jobs pass. |
| 1.4 | Implement layout, path controls, signed records, local identity, trust, locks, journal, staging, space and device checks. | Round-trip unknown fields, independent SHA256SUMS, hostile paths, changed keys and interrupted promotion pass on a test seal. |
| 1.5 | Seal, inspect, resume, preflight all windows and repair or rescue through the vault API. | All local repair, no-write, stale checkpoint, replica damage and media-error tests. Provide donor interfaces using explicit fixture paths. |
| 1.6 | Verify public contract, then implement fake and Hugging Face sources and checkpointed transfers. | Pinned requests, 20 transfer cut positions, credential isolation, retries and range cases. No public network in normal CI. |
| 1.7 | Create typed registry, context, policy, plans, events, schemas and search/save/list actions. Expose existing vault check and creation APIs through actions. | Pure planning, immutable identity, structured errors, replay and source evidence tests. Generate initial schemas. |
| 1.8 | Implement copy, donor selection and multi-copy rescue, off-drive recovery evidence, drive catalogue, priority, settings, trash, undo and log. | Complete donor gate, verified destination, unplugged views, same-disk collapse, safe replay and last-copy warning. |
| 1.9 | Add read-only discovery, approved copy imports and custom roots. | All four import sources, invalid blobs, cache containment and byte-for-byte source preservation. |
| 1.10 | Wire both commands, help, menu, dashboard, vocabulary, --json, --plain and accessible operation. | Text and JSON snapshots, noninteractive exits, command parity, no direct literals and no unexpected network. |
| 1.11 | Finish direct web and folder sources, full fallback decision table and integrity checks. | Gate precedence and safe restart on missing validators. Exercise legitimate alternative approval separately. |
| 1.12 | Deliver independent emergency kit, end-user documentation, installation packages and release rehearsal. | Clean-host smoke install, independent recovery, collision handling, artifact inventory and complete Gate 1. |

**Gate 1.** Run the scripted 1 GiB interruption, damage, offline repair, copy and undo exercise on each platform. Repeat manually with a real authorised public model on each platform. Include the two-damaged-copy demonstration, last-window refusal, independent utility, installed application import and fresh-host trust checks in ACCEPTANCE.md. A verified release candidate may be presented privately to the owner.

## Stage 2 • Run offline

| Task | Deliver and verify |
| --- | --- |
| 2.1 | Check releases, resolve installed asset patterns, store and independently verify standard and extended runtime sets. Refuse tampered or hazardous archives. |
| 2.2 | Implement fit, device enumeration, hardware table and context-aware advice. Test unified memory and unsupported estimates. |
| 2.3 | Launch, health, cancellation, diagnostics, shutdown and generated-text history. Enforce safe format, dependency and cache verification. |
| 2.4 | Implement gateway, authentication, host/origin checks, streaming, route compatibility and failure handling. |
| 2.5 | Implement isolation methods, independent probes and accurate partial or missing protection states. |
| 2.6 | Implement terminal and browser chat, private session setup and erasable local history. |
| 2.7 | Validate installed providers. Integrate Ollama and LM Studio without altering original weights. |
| 2.8 | Supply launchers, clean-host open flow and updated manual startup instructions. |
| 2.9 | Add hardware-change notification, capability-specific proof, complete offline drill and reports. |

**Gate 2.** A vault prepared on one OS must start a supported chat on another clean OS with no network, empty caches and no Reliquary-ai installation. Rotate destination systems across Windows, Apple Silicon and Linux. Test Intel Mac preservation separately. Show a support matrix for enforced and unenforced isolation. A successful disconnected start never grants unsupported isolation proof.

## Stages 3–5

Execute each numbered task separately using EXTENSIONS.md and ACCEPTANCE.md.

| Stage | Ordered tasks | Gate |
| --- | --- | --- |
| 3 • Simpler use | 3.1 space and protection planner, 3.2 alerts and wish list, 3.3 packs, 3.4 bandwidth and schedule, 3.5 switching, 3.6 shrink and conversion kit, 3.7 English localisation checks, 3.8 usability exercise and message fixes | Five non-technical testers independently save, check, identify risk, back up and recover, then run where possible. |
| 4 • Agents | 4.1 MCP, jobs and limits, 4.2 two client installers, 4.3 both local serving adapters, 4.4 ask with local providers, 4.5 evaluation and selection, 4.6 qualified offline helper, 4.7 comparison | Complete 100-case evaluation with three passing CPU runs, hostile cases inert, both clients demonstrated and zero unauthorised changes. |
| 5 • Expansion | 5.1 protocol and two examples, 5.2 ModelScope, 5.3 pairing, borrowing and library, 5.4 packing, 5.5 desktop, 5.6 community sharing | Accessible parity with all earlier required actions, independent plugin authored from docs, disabled sharing silent and paired revocation proven. |

## Feature acceptance index

The table owns feature-to-task mapping. Test identifiers must reference each feature. Features 1–6, 11–16 and 35–38 comprise the first release. New protections are included in the listed IDs.

| ID | Stage | Feature | Tasks | Passing behaviour |
| --- | --- | --- | --- | --- |
| F01 | 1 | Save by name | 1.7, 1.10 | A short name yields at most three clear choices with size, licence, creator and uploader. |
| F02 | 1 | Resumable acquisition | 1.6 | Proven durable parts survive interruption. Unsafe resume restarts with an explanation. |
| F03 | 1 | Exact versions | 1.6, 1.7 | Moving an upstream branch cannot change an approved or sealed revision. |
| F04 | 1 | Several sources | 1.6, 1.11 | Hub, direct web and local folder work. A gate stops all fallback. |
| F05 | 1 | Selective acquisition | 1.3, 1.7 | Only selected roles and dependencies are included. All exclusions have a reason and size. |
| F06 | 1 | Bring your own | 1.9 | Discovery and import cover all four local origins, leaving originals unchanged. |
| F07 | 3 | Space planner | 3.1 | Per-volume cost and independent backup goals fit the approved budget. |
| F08 | 3 | Disappearance alerts | 3.2 | Each real source change is reported once with no automatic alteration. |
| F09 | 3 | Starter packs | 3.3 | Recreate pinned selections and exact hashes from a reviewed TOML pack. |
| F10 | 3 | Gentle downloads | 3.4 | Aggregate rate tolerance and scheduled pause/resume tests pass. |
| F11 | 1 | Self-repair | 1.2, 1.5, 1.8, 1.12 | Golden vectors, refusal, multi-copy rescue and independent recovery pass. |
| F12 | 1 | Full health check | 1.5, 1.10 | Checks resume safely, inspect all payload and repair data and distinguish quick checks. |
| F13 | 1 | Copy tracker | 1.8, 1.10 | Disconnected, stale and same-disk copies show accurate risk and incremental backup choices. |
| F14 | 1 | Tamper record | 1.4, 1.5 | Edited records, changed trust and damaged bytes give distinct results. External evidence works. |
| F15 | 1 | Independent reading | 1.4, 1.12 | Standard checksum tools pass. A clean host can recover without the main application. |
| F16 | 1 | Required companions | 1.3, 1.7 | All shards, applicable templates, licences, model cards and tokenizer evidence are accounted for. |
| F17 | 2 | Stored engines | 2.1 | Verified portable packages, sources, libraries, licences and repair data cover supported targets. |
| F18 | 2 | Recovery drill | 2.9 | Offline capability outcomes and unsupported isolation are explicit in both reports. |
| F19 | 5 | Lossless packing | 5.4 | Independent unpacking reproduces all original hashes. |
| F20 | 2 | Drive startup | 2.8 | A clean different supported system starts chat offline from the supplied drive. |
| F21 | 2 | Will it run | 2.2 | Local and hypothetical memory estimates handle dedicated and unified memory. |
| F22 | 2 | Ready-now alert | 2.9 | A more capable host identifies newly eligible models once. |
| F23 | 2 | Installed engines | 2.7 | Both external adapters honour exact identities, chosen import modes and original bytes. |
| F24 | 2 | Private chat | 2.6 | Terminal and browser work without remote services and respect history choices. |
| F25 | 2 | Proven engine | 2.3, 2.9 | Reuse exact compatible runtime, distinguish generation from qualified capabilities. |
| F26 | 3 | Shrink to fit | 3.6 | A verified independent derived model fits the requested class or a clear failure preserves the parent. |
| F27 | 3 | Quick switching | 3.5 | Two clients are served under bounded memory without interrupting active replies. |
| F28 | 4 | Compare models | 4.7 | Identical task inputs yield local safe HTML and JSON including checks and measurements. |
| F29 | 5 | Borrow compute | 5.3 | Only paired authorised clients can use the stronger computer, with revocation. |
| F30 | 4 | Plain requests | 4.4, 4.5 | At least 95 of 100 acceptable with zero unauthorised changes or followed attacks. |
| F31 | 4 | Offline helper | 4.5, 4.6 | Smallest passing candidate runs offline after three consecutive qualifying CPU runs. |
| F32 | 4 | Agents control vault | 4.1, 4.2 | Both clients list, plan and safely save using the same action contracts. |
| F33 | 4 | Agents run locally | 4.3 | Both clients actually use the selected local model without changing global settings. |
| F34 | 4 | Permission levels | 4.1 | Level, shared quota, execution and human-approval tests pass under concurrency. |
| F35 | 1 | Undo and history | 1.8, 1.10 | Undo eligible changes, retain trash, detect last-copy risk and protect permanent operations. |
| F36 | 1 | No account or tracking | 1.1, 1.10, 1.11 | No unsolicited network activity or exposed synthetic secrets across supported workflows. |
| F37 | 1 | Licence reminder | 1.7, 1.10 | Plans display evidence-based plain terms, missing information and sharing restrictions. |
| F38 | 1 | Stable scripting | 1.7, 1.10 | Every shipped command emits the documented envelope and passes schema compatibility checks. |
| F39 | 2 | Safe execution formats | 2.3 | Only validated GGUF reaches a runtime. Inert material never executes. |
| F40 | 2 | Engine isolation | 2.5 | Probe results support the reported restrictions. Missing enforcement is explicit. |
| F41 | 3 | Language support | 3.7 | English only by owner direction. Keep fallback and pseudo-locale tests. See D98. |
| F42 | 5 | Plugins | 5.1, 5.2 | Source and engine examples plus ModelScope use documented host verification. |
| F43 | 5 | Desktop | 5.5 | Every Stage 1–3 action has an accessible screen with identical policy. |
| F44 | 5 | Home library | 5.3 | A second host saves verified files by range from a paired read-only library. |
| F45 | 5 | Community sharing | 5.6 | Disabled by default, restricted to eligible selections and explicit participation. |
