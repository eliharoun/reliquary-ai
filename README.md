# Reliquary-ai

This development build saves local folders, checks signed archives and repairs recoverable damage offline. Stage 1 qualification is incomplete. Keep your originals and use disposable copies for testing. Downloads, Windows writes, permanent deletion and model execution are unavailable. See [the test ledger](docs/STATUS.md) before relying on this build.

## Try a local archive

Build with the pinned Rust toolchain from the workspace root. The commands below use a Unix shell and an existing private directory on a supported local filesystem. Set the example paths to physical absolute paths without links. Keep local records, input and vault separate. The parent of each new folder must exist. macOS tests used APFS. At least 2 GiB of free space must remain after the operation.

```sh
cargo build --locked --release
export RELIQUARY_HOME=/path/to/private/records
export RELIQUARY_VAULT=/path/to/private/archive
export RELIQUARY_OFFLINE=1
target/release/rlq vault create --name Archive --dry-run
target/release/rlq vault create --name Archive --yes
target/release/rlq add /path/to/input --discover
target/release/rlq save /path/to/input --name sample --dry-run
target/release/rlq save /path/to/input --name sample --yes
target/release/rlq list
target/release/rlq check sample --no-repair
```

The two main commands are interchangeable. Use `reliquary` if `rlq` is taken, or invoke the binary by its full path. Avoid replacing an existing command. With no arguments a terminal offers a menu. For a script use `--json`. A change without approval exits 4 and includes its plan. A preview with `--dry-run` exits 0. For exact replay save the JSON preview in private storage and repeat the same command with `--apply-plan /path/to/plan --yes` in place of `--dry-run`. Plans expire after 30 minutes. Treat plans as private because they contain local paths.

A no-repair check exits 6 on detected damage. Preserve the damaged source. Review `check sample --dry-run` before considering `check sample --yes`. Stop if a drive is unreliable. Keep separate verified copies on independent hardware. Create a second vault with the same local identity and use `copy /path/to/second --model sample` to preview the copy. A remembered path or a second directory does not prove physical independence. Removal moves one entry to trash. It releases no space. Use `undo` to return the latest eligible removal.

## Prepare for recovery

Use an independently protected drive for evidence while the original archive still checks successfully. Its parent folder must be private to you. Replace the example paths below. Keep the resulting evidence safe, together with a trusted copy of the recovery executable. Files obtained from an untrusted drive alone cannot establish its identity.

```sh
target/release/rlq recovery export sample --to /other/private/evidence --with-index --yes
target/release/rlq recovery verify /other/private/evidence
```

Locate the sealed folder under `models` using the location in `list --json`. It contains `model.json`, `SHA256SUMS`, `repair` and `files`. The standalone program requires the exported evidence. Use a fresh path on healthy storage. Add `--from /path/to/other/sealed-folder` to restore from an additional copy of the exact signed record. No original signing key or catalogue is required.

```sh
rlq-recover verify /path/to/sealed-folder --evidence /other/private/evidence
rlq-recover restore /path/to/sealed-folder --evidence /other/private/evidence --to /healthy/private/result --dry-run
rlq-recover restore /path/to/sealed-folder --evidence /other/private/evidence --to /healthy/private/result --yes
```

After recovery, run `shasum -a 256 -c SHA256SUMS` on macOS or `sha256sum -c SHA256SUMS` on Linux from inside the verified result. The payload is under `files`. Avoid executing scripts or trusting model code. A checksum comparison checks bytes against the supplied list. Independently protected evidence is needed to authenticate that list.

## Private rehearsal

With the product dependencies already cached, run `python3 tests/rehearsal.py` after the release build and workspace licence check. The script builds from a vendored tree with an empty Cargo home, tests a disposable signing key and writes to a unique directory under `target`. From a trusted rehearsal kit's `source` directory, run `cargo build --frozen --release -p rlq-cli --bin rlq-recover` with the pinned toolchain and native build tools already installed. The executable appears in `target/release`. The rehearsal key is disposable. There is no production release identity or certified installation package.

## Reading order

1. [Agent operating rules](AGENTS.md)
2. [Product, architecture and engineering rules](docs/SPEC.md)
3. [Vault, identity, copies and transactions](docs/VAULT-FORMAT.md)
4. [Repair format, recovery procedure and vectors](docs/REPAIR.md) and [machine-readable vectors](docs/repair-vectors.json)
5. [Source resolution, transfer, formats and imports](docs/SOURCES.md)
6. [Actions, approval, terminal, menu and output](docs/INTERFACES.md)
7. [Stage 2 runtime and offline proof](docs/RUNTIME.md)
8. [Stages 3 to 5](docs/EXTENSIONS.md)
9. [Ordered work, feature ownership and stage gates](docs/BUILD.md)
10. [Test cases, security checks and release qualification](docs/ACCEPTANCE.md)
11. [External checks, packaging and release ownership](docs/RELEASE.md)
12. [Decision log](docs/DECISIONS.md) and [progress ledger](docs/STATUS.md)

## Quick inspection

Use `rlq check sample --quick` to compare file details with the last full check.
A missing baseline is reported as unknown. This read-only shortcut cannot
verify payload bytes or refresh the full-check date. Use `--no-repair` for a
full read. A changed signature or unexpected vault identity requires review.
Keep independent evidence and avoid replacing the original files.
