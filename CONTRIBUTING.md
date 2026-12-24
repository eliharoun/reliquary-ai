# Local development

Read AGENTS.md and the README reading list. Rustup selects the pinned
toolchain. Install cargo-deny 0.22.3 with cargo install cargo-deny --locked
--version 0.22.3. Run the AGENTS.md checks, cargo build --workspace --locked
and python3 tests/policy.py from the root.

The separate tests/baseline manifest probes dependency compatibility.
Run cargo deny --manifest-path tests/baseline/Cargo.toml --config deny.toml check.
Keep exceptions subject to owner review. Use synthetic data, a disposable
RELIQUARY_HOME and externally blocked networking for offline qualification.
Cargo offline mode alone only limits Cargo. Record evidence in docs/STATUS.md.

Run python3 tests/schema.py after changes to the actions. For the large
disk test run cargo test --release --locked -p rlq-vault --test transactions
vector_two_disk_rescue -- --ignored as one command. Use 5 GiB or more
disposable space. Build with cargo build --release --locked --workspace
before python3 tests/local_gate.py. The latter creates a disposable synthetic
archive, requires at least 7 GiB free and exercises only a local subset of
Gate 1. Run python3 tests/rehearsal.py separately. Keep target artifacts
private. The provider probe runs an isolated local server and requires the
installed Ollama binary.
