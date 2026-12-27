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
Gate 1. For the separate private rehearsal, set `RLQ_DIST` to the absolute
path of a trusted cargo-dist 0.34.0 executable, then run
`python3 -B tests/dist_archives.py` and `python3 -B tests/rehearsal.py`.
See [private archive preparation](docs/RELEASE.md#private-archive-preparation).
Keep target artifacts
private. The provider probe runs an isolated local server and requires the
installed Ollama binary.

To exercise C07 with at least 4 GiB of free disposable space, run

```sh
cargo test --release --offline --locked -p rlq-vault --lib c07_first_window -- --ignored
```

The child exits after writing the first recovery window. The parent checks
the partial index and recovery size, retries twice and compares the result
with a separate uninterrupted archive. This tests process interruption.
Physical drive removal requires a separate supervised setup.

For the synthetic HTTPS CLI exercise, use a private checkout, OpenSSL,
Python 3.11 or newer, loopback access and at least 8 GiB of free space.
The server generates a temporary CA confined to the fixture client. The
test checks that the client asks for the exact missing suffix. Use a fresh
test build. The fixture port and CA hooks are absent from release builds.

```sh
cargo build --locked --offline --release -p rlq-cli
cargo build --locked --offline --release -p rlq-cli --bin rlq-recover --no-default-features
cargo build --locked --offline --profile test -p rlq-cli -p rlq-source --features rlq-source/fixture-hub --bin rlq
cp target/debug/rlq target/fixture-rlq
python3 -B tests/https_gate.py
```

Keep the public trial separate. It requires explicit authorisation and
downloads real weights. Never add that trial to default CI.

Run `python3 -B tests/terminal.py` after a debug build on Unix to exercise
both aliases in a pseudo-terminal. The test uses an empty private home.

For the disposable HTTPS contracts, build the fixture binary separately from
the release binaries. Run on an isolated machine with loopback available and
at least 8 GiB free. The feature enables a local CA only in debug builds.

```sh
cargo build --locked --release -p rlq-cli
cargo build --locked --release -p rlq-cli --no-default-features --bin rlq-recover
cargo build --locked --profile test -p rlq-cli -p rlq-source --features rlq-source/fixture-hub --bin rlq
cp target/debug/rlq target/fixture-rlq
python3 -B tests/delivery.py
python3 -B tests/parallel_faults.py
python3 -B tests/alternative.py
python3 -B tests/transfer_control.py
python3 -B tests/https_file.py
python3 -B tests/https_gate.py
```

Rebuild the ordinary CLI before testing the plain terminal. Run the private
kit rehearsal separately to avoid competing for disk space. Use a disposable
test identity only. Keep the kit private.

For an explicitly authorised public qualification trial on macOS, run
`python3 -B tests/contracts/qualification.py` after the release build with at
least 9 GiB free. This command downloads a pinned public Qwen snapshot subset
and sends SIGINT after 512 MiB. It validates approval replay refusal, checks
the fresh plan, compares checkpoint reuse, checks publisher evidence, damages
only its own disposable copy and exercises repair, copy and undo. Do not run
this live trial as part of ordinary CI. Do not use Python optimisation flags.

## Private native package checklist

- Use a disposable Unix checkout with a pinned toolchain, working native
  build tools, OpenSSH signing support and the locked Cargo sources cached.
  Run the dependency and workspace checks first.
- Run `python3 -B tests/rehearsal.py` with assertions enabled. It rebuilds
  the recovery tool and both aliases in a fresh build directory from the
  same vendored sources. Check the printed host, inventory and artifact
  hashes. Keep the independent test signer separate from the archive.
- Inspect `provenance.json` and the SHA-256 entries in `source-digests.json`.
  Match the source inventory digest and the three output digests. Check
  the dependency inventory and notices before any distribution decision.
- Check the Cargo installer evidence for both command names. Each isolated
  prefix starts with the other command occupied. The combined install must
  refuse without changing either name. The single-name install must match
  its release digest. Keep the build path remap and portable archive checks
  enabled. Machine-local paths or account fields invalidate the rehearsal.
- Record the native target and clean-host results separately. This rehearsal
  uses temporary paths and disposable keys. It cannot establish release
  trust, registry installs or compatibility on another target.

On macOS with Clang, Python cryptography and a debug workspace build, run
`python3 -B tests/macho_inventory.py`. It compiles three disposable arm64
images, signs test inventories, and checks transitive references, path and
header rejection. The test never launches the generated programs.

Run `python3 -B tests/cross_inventory.py` with Clang, the pinned Rust
toolchain's rust-lld, Python cryptography and a debug workspace build.
It links freestanding x64 and ARM64 ELF and PE fixtures and checks signed
inventories on the host. No target executable or library is loaded.
