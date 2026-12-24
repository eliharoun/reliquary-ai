# Product and engineering contract

**Reliquary-ai · 1.1 · 24 December 2026**

MUST and unqualified requirements are testable obligations. SHOULD is the default with a recorded reason for exceptions. MAY is optional. Product rules and security requirements take priority, followed by the specific format and interface contracts, then task lists and examples. A conflicting test is a reason to reconcile the documents, never to remove a protection. Record the smallest safe resolution in DECISIONS.md. Preserve compatibility. Stop for owner decisions listed in RELEASE.md.

## Fixed scope

| Item | Decision |
| --- | --- |
| Identity | Display name Reliquary-ai. Repository directory and intended package reliquary-ai. Primary command `reliquary`, short command `rlq`. Internal crates `rlq-*`. Keep `.reliquary`, `RELIQUARY_*` and `rlq-rs-1` stable. |
| Product | New open-source implementation, Apache-2.0. Reuse libraries with allowed licences. No fork, telemetry, analytics, account requirement or automatic update. |
| Toolchain | Stable Rust, edition 2024. Commit Cargo.lock. Pin a tested stable version in CI. Use version 0.1.0 for the initial release candidate. |
| Targets | Windows 10+ x64, macOS 13.3+ Apple Silicon, macOS Intel for preservation with no bundled engine, Linux x64 and arm64. Test real target compatibility before claiming it. |
| First release | Stage 1 only, sixteen features. Keep stable capability IDs F01–F45. The added recovery and usability work refines these capabilities. |
| Engine | Bundled llama.cpp from Stage 2. Preserve model files independently of engine choice. |
| Exclusions | Training, public hosting, bypassing restrictions, repository code execution, a general-purpose chat suite and mandatory cloud services. |

Serve three users. A saver with an ordinary laptop can preserve a model too big to run. An engineer can pin versions, inspect bytes and automate every shipped action. An agent works through typed operations bounded by human policy. Start with people who already have local models. Prove that they can protect a collection before requiring another download.

## Non-negotiable product rules

Each row names a required test. Use matching test names or an explicit test index.

| ID and test | Contract |
| --- | --- |
| R1 `r01_report_loss` | Report missing, damaged, altered or unreadable saved data plainly and with a status code. Record successful repairs explicitly. Never report an incomplete check as healthy. |
| R2 `r02_preserve_bytes` | Preserve published bytes. The only writes under sealed files/ restore verified original bytes or recorded lengths, including missing files. Conversion and compression create new objects. |
| R3 `r03_independent_read` | A normal file browser and standard SHA-256 utilities suffice to read and verify saved files. Ship independent recovery instructions and tools for proprietary operations. |
| R4 `r04_visible_only_when_sealed` | Publish only after all selected files are durable, read back, verified, documented and protected. A deliberately partial selection must be labelled archive-only and cannot stand in for a missing planned file. |
| R5 `r05_exact_approval` | Show size, effects, risks and destination before large, costly or permanent work. Require exact approval. |
| R6 `r06_no_model_code` | Treat model repositories as inert data. No pickle deserialisation, repository scripts, embedded commands or remote-code trust. Only validated GGUF enters a runtime. |
| R7 `r07_respect_gate` | Stop at sign-in, terms, licence or identity restrictions. Explain where to comply. No alternative route around a gate. |
| R8 `r08_offline_first` | All local workflows work offline. Only explicitly selected remote features use a network. Preserve local verification without upstream access. |
| R9 `r09_no_tracking` | No unsolicited external requests, analytics, update checks or discovery. Test with outbound traffic blocked and recorded. |
| R10 `r10_plain_words` | Default text explains effects. Show technical labels only in details, explicit technical help or JSON. |
| R11 `r11_next_step` | Every error explains what happened, what remains safe and a next command. Redact secrets. |
| R12 `r12_one_action` | Command, menu, agent, recovery front end and desktop call the same action implementations. Enforce dependency direction in CI. |

## Repository and boundaries

Create the following incrementally. Directory names describe the target layout. Do not scaffold later features into the shipping binary.

