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
| 1.1 | 30a19a2 | 4 passed | Type check | arm64 local, Intel type check | Type check | Full dependency probe failed. Windows mutations fail closed. |
| 1.2 | cbe8094 | V01, V14, V15 and memory probe | Pending | arm64 and translated x64 | Pending | Memory target missed. Native x64 still required. |
| 1.3 | Pending | 11 model tests | Type check | arm64 and translated x64 | Type check | Seeded mutations passed. cargo-fuzz pending licence review. |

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

### 1.2 • 2026-12-24 • macOS 26.7.3 Apple Silicon

- crates/rlq-repair, workspace and lockfile. Both vectors match every published digest. V14 seeded mixed loss, V15 malformed and virtual 563,740,744-byte index tests passed. cargo test -p rlq-repair --offline --release --target x86_64-apple-darwin -- --test-threads=1 passed under translation. Native Intel evidence remains pending.
- Release integration test binary under /usr/bin/time -l sandbox-exec with network denied, one --exact test per process. f11_v01_golden_vectors peaked at 344,014,848 bytes RSS and encoded vector 2 in 337 ms including generation. f11_full_window_memory encoded and restored 205 erasures with 843,874,304 bytes peak and 609 ms for restoration. f11_decoder_workspace_only peaked at 548,175,872 bytes. These are single in-memory runs. Durable I/O and end-to-end evidence remain pending.
- Memory target missed. The pinned high-rate decoder rounds 4,096 + 256 to 8,192 working shards of 65,536 bytes, or 536,870,912 bytes before other allocations. Preserve the specified call pending owner review. Independent next task is 1.3.
- Root formatting, Clippy, locked build, 11 workspace tests, policy and workspace cargo-deny exited 0. The separate 1.1 probe remains blocked.

### 1.3 • 2026-12-24 • macOS 26.7.3 Apple Silicon

- crates/rlq-model, fuzz, nightly workflow, root lock. AGENTS.md workspace checks, locked build, policy and 22 tests exited 0. The experimental cargo-fuzz harness failed cargo-deny on libfuzzer-sys 0.4.13 (NCSA). No exception applied. The new fuzz/Cargo.lock passed cargo-deny. See fuzz/README.md for replay and limitations.
- Format references consulted for bounds and tensor layout include [GGUF](https://github.com/ggml-org/ggml/blob/master/docs/gguf.md), [GGML blocks](https://github.com/ggml-org/llama.cpp/blob/master/ggml/src/ggml-common.h) and [safetensors](https://github.com/safetensors/safetensors/blob/main/README.md). Support covers a validated subset, with unfamiliar layouts and big-endian data refused. No live model or runtime compatibility is established.
- Each seeded run reached 301 seconds with no crash. Index ran 606,254,155 iterations, GGUF 473,954,115 and safetensors 787,506,919. Iterations include repeated inputs. zsh could not lower background scheduling priority. All three counters reached their end marker.
- Network-denied macOS retest passed all 22 tests and 11 translated x64 model tests. Model type checks passed for all four other targets. Native matrix, cargo-fuzz and gate evidence remain outstanding. Next is 1.4.
