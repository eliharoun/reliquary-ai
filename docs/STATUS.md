# Implementation status

**Initial handoff · 24 December 2026.** Bootstrap started from 8957f8d. There is no release approval, CI result or live integration certification in this file.

Use planned, in progress, locally verified, pending evidence, accepted or blocked. Update per task. Store large logs in the authorised CI system or local test artifacts. Never put credentials, raw host identifiers or private paths here. A task requires cross-platform results to be accepted. Record exact commits after commit creation in the next ledger update or via the CI run reference. Do not rewrite commit history to insert a commit's own hash.

| Stage | Scope | State | Required next evidence |
| --- | --- | --- | --- |
| 1 | Safe vault | In progress | Native matrix and full dependency clearance |
| 2 | Offline execution | Planned | Gate 1 |
| 3 | Simpler preservation | Planned | Gate 2 |
| 4 | Agents | Planned | Gate 3 |
| 5 | Expansion | Planned | Gate 4 |

## Task ledger

| Task | Commit or run | Local checks | Windows | macOS | Linux | Evidence, blocker and next step |
| --- | --- | --- | --- | --- | --- | --- |
| 1.1 | See next entry | 4 passed | Type check | arm64 local, Intel type check | Type check | Full dependency probe failed. Windows mutations fail closed. |

## External probes and decisions

| Task | Date and target | Version or revision | Observation and fixture | Decision |
| --- | --- | --- | --- | --- |
| 1.1 | 2026-12-24 macOS 26.7.3 arm64 | Rust 1.95.0, cargo-deny 0.22.3 | See tests/baseline/Cargo.lock and below | Hold web dependency |

## Stage gate evidence

For each gate record tested build, OS and processor, device class, scenario IDs, exact commands, outcome, measurements, unrun cases, known limitations and evidence location. Include independent checks, manual validation and owner input where required. Record the next authorised task. Never infer approval from elapsed time or a passing test.

### 1.1 • 2026-12-24

- Root Cargo.lock, CI, legal and security files, locales/en, CLI, actions, vault fsx, tests/policy.py. AGENTS.md commands all exited 0 on the workspace, as did cargo build --workspace --locked and python3 tests/policy.py. Four tests passed again under sandbox-exec with network denied. No packet capture or CI run.
- cargo check --offline --locked --workspace --all-targets --target for x86_64-pc-windows-msvc, x86_64-apple-darwin and both x86_64 and aarch64 unknown-linux-gnu exited 0. Native builds, tests and actual media remain pending. Windows descriptor-relative writes are unavailable pending a safe backend.
- cargo fetch --manifest-path tests/baseline/Cargo.toml resolved the specified version lines including reed-solomon-simd 3.1.0. cargo deny --manifest-path tests/baseline/Cargo.toml --config deny.toml check exited 4. reqwest 0.13.5 via rustls-platform-verifier 0.7.1 pulls webpki-root-certs 1.0.12 for wasm32 only. CDLA-Permissive-2.0 rejected. No exception granted. Recheck at every resolution. Probe is separate from the product and has not been built.
- Next independent work is 1.2. No stage gate passed.
