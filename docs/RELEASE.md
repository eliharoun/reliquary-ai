# External verification, emergency kit and releases

The design fixes product behaviour. It does not freeze third-party releases, model sizes, package availability, command options or legal conditions. Run each relevant check **before depending on it**. Record date, tool or commit, platform, request or command, scrubbed observation, fixture path, decision and expiry of assumptions in STATUS.md or linked evidence. Do not mark anything passed solely because it appeared in an earlier design or a README.

## External contract checks

| When | Probe | Consequence |
| --- | --- | --- |
| 1.1 | Resolve listed major versions and exact codec with stable Rust 2024, build on supported targets and run cargo-deny on the complete dependency graph. | Commit the tested lockfile. Record compatible patch choices. Ask before accepting a licence outside the list. Do not alter the codec pin. |
| 1.2 | Regenerate both fixtures independently on x64 and arm64. Compare emitted bytes with the frozen binary digests. | A mismatch blocks format acceptance. Investigate before changing any fixture. |
| Before 1.6 | Make at least one anonymous live request to a small public model's revision endpoint with blobs=true. Check sha, siblings, size, blobId, LFS digest, gate and licence metadata. Also check search, a small pinned file range, redirects, errors and validators without downloading a large model. | Pin scrubbed contract fixtures for CI. Stop at restrictions. Never infer a successful live check from fake responses. |
| 1.9, 2.7 | Test installed Ollama manifests, model layers, paths, API and import semantics. Check LM Studio locations and lms import --help plus a disposable explicit copy/link import. | Verify source bytes remain after each step. Disable unsafe or unsupported paths. |
| 2.1 | Inspect actual stable llama.cpp GitHub release assets and available asset digests, source/licence, dependencies and target compatibility. | Record patterns and reject absent or ambiguous matches. Record publisher evidence separately from locally computed hashes. |
| 2.2–2.5 | Run the chosen llama-server version's --help and --list-devices, start a small trusted fixture, exercise offline mode, health, socket, authentication, allowed origins, streaming and all supported routes. Check current Linux namespace and Landlock controls and macOS sandbox availability. | Store version-specific adapter fixtures. Report partial or absent enforcement accurately. |
| 3.6 | Verify llama-quantize sizing options, the exact Python dependency set and conversion workflow for all supported portable targets. | No online dependency installation during offline conversion. |
| 4.2–4.3 | Check Claude Code and Codex installed help, MCP setup, process-specific variables, provider settings including env_key, context, and actual routing with approved isolated test profiles. | Never overwrite user config during serve. Record unsupported builds. |
| 4.5, 5 | Verify helper availability, licence, model sources, ModelScope gate behaviour, plugin protocol, ZipNN round trip, librqbit opt-in controls and actual storage savings. | Never promise a compression percentage, model score or provider support before measurement. |
| Before publication | Recheck intended package names, binary collisions, domains, marks, notices, redistribution rights and owner approval. | Do not publish as part of a dry run. |

The owner may authorise a separate weekly public-contract job using only bounded public probes. Store no credentials. If unavailable, develop unrelated offline tests and keep the live-dependent acceptance explicitly pending.

