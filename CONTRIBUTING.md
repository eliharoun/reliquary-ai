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
