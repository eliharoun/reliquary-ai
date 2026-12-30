# Reliquary AI gallery for macOS

From the repository root, run `./desktop/run` to build and open the gallery. You’ll need Rust, Cargo and Apple’s Swift compiler. See the [setup instructions](../README.md#get-started) for prerequisites. The first build may download dependencies.

## Install and update the Mac app

For a copy you can open from Finder, quit the gallery and run the following from the repository root.

```sh
mkdir -p ~/Applications
./desktop/run --install
```

Use your own account’s Applications folder. It must already exist when you run the installer, belong to you and allow only you to write to it. If the folder is shared or you can’t verify its permissions, use `./desktop/run` instead. Don’t run the installer with `sudo`.

The installer builds `~/Applications/Reliquary AI.app` for this Mac and leaves it closed. In Finder, press **Shift-Command-G**, enter `~/Applications`, and double-click **Reliquary AI**. The bundle includes a private command for client integrations and a standalone recovery utility. [Save a separate copy of the utility](../docs/guides/RECOVERY.md#keep-a-copy-from-the-mac-app) while the Mac is healthy. Installation leaves your shell’s `PATH` and any CLI commands unchanged.

**Updates are manual.** The installer refuses to replace any existing item with the same name.

1. If you connected Codex or Claude Code through the old app, close the client and [disconnect it](../docs/guides/INTEGRATIONS.md#change-inventory-access-or-disconnect-a-client) before moving that app.
2. Quit Reliquary AI. Move the old app bundle aside in Finder. Leave your vaults and private profile in place.
3. Run `./desktop/run --install` from your updated checkout. Open the new app and [reconnect any clients](../docs/guides/INTEGRATIONS.md#connect-a-client-from-the-mac-gallery) you still use.

These are local builds without a distribution signature or notarization. Keep macOS security protections enabled.

## Save the recovery files

Choose **Reliquary AI → Copy Recovery Files…** and record the utility’s full SHA-256 somewhere independent, such as on paper. Click **Copy Files** to put references to `rlq-recover` and its offline guide, `recovery.txt`, on the clipboard. In Finder, open a new empty folder on a separate healthy drive and press **Command-V**.

Once both files finish copying, choose **Reliquary AI → Verify Recovery Files…** and select that folder. The app checks both files against this build without launching either one. Use the same trusted build that supplied the files. Older copies and drives that lack Unix permissions may fail verification. [Check the permissions and independently verify the utility’s SHA-256](../docs/guides/RECOVERY.md#keep-a-copy-from-the-mac-app) before use. These files carry no recovery kit signature.

## Work offline

Wait for current work to finish and keep a copy of any text you need. Choose **Reliquary AI → Work Offline…** and confirm. The gallery starts a fresh session with online actions disabled. Open reviews, drafts and chats close.

To use online actions again, quit the app and reopen it normally. If the app inherits `RELIQUARY_OFFLINE=1`, it stays offline on launch. To start offline from the repository, run `RELIQUARY_OFFLINE=1 ./desktop/run`. The build may still download missing dependencies.

This choice applies only to the gallery. CLI commands and other apps keep their own network settings. Running a local model still requires an approved runtime and separate consent.

## Use the gallery

**The preview can change real files after approval.** It reads registrations in the CLI's default home or the absolute physical path in `RELIQUARY_HOME`. Select drives in the window. The preview does not use the CLI's `--vault` flag or `RELIQUARY_VAULT` environment variable.

To try it with a separate profile, run the following in a shell from the repository root.

```sh
demo="$(mktemp -d)" && demo="$(cd "$demo" && pwd -P)" &&
  RELIQUARY_HOME="$demo/profile" ./desktop/run
```

Use **Drives → Create a vault** to choose a parent folder and name a new vault. Choose disposable folders outside the private profile. Keep originals. Opening an existing vault registers it only after review. Use **Refresh** after reconnecting a drive.

On a new Mac, choose **Verify recovery records** on the registration receipt. Enter your independently saved SHA-256 and select the recovery folder. If the reference matches and the vault is connected, **Find matching model** selects the exact copy, even among duplicates. [Confirm its identity](../docs/guides/RECOVERY.md#confirm-one-model-in-a-fresh-profile) if needed. The confirmation receipt offers **Check offline chat readiness**, which opens a form without running checks or starting a model.

Choose **Drives → Manage → Check offline readiness** to inspect a vault. **[Save the results](../docs/guides/RUNTIMES.md#save-an-offline-drill-report) before leaving the report.** Unsaved results are discarded. When a result matches exactly one currently listed model, its [next step](../docs/guides/RUNTIMES.md#check-the-whole-collection-offline) opens the identity confirmation, memory estimate or chat readiness form, the local runtime inventory, or model details.

- **Drives → Undo a change** lets you [review and reverse an eligible action](../docs/guides/LIBRARY.md#undo-a-change) on the active vault. Undoing an import moves its vault entry to Model Trash.
- **Drives → Chat & gateway** lets you [choose whether to allow local chat saves and set the gateway port](../docs/guides/CLI.md#gateway-and-chat-settings) for this profile. Open a registered vault first. Changing either preference leaves saved chats intact.
- **Drives → Manage** opens a vault’s controls. Open a connected vault to rename it or make it the default. Clear the default before forgetting or trashing it. Forgetting only disconnects the registration. Moving to Trash keeps the entire folder on that drive. Use **Manage** again to restore or permanently delete it. Keep the original profile and drive available.
- **My models → Open a model → Plan a smaller model** [checks size limits and installed tools](../docs/guides/PLANNING.md#inspect-a-smaller-model-or-conversion-kit). Choose **Check conversion kit** for Safetensors or **Check quantizer** for eligible GGUF weights. The quantizer report shows [private copy status and space](../docs/guides/PLANNING.md#check-the-quantizers-private-copy) on this Mac. To [compare a smaller GGUF](../docs/guides/PLANNING.md#compare-a-smaller-gguf-on-a-mac), use **Choose a folder** or **Check a saved version**. The app verifies stored files without running a conversion.
- **Drives → Manage → Memory fit settings** lets you [save, update or clear memory fit](../docs/guides/PLANNING.md#remember-or-clear-memory-fit) for the active vault. Each change needs approval and affects only the local profile.
- **My models → Open a model → Check offline chat readiness** [checks the saved model](../docs/guides/RUNTIMES.md#check-the-runtime-for-a-model) at an optional context length. You can also check a signed runtime. This reads local files without starting the model or recording a chat.
- **My models → Open a model → Check Ollama or LM Studio** [estimates storage or compares a local library entry](../docs/guides/INTEGRATIONS.md#compare-a-provider-weight-without-importing-it). The comparison stays offline. After an eligible match, you can [request the running app’s model list](../docs/guides/INTEGRATIONS.md#ask-a-running-app-for-its-model-list) with a separate confirmation. Neither provider starts during comparison. On Apple silicon, a private matching LM Studio folder also offers [Ask LM Studio](../docs/guides/INTEGRATIONS.md#ask-lm-studio-on-apple-silicon) for one separately confirmed question.
- **Ollama → Estimate space → Choose Ollama models folder** lets you [review and import a verified chat GGUF](../docs/guides/INTEGRATIONS.md#import-into-local-ollama) on Apple silicon with the tested CLI. Start your trusted service separately. Review the new tag and peak space before typing the service address. An import leaves your vault copy in place.
- **Ollama → Check the running app’s inventory** lets you continue from a matching import to memory management, Ask or chat without choosing the folder again. Confirm each action separately before the original five-minute review expires.
- **Ollama → Compare with an existing model → Manage Ollama memory** lets you [load or unload a matching import](../docs/guides/INTEGRATIONS.md#load-or-unload-an-ollama-import). Loading and chatting require separate confirmation. Unloading leaves the files on disk.
- **Ollama → Compare with an existing model → Ask Ollama** lets you [ask the loaded model one question](../docs/guides/INTEGRATIONS.md#ask-one-question-in-the-mac-gallery). Inventory access starts off. You can allow read-only checks for that question and see which checks ran.
- **Ollama → Compare with an existing model → Chat with Ollama** opens a [memory-only conversation](../docs/guides/INTEGRATIONS.md#chat-in-the-mac-app) with a matching, already loaded import. Confirm the local address before sending messages. Stop or close to clear this window. The service may keep what it received.
- **My models → Compare** opens a [private comparison preview](../docs/guides/PLANNING.md#preview-a-model-comparison) when the vault has at least two distinct models. Choose a local YAML file to check the response budget without starting a model.
- **Drives → Manage → Local AI helpers** checks which candidate files are already on a connected drive. For a missing copy, **Review helper download** shows the exact file before you contact Hugging Face. You can also [review a signed evaluation](../docs/guides/INTEGRATIONS.md#review-signed-helper-evaluations) and compare a local runtime without downloading or running a model.
- **Drives → Manage → Local runtimes** [lists and verifies runtime files offline](../docs/guides/RUNTIMES.md#inspect-an-engine-inventory). Choose [Download runtime](../docs/guides/RUNTIMES.md#fetch-a-runtime-for-a-separate-offline-installation) to review a GitHub release and save verified archives in a separate folder. Use [Add signed runtime](../docs/guides/RUNTIMES.md#store-an-independently-signed-runtime-set-offline) to store a bundle from a local folder. Use [Export recovery records](../docs/guides/RUNTIMES.md#prepare-a-second-computer-for-offline-runtime-recovery) while the version is intact and keep the displayed SHA-256 separately. For a release with a stored source archive, [Add conversion kit](../docs/guides/RUNTIMES.md#store-a-conversion-kit-offline) stores signed tools for a selected platform without running them. Choose [Check and repair runtime](../docs/guides/RUNTIMES.md#repair-a-stored-runtime-version) on a version to inspect damage and repair it with the original installation profile. On a different Mac, choose **Use exported recovery records** and provide the separately saved SHA-256 and runtime public key. Use [Manage private cache](../docs/guides/RUNTIMES.md#manage-private-runtime-copies) to prepare, verify or clear a copy on this computer. [Remove runtime…](../docs/guides/RUNTIMES.md#remove-an-installed-runtime) permanently removes one version after typed confirmation. Choose **Check GitHub release → Check online** for an anonymous metadata check. No runtime is downloaded or launched.
- **Drives → Manage → Recovery kits** lets you [store and verify signed offline media](../docs/guides/RECOVERY.md#store-a-signed-offline-recovery-kit) using a separately obtained public key. No archive is extracted or executed. [Removing an old kit](../docs/guides/RECOVERY.md#remove-a-recovery-kit) requires its public key and full ID and skips Trash.
- **Drives → Restore to a folder** [checks a sealed model and recovers a separate copy](../docs/guides/RECOVERY.md#in-the-mac-app). Use the exported records and separately retained SHA-256. No registered drive or original profile is needed.
- **Drives → Manage → View history** shows [saved model checks and vault activity](../docs/guides/BACKUPS.md#check-history-while-a-drive-is-offline) from this computer, even when the drive is disconnected.
- **My models → Unfinished operations** lets you [review an interrupted permanent deletion](../docs/guides/LIBRARY.md#finish-an-interrupted-deletion-on-mac). You need the original profile and the full model ID.
- **My models → select a model → Check files** lets you [save extra bytes before recovery](../docs/guides/RECOVERY.md#preserve-extra-bytes-before-recovery). Removing those bytes requires a separate review and the full model ID.
- **Drives → Manage → Preview AI data sharing** [shows what Codex or Claude Code could learn](../docs/guides/INTEGRATIONS.md#review-an-external-helper) without sending a question or connecting a client.
- **Drives → Manage → Connect an AI client** [registers Codex or Claude Code](../docs/guides/INTEGRATIONS.md#connect-a-client-from-the-mac-gallery) for one vault. The client gets read-only inventory access only if you select it. Close the client before approving any change. Choose **Manage an existing connection** to [change permissions or disconnect](../docs/guides/INTEGRATIONS.md#change-inventory-access-or-disconnect-a-client).
- **Drives → Comparison reports** lets you [locate private reports in Finder, move them to trash, restore them or delete them permanently](../docs/guides/PLANNING.md#manage-saved-comparison-reports).
- **Drives → Agent jobs** shows [verified job progress across connected vaults](../docs/guides/INTEGRATIONS.md#local-mcp-inspection-and-offline-jobs). Stopping work requires the displayed job ID. Choose **Transfer allowance** to check today’s charges and any bytes still reserved. Choose **Pending approvals** to find or decline a request offline. Declining requires the exact plan ID. Approval requires a separate review in a trusted terminal.
- **Drives → Saved chats** reviews clearing saved history across all vaults on this computer. It requires the confirmation ID. Vault removal leaves saved chats alone.
- **My models → select a model** to rename it locally, edit backup priority or copy goal, or move that copy to Trash. Open **Model Trash** on the same drive to restore or permanently delete the selected copy. A permanent review shows the ID you must enter. Cancel to leave the files alone.
- **Browse → Plan storage** [estimates space offline](../docs/guides/PLANNING.md#plan-storage-in-the-macos-gallery). Use **Local runtime** to [include a signed bundle or check an installed version](../docs/guides/PLANNING.md#include-a-runtime). Choose **Download options** on a recommendation to review the destination, then **Review download** for a live check of the exact revision and files. A separate approval starts the transfer.
- **Browse → Starter packs** lets you [open or export a list of model files](../docs/guides/PLANNING.md#use-a-starter-pack). Opening a pack stays offline. Review one entry or the full pack before downloading.
- **Browse → Source changes** shows private history across vaults. [Review sources](../docs/guides/PLANNING.md#check-public-sources) lists the repositories and revisions before you choose whether to check them online. Use [Daily source alerts](../docs/guides/SOURCES.md#manage-daily-alerts-on-mac) to control future CLI checks for the selected vault. You can revoke permission offline.
- **Browse → Saved for later** adds, changes and removes repository names locally. Choose **Open repository** to look up current files online.
- **My models** groups copies by content. Search by name or exact ID. Use Command-F to focus search, Escape to clear it or close a sheet and the sun or moon to switch appearance. Theme changes last until the window closes.
- **Technical specifications** opens the saved manifest and reads the first supported weights header when available. It shows file sizes and recorded SHA-256 hashes, declared capabilities and available Safetensors or GGUF facts. The first 100 file entries are listed. Unknown values stay unknown. Run **Check files** for a full integrity check.
- **Favorites** and **Collections** organize models across drives by content ID. Click the star to toggle a favorite. Choose **Add to collection** on a model to change its memberships. **Filters** combines file status, recorded copies and size with the current search, collection and favorites. The warning above the grid still refers to the entire drive.
- **Browse** or **Save a model** opens the bundled catalog. Typing stays local. **Search Hugging Face** submits a term. **Browse online** fetches the most downloaded or recently updated repositories. Selecting a card or opening a repository requests file metadata. See the [download walkthrough](../docs/MODEL-DOWNLOADS.md) for Qwen and DeepSeek.
- **Direct link** accepts a public HTTPS file link and optional SHA-256. Review the source, size and available space. Downloading requires a separate approval. For a missing public Hub file, [verify an alternative](../docs/guides/SOURCES.md#save-a-verified-alternative-on-mac) using the original pinned revision and published SHA-256. Once a gallery download is sealed, the worker clears the exact verified transfer files under the vault writer lock. An interrupted transfer keeps its resume data. A changed or unexpected file prevents routine cleanup. The CLI retains its existing transfer cache policy. You can cancel an online transfer and review the same selection again. Set `RELIQUARY_OFFLINE=1` to disable online actions.
- **On this Mac** offers local Ollama, LM Studio and Hugging Face cache discovery. Choose a library before scanning. Choose a candidate to review the copy.
- **Browse → Import chat GGUF** [saves a complete local GGUF model for offline chat checks](../docs/guides/SOURCES.md#import-a-local-gguf-for-chat-checks). Include every shard in the same folder. Review the entire folder before approving.
- **Import folder** opens the native folder picker. Review the archive name, paths, costs, personal files and selected contents. Editing the name requires a new plan. Cancel before approval or wait for the receipt after approving. Local writes have no mid-operation Stop control.
- **My models → select a model → Export recovery records** checks the model and prepares a new folder with signed records and a repair index. Choose a private destination on another physical drive, review the files and storage warning, then approve. Save the SHA-256 of identity.json separately. [Verification](../docs/guides/RECOVERY.md#prepare-for-recovery) is available in **Drives → Verify recovery records** even if the vault is disconnected. These records contain model details. They cannot replace a backup of the weights.
- **Make a backup** requires an explicit destination. Review whether the action would create, verify, repair or reconcile. **Check both copies** separately reads both sides. The gallery treats remembered copies as unconfirmed. Only a current verification report can confirm independent storage.
- **Confirm model identity** lets you [confirm one intact model on a new Mac](../docs/guides/RECOVERY.md#confirm-one-model-in-a-fresh-profile) using a recovery folder and its separately saved SHA-256. Each model requires its own review.
- **Check and repair** starts with read-only inspection. The report identifies missing, truncated, oversized or changed payload files. It displays three paths first, with up to 29 more under disclosure and a count for any remaining files. It also names problems with records, signatures, checksums, indexes or recovery data. If both indexes fail, the report explains why block counts are unknown. If the scan permits an in-place repair preview, review it separately. For [recovery to a spare](../docs/guides/RECOVERY.md#combine-damaged-copies-into-a-healthy-vault), select up to 32 backup vaults and a separate healthy destination. If blocks are missing, choose **Change backups** to add another copy. Recovery requires a new copy at the destination. Check the result separately. Never use real data for fault tests.

See the [display name inventory](../docs/DISPLAY-NAME.md) for the macOS app, gallery, command line, archives, integrations and installers.

## Implementation

The launcher builds the locked worker, MCP command, standalone recovery utility and AppKit host. The recovery utility builds separately with default features disabled. The development bundle is `target/debug/Reliquary AI.app`. Its internal executable stays separate from the `reliquary` CLI on case-insensitive volumes. Running `./desktop/run` rebuilds the development copy and leaves an installed copy unchanged.

The [design reference](../docs/ui/HANDOFF.md) supplies both palettes, covers and icons. The host embeds those files, the [English catalogue](../locales/en/gallery.json) and the local styles and modules into a nonpersistent WebKit view. Geometry lives in the CSS. Typography falls back to Georgia and system fonts. The four original covers remain available. The [landscape renderer](artwork.mjs) uses a content-derived seed for the other models. Artwork carries no safety meaning. AppKit sets [the Dock icon](Reliquary.png) at launch.

[Organization actions](../crates/rlq-actions/src/local/organizer.rs) write names and content IDs to a private, bounded `organizer.json` in the local profile through the filesystem writer. Revision checks reject stale edits. Refresh Drives if another window has changed the profile. These edits never modify a model or its recovery data. Removing a collection removes only the list.

The [worker](../crates/rlq-actions/examples/gallery/worker.rs) accepts a closed set of JSON messages on standard input. Only the native picker supplies a folder to the worker. The [desktop review](../crates/rlq-actions/src/local/desktop.rs) holds the original plan in memory and consumes it on approval. The worker permits anonymous Hub metadata and reviewed Hub or direct HTTPS downloads through the shared source controls. WebKit has no network access. The worker rejects arbitrary commands, serialized approval plans, model execution and arbitrary signer adoption. A separate kit review requires the public key, a native folder selection and approval bound to the signed kit ID. Permanent deletion requires a separate, single-use review of a trashed model, a trashed vault, an interrupted model deletion, authenticated leftover repair files or the entire local chat history and a matching typed ID. The shared action implementation rechecks the plan and owns all product writes. Never use the worker as a public service.

## Local verification

Run from the root. The last command opens and closes a real macOS window and writes screenshots into a new directory. It substitutes only the folder picker selection with a disposable folder.

```sh
cargo build --locked -p rlq-cli
cargo build --locked -p rlq-actions --example gallery --features https
node --test tests/gallery.mjs
python3 tests/gallery.py
python3 tests/gallery_finish.py
python3 tests/gallery_tails.py
python3 tests/gallery_donors.py
python3 tests/gallery_emergency.py
python3 tests/gallery_kits.py
python3 tests/gallery_engines.py
python3 tests/gallery_run.py
python3 tests/gallery_provider.py
python3 tests/gallery_install.py
python3 tests/gallery_cache.py
RLQ_FINISH_SMOKE=1 python3 tests/gallery-smoke.py "$(mktemp -d)/screens"
```

After `./desktop/run --build-only`, run `python3 -B tests/gallery_clients.py` and `python3 -B tests/gallery_clients.py --window` to check registration in disposable client profiles and start the saved MCP commands. These checks use no client accounts.

For the optional inventory checks, use a Mac where ports 1234 and 11434 are free. Run `python3 -B tests/gallery_loaded.py` for the worker and `RLQ_LOADED_SMOKE=1 python3 -B tests/gallery-smoke.py "$(mktemp -d)/screens"` for the LM Studio window check. The fixtures bind their own loopback listeners before launching the client. An occupied port stops that test.

On Apple silicon with the tested Ollama CLI, add `--expiry` to the worker test to check that a successful inventory inquiry does not extend the original five-minute deadline. This test takes just over five minutes. Set `RLQ_CHAT_SMOKE=1` on the native suite to check that continuing to chat requires a fresh confirmation without a second folder selection.

The deletion tests use a Rust test process to interrupt an approved removal
inside a temporary vault. The window test checks cancellation, exact model ID
confirmation and the separate record-only action after the last unlink.
The recovery tests combine damaged backups into a spare vault and restore a
detached model into a private folder from a fresh profile. They compare the
recovered bytes with the source fixture and check that originals stay unchanged.

On Apple silicon, the optional signed model checks use a loopback HTTPS fixture and disposable runtime files. Build the test CLI separately, then check the worker and the window. Neither check launches a model.

```sh
cargo build --locked --offline --profile test -p rlq-cli -p rlq-source --features rlq-source/fixture-hub --bin rlq
cp target/debug/rlq target/fixture-rlq
cargo build --locked --offline -p rlq-cli
python3 -B tests/gallery_run.py --runtime
RLQ_RUN_SMOKE=1 RLQ_SMOKE_BUNDLE=1 python3 -B tests/gallery-smoke.py "$(mktemp -d)/screens"
```

The offline runtime tests use signed fixtures. The cache test uses Apple Clang and Swift to compile and sign temporary files without launching them. With Node and Python’s cryptography package installed, run `python3 -B tests/gallery_install.py --matrix` to test installation and offline repair of the standard and extended sets and two CUDA selections. Add `--interrupt` to stop disposable gallery workers after staging removal and test cleanup with some or no files left. To include an anonymous live check of public llama.cpp metadata, run `python3 -B tests/gallery_engines.py --live` or set `RLQ_RUNTIME_SMOKE=1` for the window test. The latter checks that cancelling the disclosure skips the release request.

For the online UI test, use a disposable loopback TLS server. The test requires a fixture worker. Restore the ordinary worker before opening the test window.

```sh
cargo build --locked -p rlq-actions -p rlq-source --features rlq-actions/https,rlq-source/fixture-hub --example gallery &&
  cp target/debug/examples/gallery target/fixture-gallery.next &&
  mv target/fixture-gallery.next target/fixture-gallery &&
  cargo build --locked -p rlq-actions --features https --example gallery &&
  python3 -B tests/gallery_sources.py --native
```

With the fixture worker and the ordinary worker built, run `python3 -B tests/alternative.py --gallery --native` to exercise the missing-file path on macOS. The test uses a local TLS server, a disposable profile and a small synthetic payload. It checks that a denied source stops the transfer and that a verified alternative creates its own archive.

For a focused run on a low-space machine, use `python3 -B tests/gallery_sources.py --source-checks` after building both workers. This covers source permissions, history and small transfers. It omits the large helper and recommendation previews, which still run in the default suite.

The tests use temporary homes and vaults. The worker test deliberately damages one fixture. The UI smoke test exercises layout and workflows against local data. Physical drive independence, manual picker interaction, VoiceOver, human usability and non-macOS delivery remain unqualified.

## Optional live helper download

This separate Mac test contacts Hugging Face anonymously and downloads about 1.28 GB. Use Python 3.11 or newer and allow at least 7 GiB of free space on the temporary volume after building. The ordinary HTTPS worker must be in place. The embedded candidate and model guide fix the Qwen revision and both file hashes. The test approves only that pair through the native window, checks the saved entry offline and deletes its temporary vault when finished. It never runs the model.

```sh
cargo build --locked -p rlq-cli --bin rlq
cargo build --locked -p rlq-actions --features https --example gallery
python3 -B tests/gallery_helper_live.py --download aaf42c8b7c3cab2bf3d69c355048d4a0ee9973d48f16c731c0520ee914699223
```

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

The fresh library starts with two favorites and a three-model Shortlist. Run the 108-model smoke test before changing that fixture. The extra picker folder is `$demo/Samples/silver-pine`. Each launch with this profile sees the changes made in the previous session. Keep these temporary fixtures separate from real vaults.
