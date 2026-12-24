# Working on Reliquary-ai

Read docs/SPEC.md first, then every document in README.md before coding. Current stage 1. Begin at docs/BUILD.md task 1.1 unless docs/STATUS.md contains verified evidence of later progress.

- Keep R1–R12, the security controls and owner approval boundaries in force. No release, publication, account creation, real credential use or paid service without explicit owner approval. Never change a frozen format on your own.
- Work on one ordered task at a time. Write the failing test first or alongside the code. Make one coherent local commit per task with tests and decision entries. Protect existing work. Keep main passing.
- Front ends depend only on rlq-actions for product behaviour. All writes go through rlq_vault::fsx. Treat paths, records, model files, tool responses and network data as hostile.
- No unchecked indexing, unwrap or expect on external data. No model code execution. No secrets or personal paths in portable records. All visible sentences belong to locales/en.
- Do not invent upstream responses or claim unrun tests passed. Capture evidence in docs/STATUS.md. Honour the release matrix. Finish same-stage work that is independent of missing evidence, but do not cross a stage gate.
- Never test corruption, removal, drive faults or installers against the owner's real collection. Use disposable fixtures and isolated temporary paths.

Before each task commit, run the applicable checks from the repository root. Bootstrap the tooling in task 1.1.

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --locked
cargo deny check
```

Once schemas exist, regenerate and compare them too. Report affected files, tests and exit status, remaining gaps, commit and next task. If a required check cannot run, mark acceptance pending and preserve the work. Never silently waive a check.
