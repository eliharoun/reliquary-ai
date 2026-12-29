# Reliquary-ai gallery for macOS

From the repository root, run `./desktop/run` with Rust, Cargo and Apple's Swift compiler installed. The launcher builds the locked worker and AppKit host under `target/debug`. The first build may need cached crates or a package download. The running preview uses local assets, private pipes and offline actions. It opens no listening ports.

**The preview can change real files after approval.** It reads registrations in the CLI's default home or the absolute physical path in `RELIQUARY_HOME`. Select drives in the window. The preview does not use the CLI's `--vault` flag or `RELIQUARY_VAULT` environment variable.

To try it with a separate profile, run the following in a shell from the repository root.

```sh
demo="$(mktemp -d)" && demo="$(cd "$demo" && pwd -P)" &&
  RELIQUARY_HOME="$demo/profile" ./desktop/run
```

Use **Drives → Create a vault** to choose a parent folder and name a new vault. Choose disposable folders outside the private profile. Keep originals. Opening an existing vault registers it only after review. Use **Refresh** after reconnecting a drive.

- **My models** groups copies by content. Search by name or exact ID. Use Command-F to focus search, Escape to clear it or close a sheet and the sun or moon to switch appearance. Theme changes last until the window closes.
- **Save a model** opens the native folder picker. Review the archive name, paths, costs, personal files and selected contents. Editing the name requires a new plan. Cancel before approval or wait for the receipt after approving. Local writes have no mid-operation Stop control.
- **Make a backup** requires an explicit destination. Review whether the action would create, verify, repair or reconcile. **Check both copies** separately reads both sides. The gallery treats remembered copies as unconfirmed. Only a current verification report can confirm independent storage.
- **Check and repair** starts with read-only inspection. For damage, review repair in place or select a donor and a different spare. Recovery requires a new copy at the destination. Check the result separately. Never use real data for fault tests.

## Implementation

The [design reference](../docs/ui/HANDOFF.md) supplies both palettes, covers and icons. The host embeds those files, the [English catalogue](../locales/en/gallery.json) and the local styles and modules into a nonpersistent WebKit view. Geometry lives in the CSS. Typography falls back to Georgia and system fonts. Artwork repeats deterministically and carries no safety meaning.

The [worker](../crates/rlq-actions/examples/gallery/worker.rs) accepts a closed set of JSON messages on standard input. Only the native picker supplies a folder to the worker. The [desktop review](../crates/rlq-actions/src/local/desktop.rs) holds the original plan in memory and consumes it on approval. No arbitrary commands, serialized approval plans, execution, network, deletion or trust changes are available. The shared action implementation rechecks the plan and owns all product writes. Never use the worker as a public service.

## Local verification

Run from the root. The last command opens and closes a real macOS window and writes screenshots into a new directory. It substitutes only the folder picker selection with a disposable folder.

```sh
cargo build --locked -p rlq-actions --example gallery --features https
node --test tests/gallery.mjs
python3 tests/gallery.py
python3 tests/gallery-smoke.py "$(mktemp -d)/screens"
```

The tests use temporary homes and vaults. The worker test deliberately damages one fixture. The UI smoke test exercises layout and workflows against local data. Physical drive independence, manual picker interaction, VoiceOver, human usability and non-macOS delivery remain unqualified.

## Large gallery rehearsal

See the [step-by-step walkthrough](WALKTHROUGH.md). To create a fresh demo, build the gallery worker as above and run the following from the repository root.

```sh
cargo build --locked -p rlq-cli --bin rlq
python3 tests/gallery-demo.py
```

The first line of output from the Python script is a new temporary directory. Wait for `Ready 108`. Substitute that directory for the placeholder below. The native test uses the prepared library for read-only checks, reviews and screenshots. The normal smoke test uses its own disposable profile for writes.

```sh
demo="/path/printed/by/the/script"
python3 tests/gallery-smoke.py "$(mktemp -d)/screens" "$demo"
RELIQUARY_HOME="$demo/profile" ./desktop/run
```

The extra picker folder is `$demo/Samples/silver-pine`. Each launch with this profile sees the changes made in the previous session. Keep these temporary fixtures separate from real vaults.