Useful upstream references for these checks include [Hugging Face Hub](https://github.com/huggingface/huggingface_hub), [HTTP range semantics](https://www.rfc-editor.org/rfc/rfc9110.html#section-15.3.7.3), [reed-solomon-simd 3.1.0](https://docs.rs/crate/reed-solomon-simd/3.1.0), [llama.cpp server](https://github.com/ggml-org/llama.cpp/tree/master/tools/server), [releases](https://github.com/ggml-org/llama.cpp/releases), [Ollama](https://github.com/ollama/ollama), [LM Studio import](https://lmstudio.ai/docs/cli/local-models/import), [Claude Code MCP](https://code.claude.com/docs/en/mcp), [Codex MCP](https://developers.openai.com/codex/mcp), [ZipNN](https://github.com/zipnn/zipnn), [trusted distribution metadata](https://theupdateframework.io/docs/metadata/) and [Linux sandboxing](https://docs.kernel.org/userspace-api/landlock.html).

## Compare captured server options with the private watcher

Use independently collected output from the same reviewed build and target.
Keep the original captures private. Record the release, commit, binary
digest, platform and both capture digests together in the review notes.
The following command reads existing UTF-8 files without running the server.

```sh
cargo build --offline --locked -p rlq-actions --example review_adapter
python3 -c 'import json, pathlib
def capture(name):
    return pathlib.Path(name).read_bytes().decode("utf-8")
print(json.dumps(dict(help=capture("help.txt"), devices=capture("devices.txt"))))' |
  target/debug/examples/review_adapter
```

Supply the complete newline-terminated output of `--help` and
`--list-devices`. The limits are 256 KiB and 16 KiB respectively, with
a 1 MiB limit on the JSON envelope. The device listing must start with
`Available devices:` on its own line. A header alone records zero devices.
GPU names and raw output stay out of the report.

When help lists explicit choices, the reviewer requires `--fit` to allow
`on` and `--cors-origins` to allow `localhost`, with exact spelling and no
duplicate choices. A finite choice list cannot represent a path, socket,
model alias or arbitrary context length. The reviewer rejects those lists.
A placeholder such as `MODE` confirms only that the switch takes a value.

Exit 0 means the parser found all required option declarations. Exit 1
lists missing options. Exit 2 means the review could not produce a report.
Compare the SHA-256 values against the original captures, including line
endings. A successful parse cannot establish where the output came from,
whether it was complete, or how the server interprets its arguments.
Every report carries `verified: false`. Keep the separate publisher,
isolation and live behaviour checks in the release review.

## Check captured server replies offline

Use a disposable review model with the alias `demo`. Collect replies from
the same independently reviewed build. Use the diagnostic number-doubling
request and the streaming comparison protocol with a 64-token limit.
Keep the captures private and exclude credentials, headers other than
the media type, request text and host paths.

```sh
cargo build --offline --locked -p rlq-engine --features gateway-http --example review_server_contract
target/debug/examples/review_server_contract < captures.json
```

On macOS or Linux, supply one JSON object of at most 1 MiB with four
members. Each member contains exactly `status` (integer), `content_type`
(string) and `body` (the original UTF-8 response body as a JSON string).
Preserve the stream line endings and final blank line.

| Member | Reply |
| --- | --- |
| `loading` | Health check during startup, HTTP 503 |
| `ready` | Health check after loading, HTTP 200 |
| `diagnostic` | Non-streaming diagnostic reply with token evidence |
| `stream` | Streaming comparison reply through usage and the final marker |

Exit 0 means all four response formats matched. Inspect `answer_correct`
separately. A valid response can contain a wrong answer. Exit 1 identifies
a mismatch in the report. Exit 2 means no usable review was produced.
Compare `captures_sha256` to the exact input file and `body_sha256` to
the original bodies. This offline comparison cannot verify peer identity,
transport, performance or isolation. It never starts a server or authorizes
a release.

## Prepare an unsigned runtime inventory offline

On macOS or Linux, build the maintainer tool from the repository root.

```sh
cargo build --offline --locked -p rlq-engine --example prepare_inventory
```

Prepare one JSON review request for each archive. Obtain the stable tag,
full commit, asset name, compressed byte count and SHA-256 independently of
the copy being examined. For a binary, check the target and minimum OS against
release evidence. Include `publisher_sha256` only when the publisher supplied
that digest. A local checksum alone cannot establish publication history.

This example describes the inert [Mac test archive](../crates/rlq-engine/src/archive/stored/stage/tar.bin).
It cannot run a model.

```json
{
  "release": "v1.2.3",
  "commit": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
  "asset": "llama-v1.2.3-bin-macos-arm64.tar.gz",
  "asset_bytes": 389,
  "asset_sha256": "b9e6d43c39c4b85a0b790d8ce2717f3e637584c955f6ec0fedde93e98797d0e2",
  "target": "macos-arm64-metal",
  "minimum_os": "13.3"
}
```

Use the exact archive filename in a physical directory with no links in
the path. For the source archive use `source.tar.gz`, omit `target` and
`minimum_os`, and use the independently verified source size and digest.
The source must have the matching `llama.cpp-<commit>/` root.

With a fresh private review directory, run the following from the repository
root. Replace the paths and use `source.json` for the source request.

```sh
(
  umask 077
  set -C
  target/debug/examples/prepare_inventory /absolute/archive-directory \
    < /absolute/review/request.json > /absolute/review/engine.json
)
```

Require exit 0 and compare the SHA-256 printed on stderr with the saved
file. Discard incomplete output on failure. Exit 2 means the tool could
not read, validate or emit the inventory. Check the request (maximum 4 KiB),
the file identity and the supported archive format. No member is extracted.

Review every member, digest, role and target before any separate signing
decision. Preserve the exact bytes, including the absence of a trailing
newline. The inventory cannot establish whether a binary was built from
the stated source. Signing, installation, capability approval and live
qualification remain separate. Never add generated entries directly to
the compiled approval lists.

Run `python3 -B tests/prepare_inventory.py` to check the three inert archives.
With the debug CLI and Python cryptography installed, add `--matrix` to
test independent disposable signing, offline installation and readback of
the source and all 17 targets. The test uses no production signing material.

## Review a signed runtime set offline

Before distributing a signed set, check the selected archives together on
macOS or Linux. From the repository root, with the locked dependencies cached,
build the reviewer and try the disposable test. The test needs Python’s
`cryptography` package and creates its own signing key.

```sh
cargo build --offline --locked -p rlq-engine --example review_runtime_set
python3 -B tests/review_runtime_set.py
```

For a real review, obtain the stable release tag, full lowercase commit and
Ed25519 **public** key independently of the bundle. Keep the original
signed JSON bytes unchanged. Use an absolute directory path without symlinks.
The directory must contain `source.json`, `source.json.sig` and `source.tar.gz`.
Each selected target has its own subdirectory named by target ID containing
`engine.json`, `engine.json.sig` and the archive named in that inventory.

Save a JSON request of at most 4 KiB outside the bundle. This example uses the
[inert test set](../crates/rlq-engine/src/archive/stored/reviewer/tests.rs).
Replace all four values for a real release.

```json
{
  "release": "v1.2.3",
  "commit": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
  "verify_key": "ed25519:rpiELS7o7vDCYbcic0caIWZD51vd/p6rpl64r3lPjjc=",
  "selection": "macos-arm64-metal"
}
```

Choose `standard` for all five standard targets, `extended` for all 17, or
one [target ID](../crates/rlq-engine/src/release.rs). A CUDA selection
includes its matching runtime companion. A `-cudart` companion cannot be
selected alone. The reviewer checks only the selected targets and source.

```sh
target/debug/examples/review_runtime_set /absolute/signed-bundle \
  < /absolute/review/request.json
```

Require exit 0 before using the JSON on stdout. Exit 2 means the reviewer
could not read, validate or emit the report. Discard any partial output.
Check the request, signatures, archive names and digests, and repeat the
review if a selected file was replaced, even with identical bytes.

Compare `signer_sha256` with the SHA-256 of the 32 decoded public key bytes.
Check the release, commit, source and target inventory hashes, archive hashes
and byte counts against independent records. A true `publisher_digest` means
the signed inventory included a matching checksum. Confirm its origin separately.
Each target also reports its declared minimum OS, library count and hashes
for the server and quantizer when present.

Check `static_dependencies` separately for every selected target. A
`matched` result means the static parser recognized the images and resolved
the imports it checks. An `unresolved` result can indicate a missing library,
an unsupported image layout or a parser limit. The reviewer buffers at most
one executable or library at a time, up to 64 MiB. A larger image leaves
dependency review unresolved while the archive integrity check continues.
`unsupported` means there is no parser for the target. Exit 0 alone does
not establish a dependency match.

For matched standalone targets, `server_startup_bytes` and
`quantizer_startup_bytes` count the respective executable and its reachable
bundled startup libraries once each. These are file sizes. They exclude
system libraries, runtime allocations, deferred loads and model weights.
A missing executable, incomplete dependency review or separate CUDA runtime
companion leaves the corresponding size null.

For matched Linux CPU servers, `linux_server_imports` lists the allowed
system library names required by the server and its bundled startup
dependencies. An empty list means none were found. A null value means
the review could not provide this check for the selected target.
On a matching Linux architecture, `native_loader_resolved` checks the
local interpreter and stable, unambiguous resolution of those names.
False blocks use on that host. Null means no host check ran. True does
not establish symbol compatibility or grant execution. Repeat the review
on the destination machine.

The reviewer reads the archives without extracting, installing or launching
them. The report always says `execution: false`. It cannot prove build
provenance, loader compatibility or isolation. Keep execution approval and
live qualification separate.

## Stage 1 emergency kit

Ship a minimal, versioned, offline-capable `rlq-recover` utility using the same least-privilege verification and recovery actions. It must not require the main program, catalogue, online registry, existing user account with a service or original signing key. Keep the codec boundary documented and reproducible. Offer the kit at creation and copy, identify missing targets and include storage cost in the plan. Supply through offline installation media or explicit approved acquisition. Never fetch automatically when opening a vault.

For inert offline media, bind the manifest, signature and archive to their original file identities during verification and installation. Read only the declared archive length after checking its size. Before each archive append, recheck the approval deadline, profile, writer, source directory and files, recovery directory, staging directory and staged private metadata. Use the private stream writer to reject a moved, linked or exposed archive before sending the next chunk. Before promotion, recheck the source path, all three source files and the exact private staging inventory. After the exclusive rename, verify the promoted directory and all three file identities as well as the signed bytes. Reuse requires the same private inventory checks. Apply the existing vault mount restrictions to stored data. Never execute files in place.

For an existing Unix vault, `vault add-kit --kit DIR --kit-key KEY` uses
the same offline verification, approval and guarded writer as creation.
Bind the reviewed vault descriptor, root and recovery directory. Require
fresh source and key arguments even for a saved plan. Check capacity in
the planner, under the writer lock and before promotion. At 256 kits,
permit verified reuse only.

The Unix `vault kits` command lists up to 256 unverified kit IDs without
reading an archive. With `--verify-key KEY` require a single kit or a full
lowercase manifest digest supplied with `--id ID`. Verify the selected
folder against the signed manifest digest, exact private membership,
original file identities, vault generation and independent key. Recheck
membership and file observations after hashing. Report the archive size,
SHA-256, declared targets and missing targets only on success. Do not
extract, execute, establish launch trust or record a readiness claim.

The experimental Windows `vault kits` command requires an explicit drive
path. It lists IDs without reading archive contents. With a separate public
key it checks the selected signed manifest, exact folder contents, file
identities, length and digest on local media. It checks the vault descriptor,
writer marker, journal and recovery inventory independently of damaged model
records. This read-only result does not attest to Windows permissions, install
a kit, establish execution trust or qualify recovery. Unix installation and
reuse continue to require their private storage checks.

Include supported target binaries, their signed manifest, public verification instructions, format references, both golden vectors, buildable source, Cargo.lock, all permitted vendored dependencies for an offline build with a compatible toolchain, notices and build steps. Provide an independent trust path for binaries. Avoid a circular dependency on the damaged vault. A missing or untrusted kit must be reported as such. Do not claim offline recovery readiness merely because the model is intact.

The independent tool inspects a model path, checks exact content, accepts separately obtained evidence and optional donors, and recovers to a distinct clean folder without altering sources. For example, support `rlq-recover verify <model-folder>` and `rlq-recover restore <model-folder> --from <other-model-folder> --to <new-folder>`. Use the same plans, approvals and codes. It can output a verified standalone original folder with intact signatures without registering a destination vault. Verify on a clean machine after removing all installed application binaries, hiding the local catalogue and disabling external networking. Also test the documented build independently.

### START-HERE.txt content

Generate through locales. Keep Stage 1 text limited to shipped functionality. The following is a template. Fill in actual target and licence information rather than promising unavailable files.

```text
This drive holds AI models saved with Reliquary AI.

FIND YOUR FILES
Open models, choose the model and version, then open files.
Read README.txt for the source, licence and missing parts.
Programs such as llama.cpp and LM Studio can open compatible GGUF files.
Never run scripts from a model folder.

CHECK THE FILES
Open a terminal in the folder containing SHA256SUMS.
Linux     sha256sum -c SHA256SUMS
Mac       shasum -a 256 -c SHA256SUMS
Windows   Use the PowerShell instructions in recovery/VERIFY-WINDOWS.txt.

RECOVER A DAMAGED COPY
Read recovery/README.txt. Use a trusted recovery program.
If the drive reports read errors, recover to a different healthy drive.
Repair data can fix limited damage. Keep a second checked copy elsewhere.

A checksum confirms matching bytes. It cannot tell you who to trust.
Keep independent verification records away from this drive.
```

New vaults include the Windows checksum guide as plain text in the recovery
folder. The private rehearsal includes the same bytes as VERIFY-WINDOWS.txt
in the signed kit inventory and in its offline source. Verify the guide
independently before use. Creating a vault does not install PowerShell or
execute the instructions. Windows Server 2022 passed the Windows PowerShell
5.1 examples. Windows 10 qualification is pending.

Windows instructions must work with the built-in Get-FileHash -Algorithm SHA256 -LiteralPath command. Show a single-file comparison and a tested all-files method reading UTF-8, preserving paths containing spaces, validating containment and rejecting malformed or missing lines, links, missing files and mismatches with a nonzero result. Never execute values read from a manifest. Test with a non-ASCII filename on the minimum target PowerShell version.

From Stage 2 prepend instructions for double-clicking Start on Windows.cmd or Start on Mac.command and running `sh start-on-linux.sh` on Linux. Describe independent verification, warnings shown by the OS, compatible hosts, supported engine folders and manual use without the main program. Never direct users to disable OS protections.

## Packaging and release ownership

- Use cargo-dist or its tested compatible release to prepare Windows x64 installer and ZIP, macOS arm64 and Intel distributions, Linux x64 and arm64 static musl builds, Homebrew formula and cargo install reliquary-ai packaging. Verify target limitations, bundled assets and native dependencies. Validate archives on clean systems before making claims.
- A pre-existing reliquary on PATH may belong to another product. Never overwrite it. Offer installation of only rlq. Also handle rlq collisions explicitly. Test installer and package-manager behaviours separately. When a package manager cannot safely select a binary, provide the tested alias-only installation command and abort conflicting installs.
- Produce per-artifact hashes, release signatures, SBOM, build provenance, applicable licences, source notices and verification instructions. A rehearsal uses disposable test signatures only. Test missing signatures and a changed executable plus changed adjacent checksum. No silent updater. `reliquary --version` is offline. `reliquary --version --check` checks new version information only when explicitly requested and configured.
- Use semantic versioning. Vault format, repair format, action schema and program versions evolve independently. Keep a read-only sealed fixture per released format. New readers must read all older formats. Migrations require written plans, verified backups, compatibility tests and authorisation. Never mutate original signed evidence in place to upgrade.
- Maintain README, SECURITY.md, CONTRIBUTING.md, LICENSE, CHANGELOG.md and NOTICE as needed. Record a private release checklist including outstanding limitations. Do not copy competitor code without licence review and required attribution. Optional benchmarking may compare [darsay](https://pypi.org/project/darsay/), [ModelArk](https://github.com/Auspex-Aerie/modelark), [llm-preserver](https://github.com/bbirkinbine/llm-preserver), [model-mirror](https://github.com/xlr8harder/model-mirror) and [PAR2](https://github.com/Parchive/par2cmdline) under identical documented conditions. Avoid unsupported claims of uniqueness.

### Local macOS app installation

The [Finder installation](../desktop/README.md#install-and-update-the-mac-app) builds for the current Mac. It targets only `~/Applications/Reliquary AI.app` in an existing user-owned Applications directory. The directory must exclude writes by other users. The installer leaves existing entries untouched, keeps the bundled MCP command private to the app and makes no shell or updater changes.

On a Mac with Apple’s Command Line Tools, the pinned Rust toolchain and the locked Cargo dependencies cached, run the disposable installation test from the repository root.

```sh
python3 -B tests/mac_app.py
```

The test invokes `./desktop/run --install` with a disposable home and Applications folder, keeping the existing Rust and Cargo caches available offline. It checks the app name, icon, bundled scripts and executables. Before and after moving the bundle, it checks CLI version output, worker shutdown on closed input and, on Apple silicon, the native diagnostic consent helper. It checks that the relocated host can read its own resources and rejects a missing gallery module even when launched from the checkout. It also exercises existing apps, regular file collisions, symbolic links and a writable shared folder. Shell startup files and user commands must stay unchanged. It does not open a gallery window.

The native copy test uses a private pasteboard to check cancellation, an intervening permission change and the two approved Finder references. The relocated host must reject missing, edited, group-writable, symlinked and hard-linked recovery files. The saved-folder verifier must match both files against digests recorded before relocation. Test cancellation and refusal of missing, modified, linked, nonregular or incorrectly permissioned files without changing the source or clipboard. Check the actual Finder paste and Verify Recovery Files menu separately on a healthy test drive. Compare the utility hash shown before copying with the saved file before use.

The rehearsal saves a disposable model, removes its original source, reopens the vault after relocation and checks both intact and damaged data against macOS `shasum`. It exports independent evidence before damage. After saving the utility and guide and removing the disposable app, the retained `rlq-recover` runs under a macOS sandbox that denies networking and access to the app, checkout and original work directory. It must reject the wrong evidence digest, reconstruct the damaged block in a new directory, verify the restored bytes and leave the detached input and evidence unchanged. This exercises a local single-architecture build. The signed emergency kit requires separate qualification.

Keep the output local. Record the host architecture, macOS version and test outcome. This rehearsal provides no distribution signature or notarization. Track Intel and Apple silicon distribution builds, signature verification and clean-machine testing separately.

### Private Linux binary checks

The `linux-static` job in `.github/workflows/check.yml` builds both command names with the default HTTPS and MCP features and builds recovery separately with no default features. Use a disposable native Linux runner with musl tools for each architecture. Keep the pinned Rust toolchain, frozen dependency graph, path remapping and release profile in that job. Never use a test CA or fixture build. The job prints hashes and starts each binary with an empty environment for its offline version check. It uploads nothing.

To inspect an existing private Cargo output tree without running the binaries, use `python3 -B tests/linux_static.py --target-dir target --arch x86_64` and repeat with `--arch aarch64`. The script reads the three binaries under each target triple's release directory. Without an architecture it runs synthetic checks only. It checks the [ELF program headers](https://gabi.xinuos.com/elf/07-pheader.html) and [dynamic entries](https://gabi.xinuos.com/elf/08-dynamic.html), allowing static PIE relocation metadata while rejecting an interpreter, shared library requirements, search paths, writable code and executable stacks. It also checks for local paths and fixture markers. Use this on a private trusted build directory. The hashes describe local outputs only. Native qualification, package inspection, independent verification of release signatures and clean installation remain separate requirements.

### Private Cargo packages

With dependencies cached, run `python3 -B tests/cargo_package.py` from the checkout after a workspace build. It uses temporary installation prefixes. It checks archive contents, internal dependency pins, external checksums against the workspace lock, both command names, conflict refusal, separate alias installation and recovery. The trial builds from Cargo archives by package name through an offline directory source. It does not reserve a package name, contact a registry or qualify a public installation.

To retain a private build for inspection use `python3 -B packaging/cargo_release.py target/private-cargo` with a new destination. Cargo vendors the locked dependencies offline, packages each of the seven required libraries in dependency order and verifies the `reliquary-ai` command package. The auxiliary agent crate is outside the CLI dependency graph. The staged manifest keeps release overflow checks and stripping. All packages retain `publish = false`. The eight archives are under `build/package`. Keep the build directory private. Its `sources.toml` contains a machine-local path.

For a separate rehearsal use only the generated local source configuration and a new private installation prefix. Inspect `command -v reliquary` and `command -v rlq` before adding a directory to PATH. Stop if both names are occupied. If only one name is free, use the corresponding single-command form. Never use `--force`.

```sh
cargo --config "$BUILD/sources.toml" install --frozen reliquary-ai --root "$NEW_PREFIX" --bin rlq
cargo --config "$BUILD/sources.toml" install --frozen reliquary-ai --root "$NEW_PREFIX" --bin reliquary
```

When both names are free, omit the `--bin` selection to install both. For standalone recovery choose a separate empty prefix and append `--no-default-features --features recovery-tool --bin rlq-recover` instead. Keep the independently verified recovery kit and evidence on separate storage. The package rehearsal does not provision that kit.

### Private Homebrew formula

Prepare an unpublished tap draft using `python3 -B packaging/brew_formula.py < verified-archives.json`. Save the output as `reliquary-ai.rb` in a new private staging directory. The input object maps each of the four macOS and Linux target triples in `packaging/brew_formula.py` to a two-element array containing an HTTPS tar.gz URL and its lowercase SHA-256. Obtain these values from independently authenticated release evidence. The generator checks the input structure. It does not authenticate the operator, registry, host or signatures. The native archives must have the layout produced by `native_package` in `tests/rehearsal.py`.

The [Homebrew formula](https://docs.brew.sh/Formula-Cookbook) keeps programs in the package's private `libexec` directory. It checks the target and each program against the archive provenance before installation. Nothing is linked into the shared command directory. After an approved installation use `"$(brew --prefix reliquary-ai)/libexec/rlq" --version` to select only the short command. Never force-link or overwrite an existing command. No tap has been published.

Run `python3 -B tests/homebrew.py` on macOS for generator checks. For a disposable native installation trial add `--install "$HOST_ARCHIVE" "$TRUSTED_SHA256"` using only a separately authenticated private host build. The fixture copies the Homebrew code and portable Ruby into a temporary prefix, checks its configuration path and trusts only the generated local formula in the disposable profile. It tests a changed archive before installation, then checks all files, version output, collisions and removal. The separate `--api` mode tests staging, rejection of mismatched build records, the install method and version tests through Homebrew's Ruby API. Full package-manager installation, linking behaviour and removal require the ordinary trial on a supported toolchain.

### Private archive preparation

Use a trusted [cargo-dist](https://axodotdev.github.io/cargo-dist/book/install.html)
0.34.0 executable. Set `RLQ_DIST` to its absolute path. The packaging scripts
check its reported version. Verify the tool independently before running it.

Run `python3 -B tests/dist_archives.py` to check the five-target manifest
and exercise four tar.gz layouts and the Windows x64 ZIP with inert inputs.
For an additional native Unix test, append the path to a trusted private
rehearsal archive and its independently verified SHA-256. Use only controlled
builds because the packaging tool can inspect native linkage.

The rehearsal builds the two application commands and the offline recovery
tool separately. It uses a [custom build](https://axodotdev.github.io/cargo-dist/book/custom-builds.html)
to package those exact files with the licence, documentation, dependency
inventory, notices and source and build evidence. The temporary workspace
has no publishing workflow. It checks the target, checksums, member paths
and contents, then normalizes archive metadata before computing the digest
used for the test signature. Only the final archive matches that signature.
The layout tests do not qualify a Windows installer, native startup on
other platforms or a release signing identity.

### Private x64 Windows installer rehearsal

On a controlled packaging host with cargo-dist 0.34.0, msitools 0.106
(including wixl), clang and the Rust toolchain, run
`python3 -B tests/windows_msi.py`. This builds three unsigned MSIs with inert
x64 console programs and checks their tables and extracted files. It never
installs or runs the payload.

For a trusted private build, stage the three Windows executables, README.md,
LICENSE, SECURITY.md, THIRD-PARTY-NOTICES.txt, dependencies.json,
source-digests.json and provenance.json together. Use the private rehearsal
record with version, Windows target, output hashes keyed by full executable
name and both inventory digests. Run these steps only in private storage.

```sh
python3 -B packaging/windows_package.py prepare "$STAGE" private.zip
python3 -B packaging/windows_package.py build private.zip "$TRUSTED_SHA256" short private.msi
```

Authenticate the ZIP digest independently before the second step. Choose
`short` for rlq, `long` for reliquary or `both`. Each choice includes
rlq-recover. Each uses a separate Program Files directory keyed by version,
choice and archive digest prefix. No PATH changes or custom actions are
included. Both installer sequences use [AppSearch](https://learn.microsoft.com/en-us/windows/desktop/Msi/appsearch-action)
with a [directory lookup](https://learn.microsoft.com/en-us/windows/win32/msi/drlocator-table)
before launch conditions to check for an occupied directory on first install.
This is a preflight check. Native collision handling, concurrent directory changes,
repair and removal need disposable Windows trials. Neither the printed hashes
nor these checks supply a trusted production signature.

### Local rehearsal storage

Run `python3 -B tests/rehearsal.py` with at least 5 GiB free. The working directory under `target/.building-*` contains temporary builds and incomplete results. Use only the final `target/rehearsal-*/verified` directory printed after the checks succeed. Abrupt process termination can leave temporary data. The final directory retains test signatures, both archives, manifests, test verification material and any tested offline media. The extracted source tree, Cargo build and cache are temporary. Test signatures have no production authority.

## Stop for the owner

1. Before publishing a repository, release, package, website, installer, formula, public report or other external artifact. Keep commits local until explicitly authorised to push.
2. Before creating accounts, buying certificates, using credentials or using production signing keys. The owner creates the organisation and repository, confirms marks, domains and registry choices, obtains signing identities and holds release keys.
3. Before changing the frozen vault or repair contracts, in particular any change after Stage 1 ships, or changing protected product/security requirements. Never ship a silent downgrade.
4. Before introducing any dependency outside the licence allowlist. Do not bypass the check by embedding or vendoring it.
5. For the owner's Stage 3 language choice and recruitment of five testers. Use non-personal fixtures until those inputs are available.

Do not make legal predictions or unsupported guarantees. Respect actual licence and source conditions. A missing external verification or approval stays visible as pending. An agent may prepare safe local artifacts and evidence while waiting.