| Location | Owns |
| --- | --- |
| Root | Workspace Cargo.toml, Cargo.lock, AGENTS.md, README.md, LICENSE, SECURITY.md, CONTRIBUTING.md, CHANGELOG.md, applicable NOTICE and CI workflows |
| docs/ | These contracts, decisions, status, generated schema/, compatibility fixtures and release evidence |
| crates/rlq-repair | Window arithmetic, indexes and erasure coding. Accept streams and callbacks. No paths opened for writing. |
| crates/rlq-model | Bounded GGUF and safetensors parsers, role and variant classification, technical facts and message IDs |
| crates/rlq-vault | fsx, layout, signature policy, transactions, catalogue, repair orchestration, copies and history |
| crates/rlq-source | Source trait, remote metadata, approved imports and transfer workers |
| crates/rlq-fit | Hardware and memory estimation from Stage 2. Keep the Stage 1 memory-only estimate in the existing lower-level model facts and action layer. |
| crates/rlq-engine | Runtime bundles, process lifecycle, isolation, gateways and adapters |
| crates/rlq-actions | Action registry, contexts, policy, plans, events, workflow orchestration and schema export |
| crates/rlq-cli | Both commands, terminal menu and a minimal recovery target with only the relevant action features |
| crates/rlq-agent | Request loop, model clients and MCP transport in Stage 4 |
| desktop/ | Tauri 2 front end in Stage 5. Optional limited preview in Stage 3 uses the same actions. |
| locales/en/*.ftl | Fluent messages including prompts, help, error recovery, reports, accessibility and drive instructions |
| data/ | models.toml, licences.toml, hardware descriptions and versioned adapter capability data |
| tests/, xtask/, evals/ask/ | Cross-crate tests, fake servers, fault fixtures, packaging, schema and vector tools, later evaluation set |

Permitted internal edges go downwards. Front ends use only rlq-actions. Actions may call engine, source, fit, vault and the leaf crates through typed APIs. Engine, source and fit may use vault and leaves. Vault may use repair and model. Leaves have no internal dependencies. No cycles or side entry points. Move shared DTOs to their lowest legitimate owner and re-export through actions. Compose agent transport via registered callbacks or a dedicated agent entry point so CLI product logic never calls lower layers. Test direct normal, optional and target-specific dependencies using cargo metadata.

## Dependency baseline

Use the specified major lines and features when needed. These are intended constraints from the original design. A dependency must actually resolve on supported toolchains and pass the licence gate before use. Preserve the codec pin exactly.

| Role | Crates and constraints |
| --- | --- |
| Async and web | tokio 1, reqwest 0.13 with rustls, stream, json, http2 and default features disabled, axum 0.8 |
| UI | clap 4 derive, inquire 0.9, indicatif 0.18, fluent 0.17 |
| Records | serde 1, serde_json 1, toml 1, schemars 1 |
| Integrity | sha2 0.11, sha1 0.11 for Git interoperability only, blake3 1.8, reed-solomon-simd =3.1.0, ed25519-dalek 3 |
| Host | sysinfo 0.40, fs4 1, reflink-copy 0.1, uuid 1 with v7, directories 6 |
| Infrastructure | thiserror 2, tracing 0.1, rmcp 3 with server and stdio when implemented |
| Development and packaging | assert_cmd, insta, proptest, cargo-fuzz, cargo-deny, cargo-dist. Stage 5 uses tauri 2 and librqbit. |

Allowed dependency licences are Apache-2.0, MIT, BSD-2-Clause, BSD-3-Clause, ISC, Zlib, CC0-1.0, Unicode-3.0 and unmodified MPL-2.0. Enforce on the resolved graph with cargo-deny. Use allowed supporting libraries for OS-safe file access, secure randomness, timestamps, base64, archives, constrained YAML and TLS as needed. Record why. Reject unapproved licences and review shipped runtimes, bundled dependencies, source redistribution and notices separately. Never let an unrelated package exception relax the policy globally.

## Implementation rules

- Set `#![forbid(unsafe_code)]` in every crate except rlq-engine, which sets deny(unsafe_code) and allows unsafe only in its narrowly scoped process-sealing module. Require a SAFETY comment and review for every unsafe block there. Prefer audited safe abstractions for filesystem operations.
- Deny Clippy unwrap_used, expect_used and indexing_slicing on product code handling untrusted input. Use checked arithmetic, bounded reads and fallible allocations. Reject ambiguous duplicate fields, unsafe paths, overflow, truncated data and unexpected object types before allocation or mutation.
- All writes, including local state and exports, pass through rlq_vault::fsx. The codec returns data to the caller. Run checksumming, repair and blocking filesystem work on bounded blocking workers. Apply backpressure to queues and allow cancellation between bounded units.
- Put every visible sentence in locales/en. Detect direct literal printing in CI. Machine IDs, exact paths, test fixtures and protocol keys need no translation. Sanitise untrusted display fields. No automatic shell evaluation of names or suggestions.
- Keep logs structured and private. Do not store credentials, signed URL parameters, user names, home directory paths, host names, prompts or chats in portable metadata. Preserve publisher files exactly. Warn before importing user-provided material that may itself contain personal information.
- No administrator privileges. Separate program execution, remote communication and data mutation in policy. Local command approval does not authorise a different client or a future operation.
