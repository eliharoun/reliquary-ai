# Stage 2 • Run offline

Begin only after Gate 1. Keep engine acquisition, verification, execution and evidence separate. Offer to store engines on the next save after this stage ships. State the incremental bytes first. A user can preserve a model without engines. Do not fetch a missing runtime during an offline run.

## Engine bundles

1. Resolve the newest appropriate stable official llama.cpp release, excluding nightlies, prereleases and ambiguous matches. Match a live, versioned table of target OS, architecture, minimum OS, backend and archive type. Check the release and CLI assumptions in RELEASE.md. Record release tag, full commit, asset names, sizes, available publisher digests and the program's own SHA-256 values. Never silently select a different architecture.
2. Standard offers Windows x64 CPU and Vulkan, Apple Silicon macOS and Linux x64 CPU and Vulkan. --all adds available Linux arm64, Windows arm64 and NVIDIA CUDA builds. Offer the Linux arm64 build explicitly to that target. Clearly list unsupported targets and fail a promised bundle when required items are absent. Intel Macs can store and use a separately selected compatible local provider. Never imply that an unavailable binary is bundled.
3. Store `engines/llama.cpp/<version>/<target>/` including engine.json, executable, required libraries, licence notices, asset inventory and repair set. Store source.tar.gz at version level including conversion scripts, with checksums and recovery coverage. Give each signed asset set an explicit root and canonical file list using the same block geometry as models. Preserve versions referenced by proven runs and lift that retention only by explicit action after a clear consequence.
4. Download in staging. Reject absolute paths, traversal, links, devices, duplicate destinations, conflicts with reserved host files, unexpected executable roles and unbounded extraction. Enforce maximum expanded bytes, entry count, depth and per-file limits using both metadata and streamed totals. Never execute archive installers. Verify the expected inventory and all publisher digests available. Record missing upstream evidence visibly.
5. Verify the bundled program, launchers, runtime and transitively loaded libraries against signed manifests whose trust comes from outside the writable drive. Use release verification material in a separately trusted application or an independently confirmed signer. A checksum beside an executable is insufficient. Do not automatically run unverified components. A brand-new host must have an OS-trusted signed entry point or an explicit independent verification step. No script can authenticate itself after launch. Document the trust boundary in START-HERE.txt.
6. Copy a verified runtime into an isolated user-only local cache to support no-exec or slow media. Reverify manifest, binaries and dependencies before every launch, including cached versions. Restrict search paths and working directory to trusted locations. Never load libraries from a model folder. Cache keys include content digests, target and backend. A cache change invalidates proof.

### Private cache creation and reuse

The Mac gallery uses the connected drive and an existing private profile. A dedicated offline review binds the drive, exact installed target, version, independently supplied signer and action. Creation and reuse require the signer fingerprint. Both removal actions require typing the complete operation ID from the current review. The renderer checks the destination and expected cost against the action before offering approval. A cache remains a private data copy and confers no authority to execute the payload.

Bind the copy to the reviewed source file stamps, including the signed inventory and signature. Revalidate the named vault, local profile, lock and approval time bounds during copying. Check the original stamps and the pending tree again before the exclusive rename. Recheck the source stamps and final cache before reporting either creation or reuse. Leave failed partial copies separate.

### Interrupted private cache removal

Bind cache plans to the original signed files and their physical stamps. For removal, also bind the cache root, directories, remaining files and their stamps. Under the private lock, verify the complete copy and original again. Rename the cache without overwriting to `.removing-engine-cache-<key>` in the same profile before unlinking. A pending removal prevents retiring another copy under that name.

The separate `--finish-removal` preview derives the name from the independently verified original. The folder name cannot prove a previous deletion. Require explicit permanent approval for the exact surviving selection. Accept only a suffix of the sorted signed file list and the full directory set, or, once all files are gone, a prefix of the sorted directories. Verify each surviving digest, refuse links or unlisted members and bind empty directories too. Recheck the private lock, profile, deadline and vault during deletion. Check each original file stamp before removing its duplicate. A new active copy is outside this selection. Never infer permission to remove incomplete cache builds or previously damaged active copies.

### Online metadata consistency

The explicit online inventory checks the stable release metadata before looking up the exact tag under the official repository. Recheck the selected vault generation, profile and local host before the release, tag reference and optional annotated tag requests and after the final lookup. A lightweight reference must point directly to the full release commit. An annotated reference requires a matching object ID and tag name, and its immediate target must be that same commit. Nested tags, branch targets, redirects and mismatches stop the check. Construct all request paths locally and ignore URLs inside the reference. Only public version and annotation identifiers enter these requests. The offline inventory never needs this lookup.

With a supplied verification key, compare authenticated inventories for the exact latest version only. Check both source and target commits against the tag. Check each target against the corresponding published archive name, size and available SHA-256, even if another target is unavailable. Reject conflicting evidence with exit 6 and `ALTERED`. Do not infer which side changed. The original package checksum comes from the signed inventory. The comparison never reconstructs a package from extracted files or treats a matching checksum as executable trust.

The result includes `source_commit_matched` when a signed source was compared. Target `release_comparison` values are `sha256_matched`, `no_digest` or `unlisted`. The last two indicate missing evidence. Omit the field for offline, unchecked and other-version inventories. Keep the recorded `publisher_digest` flag independent of the current online result. Incomplete bundles still expose no candidate URLs.

Run `python3 -B tests/runtime_release.py` with the normal HTTPS debug CLI for a disposable live check. Valid metadata can still describe an incomplete release. Independent signing trust and loader checks remain mandatory.

## Capacity and fit

Reject a repeated tensor name across files of the same split GGUF variant during fit, LM Studio validation, ready sealing and chat input review. Separate variants can reuse tensor names. Bound the combined inventory to one million tensor names across split variants of one model. Single-file variants keep the individual parser limit. Plain archive storage remains available.

Check attention metadata across every shard of each weight set. If any shard declares nonstandard attention, report only a rough estimate for that set and withhold launch eligibility. A context above a known limit excludes that set from estimates. Preserve other results and never substitute a different set for the requested entry.

Compute with checked arithmetic, bytes and a default headline context of 8,192 tokens capped to supported context. Use actual requested settings for launch. Include all selected weight shards and relevant auxiliary components. Explain working memory, temporary disk and graphics estimates separately.

```text
head_size = attention.key_length or embedding_length / attention.head_count
kv_bytes_per_token = sum over layers of (kv_heads * head_size * 2 * 2)
kv = kv_bytes_per_token * context
minimum = max(ceil(weights * 1.2), weights + kv + 1 GiB)
usable_system = total_system - max(2 GiB, 10% of total_system)
```

Use architecture-prefixed GGUF keys. Handle scalar and per-layer head counts. Validate divisor, exact dimensions, layer counts and key/value sizes. For unknown designs, sliding windows, unequal key/value dimensions, MLA or recurrent layers use a qualified estimate from weights × 1.2 plus known extra components. Never present this fallback as a guaranteed upper bound. Reassess with available memory at launch.

Use sysinfo, then an authorised verified engine's --list-devices where present. Parse version-tested output such as `Vulkan0: AMD Radeon ... (16368 MiB, 15900 MiB free)`. Otherwise use an authorised local nvidia-smi when available or memory only. Never sum device listings for the same physical card or assume unsupported multi-GPU splitting. On Apple Silicon the GPU share heuristic is 75% of unified memory. Count shared memory once. Distinguish dedicated memory from integrated memory on other hosts too.

| Result | Rule |
| --- | --- |
| Runs well on this computer | Fits eligible dedicated graphics memory after 1 GiB reserve, or the usable Apple GPU allowance. Label as estimate before measurement. |
| Runs, but slowly | Fits usable system plus supported independent graphics allocation with the actual backend and placement. |
| Too big for this computer | Explain approximate required free memory and offer a smaller saved model or shorter supported context. |

For a whole-vault fit report, suggest the lowest estimated memory requirement among other confirmed, declared chat entries that fit the same budget at exactly the same context. Exclude rough estimates and break ties by model ID. The suggestion concerns memory only. A scoped query must not scan additional models for suggestions.

fit without a model lists all. Parse --on descriptions such as “32GB Mac”, “16GB laptop” and “RTX 4090 + 64GB” using versioned data. Unknown descriptions need clarification. Do not predict tokens per second. Record measured output only. On approved local state update compare a local hardware fingerprint to past capacity and display newly runnable models once on a new or stronger host. Never send or put this fingerprint on a portable journal. Pure read-only openings must remain non-mutating.

### Supplied device listings

On Linux, `rlq fit --probe-nvidia SHA256 --dry-run` previews a single query in the selected vault context. Supply a lowercase digest from an independently trusted installation record. Trust extends to the system loader, libraries and driver. A digest taken from an unknown local executable cannot establish that trust. To estimate one model, include its name and `--nvidia-device nvidia0 --device-memory dedicated` or use `integrated` for shared memory. Without a selection the result lists device rows only. Ordinary fit never launches a tool. A terminal requires an explicit yes. A script can review the plan and use `--apply-plan FILE --yes`. The CLI stores a local receipt and action history without device readings.

The query uses only the open, digest-checked /usr/bin/nvidia-smi with fixed CSV arguments. Require non-root execution, root-controlled directories and a single-link regular native ELF file without set-ID or group or other write permissions. Recheck the image and its identity at approval. Require procfs descriptor inspection, close-on-exec for additional descriptors and the TCP and UDP Landlock layers on the spawning thread. This does not establish full offline isolation. Pass no model paths, personal settings or raw caller arguments. Fail on stderr, unsuccessful exit, timeout, excess output or invalid rows. The estimate remains hypothetical because memory placement is supplied by the user. If these requirements cannot be met, use ordinary memory estimates or a redirected listing.

The read-only `fit --list-devices-stdin` action takes a complete redirected listing without a vault. It returns only validated backend IDs, total bytes and free bytes. IDs are local to this listing. No card names, raw output, estimated device count or combined memory figure are retained.

To combine a supplied row with detected system memory use `fit --device-stdin ID --device-memory TYPE`. Use unified with Metal on Apple Silicon, or dedicated or integrated for non-Metal rows on other systems. Keep the detected RAM total and current availability. Only one row can contribute. A supplied row leaves the estimate hypothetical and cannot be remembered, count as proof or authorise execution.

For read-only hypothetical comparisons, `fit --on` can take `--device-stdin ID` with redirected input. Require the complete newline-terminated UTF-8 stream, up to 16 KiB and 32 unique rows. Validate every row, including unselected devices. Reject malformed identifiers, missing selections, unsupported layouts, overflows, free memory above total and ambiguous memory placement. Never store labels or infer eligibility from their contents.

The parser follows the [llama.cpp listing printer](https://github.com/ggml-org/llama.cpp/blob/master/common/arg.cpp) for CUDA, Vulkan and Metal and [NVIDIA selective CSV](https://docs.nvidia.com/deploy/nvidia-smi/index.html) for `index,memory.total,memory.free` in MiB without header or units. NVIDIA indices use the nvidia prefix only in the selector. Never equate indices across backends. For Apple unified memory, the supplied free amount can only lower the usual allowance. A declared integrated device adds no separate budget. A declared dedicated device uses one row with the existing reserve.

Only supplied data is supported here. Live probe authorisation, successful process exit, timeout enforcement and compatibility against specific trusted builds must be checked independently before using a listing for local detection. The supplied data path is excluded from remembered capacity, agent tools and execution decisions.

### Hypothetical graphics profiles

The version 2 description table in `crates/rlq-fit/src/profiles.rs` separates desktop and laptop capacities for the listed RTX 40 and 50 series models. Capacities were checked against the [desktop comparison](https://www.nvidia.com/en-us/geforce/graphics-cards/compare/) and [laptop comparison](https://www.nvidia.com/en-us/geforce/laptops/compare/). An unqualified name defaults to desktop. Use a laptop suffix on the system or a Laptop GPU label on the card for a mobile profile. Unknown models, conflicting form factors and ambiguous capacities require clarification. Explicit VRAM accepts a single device without relying on its name.

The optional `graphics_profile` distinguishes desktop, laptop, dedicated and integrated inputs. The optional `graphics_free_bytes` applies to dedicated memory only and can be zero. The usable amount is capped at total graphics memory before subtracting the reserve. Never pool GPUs or assume split placement. Integrated graphics have no independent memory budget. The Mac heuristic remains separate. Local detection retains the original capacity record so a hypothetical table update alone cannot trigger a hardware-change notice.

## Static runtime selection

The CLI supports a read-only run check using an independently supplied `--verify-key` and an optional exact `--engine-version`. The model must first pass the normal integrity, readiness and fit checks. The current target policy uses Metal on Apple Silicon and CPU on Ubuntu x64 and arm64. Ubuntu product versions are compared only on Ubuntu. Other distributions, acceleration backends and Windows require separate qualification.

Examine stable versions in descending numeric order or constrain the search to the exact pin. Require private files, the signed target, signed source, matching commit, valid recovery sets, a supported minimum OS and matched static imports. Missing targets and ineligible platforms cannot become candidates. Stop on authentication or integrity failure. Matching static evidence provides no permission to run. The result reports both loader verification and launch authorization as false. A future launch must check the actual bytes again and honor prior generation evidence.

The verified target manifest supplies exactly one server and all declared libraries to a private, non-serializable code selection. The optional command-line program and notices still undergo inventory verification and stay outside the watcher’s executable allowlist. The run preview shows the server SHA-256, number of signed libraries and combined server and library bytes. The full cache estimate also includes other verified files. No report can be parsed back into the selection.

Static inspection follows required imports from the server through bundled libraries. These include Mach-O strong, upward and re-exported loads, ELF DT_NEEDED and ordinary PE imports. Weak and lazy Mach-O loads still undergo validation but add no startup requirement. An unresolved graph or more than 65,536 required import edges prevents verified selection. Only the count of required libraries appears in the preview.

For the Apple Silicon target, require a thin arm64 image using two-level dynamic linking and position-independent executables. Validate the declared layout against the macOS SDK definitions in `mach-o/loader.h`. Reject executable stacks, overlapping or unaligned memory segments, overlapping file-backed ranges, writable code, executable data and out-of-bounds sections. The supported layout places the commands in read-only executable `__TEXT`, has a single instruction section named `__text` and ends with read-only `__LINKEDIT`. Executables require an inaccessible page-zero region and an aligned entry point with at least one full instruction inside `__text`. Check file-backed linker tables for overlap, symbol counts and containment before the terminal signature region. The static pass checks the location of the signature. The watcher verifies its validity and publisher separately.

Run `python3 -B tests/macho_inventory.py` on macOS with the system compiler. The test binds modified server and library fixtures to fresh signed inventories and checks for unresolved dependencies. It never launches those images. A match says nothing about the contents of individual fixups, dynamic library requests during execution or OS trust.

For Linux and Windows, check the entire declared memory range of each load segment or section separately from the bytes available for imports. The supported layouts use ordered non-overlapping file ranges and separate virtual regions at a minimum 4 KiB granularity. Reject writable executable regions. Require a nonzero program entry point in file-backed executable bytes. A library may omit the entry point. Any nonzero ARM64 entry must be aligned and have room for a full instruction.

For ELF64, require an explicit non-executable GNU stack, aligned load mappings, and matching file offsets for the interpreter and dynamic table. If PT_PHDR is present, require a single read-only declaration consistent with the mapped program headers. Reject text relocations declared by DT_TEXTREL or DF_TEXTREL. For PE32+, check section and file alignment, image and header sizes, dynamic-base and NX compatibility flags, and the complete data directory ranges. Treat the certificate directory as a separate file range beyond section data. These rules describe the supported subset. An unsupported layout leaves static dependencies unresolved.

Run `python3 -B tests/cross_inventory.py` with Clang and rust-lld. This compiles and links inert x64 and ARM64 fixtures for both formats. Each mutation gets a freshly signed inventory. Only the host verifier runs. These checks do not authenticate a publisher, bind runtime relocations or establish native loader behaviour.

The private watcher requires every such library in its mapping observations alongside the server. Linux checks executable mappings. macOS uses file-backed text observations that cannot prove execution permissions. Neither snapshot detects every transient load or establishes OS trust. These checks grant no execution permission.

The watcher accepts that internal selection, binds its relative paths once below a canonical payload root and rechecks the files. It cannot accept separate program or library overrides. The selection alone does not establish a trusted signer, a protected executable directory or the contents of a loaded process. The production owner handoff remains unavailable.

### Text model inputs

After a full check and a preliminary fit, the local run preview and offline drill recheck the independent local pin, signed copies, directory identity and file stamps against that check. The same GGUF selection rules used during sealing must reproduce the signed entry as the first shard of one complete variant. The first shard must provide tokenizer and chat template metadata. Signed weight roles must agree with classification. The text watcher receives only the ordered weights. It cannot take a caller-defined list of paths. Projectors, adapters, external templates and helper files receive no read permission through this selection.

The CLI comparison remains a preview. A host preparing a comparison with `Context::comparison` must supply an independent runtime verification key and an exact stable version. The action repeats native selection before each model starts and after it stops. Target and source inventories and cache selection must still agree. The runner must return the SHA-256 of its loaded target inventory (`engine.json`) from `start`. A mismatch triggers shutdown before any prompt. Before each prompt and before accepting its reply or passing it to the judge, the action checks file identities and metadata for both inventories and signatures along with model trust. Every start attempt requires a stop, including partial startup failures. The runner must confirm shutdown of that attempt alone. A shutdown error takes precedence and aborts the comparison. The host remains responsible for trusted execution, live process monitoring and verifying the loaded code. Matching a reported digest alone cannot establish those properties.

A trusted host can call `Reports::judge_locally` separately. It requires an independently selected sealed judge outside the comparison, a pinned native runtime, a local runner with no tools or network, and a fresh approval callback before launch. Show the judge and runtime digests, number of tasks, settings, data categories and batch size and digest. Obtain explicit consent for sending the task prompts, checks and all responses to the selected judge. Omit report titles, task and model identifiers, timing and memory fields from the judge input. The text itself may still identify a model or contain misleading instructions. Refuse incomplete trials or a judge prompt over 8,192 bytes without truncating answers.

The judge returns a permutation of the numbered slots for each task. Any malformed response ends the session without publishing partial rankings. HTML and JSON identify the suggestions as AI judgments. They never lock or replace a person's choice. Blind views omit the judge and runtime digests until the person locks a ranking. Report storage still needs separate approval. No production runner is enabled.

On Apple Silicon, with the private fixture CLI built, use `cargo test --locked -p rlq-actions --lib comparison_sealed_handoff -- --ignored` to exercise a disposable signed installation and two sealed models. The test uses a synthetic runner.

Run and comparison previews and offline drills retain the original profile identity, model location and seal binding in memory until runtime review finishes. Reopen the profile and model, require the original pin, authenticate all four seal components and compare the tree and metadata with the full inspection. Discard stale eligibility and runtime results. A failed drill recheck also invalidates the shared drive sample. These checks observe changes without acquiring a writer lock.

The private watcher repeats the model review after isolation checks before granting temporary server execution and again before spawning. The signed measurement writer checks the same profile and selection under its transaction. These checks supplement the independent weight hashes and held file checks. They cannot prevent a concurrent change after the last observation.

The preview reports the weight count, total size and context used for the fit estimate. The selected inputs retain that nonzero context, checked against the primary GGUF limit when available, and the authenticated slug. Option-like slugs and contexts outside the 32-bit unsigned range cannot be passed to the watcher. Its input digest is SHA-256 over compact UTF-8 JSON containing one array per shard in numeric order, each holding the signed vault-relative path, byte length and SHA-256. Only the aggregate digest appears in the report. The watcher must still hash every selected file before starting the child. No summary can grant execution or replace a current full check.

## Starting and supervising

- Select the exact proven runtime for this content, compatible target and backend, then the newest verified compatible stored runtime. Report missing support and offer an explicit engine update when online. Never silently replace a pinned runtime. Validate signed record, selected inputs and current model bytes before execution, especially after media changes. Refuse archive-only, incomplete, untrusted or damaged input. Do not compete with a concurrent repair.
- If measured drive throughput over 256 MiB is below 200 MB/s, offer a checked local copy when capacity permits. Measure once per device/session or reuse recent credible evidence. Include copy size and cleanup. Remove only expendable verified caches when space is short and never a sole copy.
- Spawn directly with typed arguments. Use a fresh user-private directory, a minimal environment without API tokens, proxy credentials, startup injection variables or inherited unneeded handles, and read-only access to model data. Expose only a private socket or loopback port. Supervise the complete child tree using Windows job objects, Linux parent-death handling and a watcher elsewhere. Kill on parent failure, normal exit or cancellation. Test orphan prevention.
- Intended argument contract below is conditional on the tested version. Supply optional projector only when selected. Use a private random key file, no secret in argv. Fail closed if an essential safety flag lacks an equivalent. Do not assume a given flag has the same semantics in all releases.

```text
llama-server --model <first-shard> [--mmproj <projector>]
  --host <private-socket-or-127.0.0.1> --port <free-port>
  --api-key-file <private-file> --cors-origins localhost --offline --no-ui
  --fit on --ctx-size <context> --alias <slug>
```

The private Unix watcher constructs the text server argument list itself. It uses the first verified model shard, the absolute engine.sock path in its private working directory and the separately created key file. The socket contract has no TCP port or TCP fallback. It fixes the origin to localhost, requests offline operation, disables the server UI and requests fitting. The alias matches the gateway model and comes from the signed slug. Only the selected context is supplied. There is no arbitrary argument field. The synthetic subprocess fixture checks every argument after its test harness separator. It cannot establish release compatibility. The production constructor remains unavailable pending a qualified version, loader checks and trusted handoff.

Poll `/health` over the verified private socket. Require the [documented llama.cpp health response](https://github.com/ggml-org/llama.cpp/blob/master/tools/server/README.md#get-health-returns-health-check-result). The watcher accepts HTTP 503 only with the matching loading error and HTTP 200 only with an exact success object. Require one JSON content type and no content encoding. Reject bodies over 16 KiB, duplicate keys, unexpected fields or conflicting statuses. Loading alone never extends the stall deadline. Recheck mappings and child identity before marking the socket ready. The synthetic server tests exercise this contract. Confirm compatibility independently for every qualified release. Bind readiness to this child and endpoint. Record actual progress, loading errors and memory pressure. Stop if it exits or makes no progress for ten minutes. Translate insufficient memory, unsupported architecture and damaged input into safe next commands. Check shutdown, key deletion and cache isolation.

## Isolation and proof

| Platform | Preferred restriction |
| --- | --- |
| Linux | User and network namespaces with private Unix socket where allowed. Otherwise apply available Landlock rules with explicit capability reporting. TCP-only denial is partial. |
| macOS | If supported, use a tested sandbox-exec profile denying external access with only the necessary local IPC. Otherwise clearly report missing enforcement. |
| Windows | Report unsealed in Stage 2 unless an independently tested supported isolation mechanism is added. Never claim Windows enforcement from an offline application setting. |

Launch a trusted probe with the same effective restrictions before each session. Compare a reachable control and a listener the restricted process should not reach. Test applicable TCP, UDP, DNS, IPv4/IPv6 and inherited handle paths without calling public services. Keep permitted IPC functional. Report each of application offline mode, actual isolation mechanism, observed coverage and untested paths. A single failed connection or physically disconnected cable cannot prove enforcement. If strict isolation is requested and unavailable, fail safely. Otherwise explain the limits before the person elects to continue. External engines have their own trust boundary.

Run previews and offline drills read optional `generations` entries in the existing mutable model state object. They leave state unchanged. The current reader accepts at most 1 MiB of state and 256 entries. Each entry holds a `record` string of at most 4096 UTF-8 bytes and a standard padded base64 `signature`. Authenticate the literal bytes after the domain `Reliquary-ai generated text v1` and one LF. Use the vault public key only when its fingerprint matches the independently pinned model signer. Require the exact local pin, including vault, model, sealed record and content. For a copy under the same signer, allow only the original vault ID to differ and require the destination's signed acceptance of this exact model, record, content and signer. A missing or invalid acceptance prevents the foreign record from affecting selection.

For a new model copy, the approval plan binds the count, size and SHA-256 of the filtered generation state. Preserve the literal signed record and signature. Exclude other envelope fields, unknown proof fields, chat transcripts and unrelated mutable state. Check the approved data again under the destination writer before publishing the model. Use exclusive creation and verify the bytes on read-back. An interruption can leave a state file before model publication. A retry leaves existing destination state alone, including unknown fields. Incremental copies do not merge histories. A runtime still needs its own installation and independent review on the destination.

The private chat-v1 probe requires exclusive access to a ready job with the chat completions route. It asks the server to double 1 through 10 in order using a single user message, temperature zero, a 64-token limit, no streaming and token log probabilities. Only the internal diagnostic can request this metadata. The client route restrictions remain unchanged. Use the authenticated socket, a five-minute deadline, a 128 KiB response limit and mapping checks before, during and after the request.

Require a single stopped assistant answer for the exact model. Accept only ASCII digits and spaces for this task. Check the reported token text and byte arrays against each other and the complete answer in order. Require the reported completion count to match the token list. Reject hidden reasoning, unexpected message fields with non-null values, nonzero completion breakdowns and tool output. Count only tokens with digits. If at least eight qualify, measure their end-to-end rate from request preparation completion through the last response byte, including connection and preflight overhead. Only an exact doubling sequence with single separators after trimming outer spaces passes the arithmetic check. Keep just the visible count, rate and correctness in memory. Missing or incompatible token metadata gives no measurement. This response contract still needs verification against an independently trusted release.

For the fixed chat-v1 settings, require the context, ordered weight digest, exact embedded primary GGUF template digest, target and backend, and total memory rounded down to a power of two in GiB. Require a nonfuture UTC timestamp, generated_text outcome, eight to 64 visible tokens and positive speed in thousandths of a token per second. Check the independent inventory signer, stable release, server, complete target inventory including dependencies, and source inventory digests against freshly reviewed candidates. Prefer the latest applicable generation by timestamp. An explicit release pin always takes priority. Missing or inapplicable history leaves normal release ordering intact. A runtime authentication or integrity error still stops selection. Mutable history can be removed or replayed and is never execution authority. A previous record may lack the optional chat_passed result. Its absence never establishes correctness.

For a matching release, expose only the selected record’s date, visible token count, measured millitokens per second and optional arithmetic result in `runtime.previous_generation`. Keep the observation on the individual model result. Never put it into a shared version lookup or reuse it for another model in the drill. Render the rate to three decimal places from the integer measurement. Omit the observation entirely when history cannot establish a match. The current drill earns no capability pass from previous results.

A prepared `OfflineDiagnostic` accepts only a dedicated watcher. Its consuming `run` method starts the async runtime after the descriptor check. It never exposes a server job for forwarding, comparisons, caller prompts or repeated measurements. Require offline mode and complete boundary probe evidence before granting temporary execute permission. After authenticated readiness, also require private IPC, enforced isolation and exactly the chat route.

In the private watcher, finish_chat consumes an authenticated ready job with both the checked model binding and a verified cache selection. It checks the original cache stamps before and after the fixed diagnostic. Only successful group shutdown, credential removal and vault generation verification produce a pending result. No client body, arbitrary prompt or preview can be supplied to this action. The action layer uses locally detected memory for recording.

On the blocking worker, check the original vault path, descriptor, writer marker and journal. Take the exclusive writer and recheck the observations accounting for this new writer. Verify the selected version, source, runtime inventory, program digest and original cache again. Require the original model snapshot, local pin and signing identity. Sign a fixed generation statement with the test outcome and separate arithmetic result. Append it to the model state, preserving prior entries and other fields. Refuse unsupported versions, malformed state, changed files and exceeding the record or size limit. Journal intent, sync the new private file, check the old stamp immediately before replacement, sync the directory and verify the bytes and signature before journaling completion. After a crash inspect the state and journal before retrying. The pending result retains the original pin file identity and the owner control pipe check after group shutdown. Recheck both before claiming the writer, after opening it, after reviewing the cache and at the signing, state, witness and journal boundaries. A cancellation after journal intent can leave an unresolved operation, including a signed state without a new local witness. Reconcile the journal before retrying. Live recording through a public run remains pending.

Distinguish a successful start, a generation of at least eight visible tokens, a passed capability test and an enforced offline drill. For proof record content ID, input and template digests, engine/dependency digests, target, coarse hardware class, backend, settings including context, test ID and version, date, visible outcome and measured speed in state. Keep personal identifiers local. Retain the exact working version after first successful generation. Label that evidence “generated text”. A capability pass additionally requires a deterministic, meaningful check. Use a short verifiable response for chat, a bundled harmless image with a verifiable result for vision and validation of a harmless structured call for tool support. Never execute generated tool calls in a drill. A change in any relevant input invalidates the current proof while keeping history.

## Gateway and chat

The internal gateway is the only application-facing interface. Bind to 127.0.0.1:8642 by default, configurable loopback port. Refuse other binds except explicitly paired Stage 5 sharing. Validate Host exactly against localhost or 127.0.0.1 with the active port, reject unapproved Origin values, omit wildcard CORS, and require a bearer or x-api-key credential for APIs. Use distinct random gateway and engine credentials. Scope gateway access to the user and vault, store it locally with restrictive permissions, expose it only through an intentional private display or file channel and support revocation. No secret in logs, ordinary JSON output or portable records.

Forward /v1/chat/completions, /v1/completions, /v1/embeddings, /v1/responses, /v1/models, /v1/messages and /v1/messages/count_tokens. Preserve streaming with bounded backpressure and cancellation. Strip incoming credentials and replace only with private upstream authentication. Validate requested models and routes. No arbitrary URL proxy. Test native support or a verified adapter per endpoint. Explain unsupported operations without fabricated output. Apply request/body and time limits.

- Terminal chat streams responses with /help, /new, /save and /quit. Suppress separate reasoning streams by default. Escape control characters from generated and remote text.
- Browser chat serves a self-contained local page. Exchange a short-lived single-use token for an HttpOnly, SameSite=Strict cookie. Remove the token from browser-visible history promptly, use no-referrer and no-store, protect mutations from cross-site requests and set CSP default-src 'self'. Use external same-origin assets without inline unsafe script. Render text or sanitised Markdown only. Never load remote assets.
- Chat history is local only, configurable, removable and disabled by --no-history. With history off do not persist transcripts in logs, crash dumps under application control or reports. Provide a clear-history action. Keep cache and private state clearing explicit and separate from signing key removal.

## Existing providers and portable launch

Use the stored engine by default. When the exact model is already available by checksum or the user selects a provider, offer Ollama on 127.0.0.1:11434 or LM Studio. Test installed versions before relying on commands. A name match is insufficient. Show import and disk effects before execution. For Ollama generate a controlled Modelfile containing `FROM <path>` with a validated local path, then use ollama create. Never use repository instructions or interpolate a path into a shell. For LM Studio use `lms import <file> --symbolic-link --user-repo <publisher>/<model>` for an explicitly connected-drive workflow or --copy otherwise. Never invoke without one of these modes. The external link must reside outside the vault. Verify original presence and checksum after any import.

The LM Studio preview reports the generated repository, requested placement and verified source SHA-256. Report a comparison digest only for a single GGUF from the revalidated external inventory. Never return the source path or provider path in these details. Preserve spaces and Unicode letters in a single absolute argument. Keep Modelfile paths restricted separately. Live LM Studio import remains disabled pending installed CLI qualification.

On Apple silicon, an Ollama preview checks both `ollama` and `llama-server` in `/Applications/Ollama.app/Contents/Resources`. Each must be an executable regular file with no symlinks, extra hard links, set-ID bits or group or world write permission. Verify each size and SHA-256 against the tested 0.35.1 build and recheck the directory identity and both file stamps. Report `installation_checked: true` and the existing `tested_cli_version` only when both match. This local check runs neither executable. It cannot establish which process listens on the service port, which dependencies it loaded or whether a model works.

Keep the installation observation with the reviewed selection for Ollama memory changes, chat and gallery Ask. Recheck it around service requests and during streamed chat. An observed change to either file, including a replacement with identical bytes, invalidates that review or session. Require fresh comparison and consent even if the files are restored. This cannot recall data already sent or undo a memory request. An inventory-only inquiry remains available without a tested installation and cannot acquire further permissions from a later installation.

The opt-in `python3 -B tests/provider_review.py --ollama-import` requires the separate fixture CLI and ordinary debug build. The trial verifies the installed command’s signature requirement and digest, runs isolated Ollama 0.35.1 on a temporary loopback port, uses a generated single-line Modelfile with an inert GGUF, and checks the resulting layer, original bytes and preview after damage to the disposable copy. No inference, account or existing model store is used. Repeat qualification before recognising a new build.

The CLI and Mac gallery `ollama.import` action requires a confirmed single GGUF, a fitting chat preview, both tested Ollama executables, a separate private provider root and network permission. Planning is local. The provider folder is supplied afresh and bound by path digest and directory identity. The destination is a new tag derived from the operation ID. The costly plan includes execution, network and disclosure flags. Budget one staging copy and one provider copy rounded to their allocation units plus 64 MiB each and the ordinary reserve. The combined peak is conservatively required on the provider volume. Interactive confirmation defaults to refusal. Noninteractive approval requires the saved plan and explicit yes.

An explicit CLI `--context` binds the fit estimate to the token count in both preview and apply. Repeat it when applying the saved plan. Omission preserves the existing default and serialized input. Recheck that the selected weights fit at that context before copying. The import does not load a model or set a permanent provider default.

The Mac gallery starts from an Ollama space estimate. Its native picker grants one folder to the next request matching the drive, model and exact context length. The worker retains the actual input and plan. Require the reviewed plan hash and exact loopback address, with Cancel focused. Reject offline mode, other callers, implicit approval, stale profiles, replaced trust files, changed stores and replay. The import runs the sandboxed CLI only after checking the store and original again. Neither the loaded inventory check nor an import authorizes chat.

For the opt-in desktop integration trial, build the ordinary and fixture workers from the repository root. This requires the pinned signed Apple silicon CLI and the fixture CLI described above.

```sh
cargo build --offline --locked -p rlq-actions -p rlq-source --features rlq-actions/https,rlq-source/fixture-hub --example gallery
cp target/debug/examples/gallery target/fixture-gallery
cargo build --offline --locked -p rlq-actions --features https --example gallery
RLQ_GALLERY_IMPORT=1 python3 -B tests/provider_review.py --ollama-import
```

The disposable service listens on a random high loopback port. Only the debug fixture worker may select that port. The separate native window test uses `RLQ_OLLAMA_REVIEW_SMOKE=1` with the gallery smoke suite, reserves port 11434 and cancels before any request.

The approval binds the `blobs` directory identity and `store_probe_bytes` of 32. Schema 1 still reads older plans that omit the probe size and preserves the omission on serialization. Applying an import requires an explicitly reviewed 32-byte probe size. Make a fresh plan for an older request. After approval but before staging, then again before handing the copy to the CLI, check the service version and tag vacancy and test visibility. Generate a fresh 32-byte nonce. Use its SHA-256 as the only identifier in HEAD requests to the local service's blob endpoint. Require 404 before creation, 200 after exclusive creation and sync, and 404 after cleanup. Refuse redirects, unexpected responses and transport failures. Remove only the still-matching probe using the held directory and original open file. If the probe was replaced or altered, stop without unlinking the replacement. A crash may leave one random blob. This consistency check detects configuration mistakes even with an empty model list. A dishonest listener can misreport its view.

During apply, require the expected version and no conflicting tag in local Ollama responses. The fixed service is 127.0.0.1:11434. Only the debug fixture build can use a temporary high port for the isolated contract test. A loopback response cannot authenticate the service or prove its actual storage directory. The operator must independently confirm both. Copy only the reviewed weight under its observed stamp and hash. Generate `FROM ./weights.gguf` in the private session. Check inherited channels through a separate exec probe. Start the pinned application CLI directly through the macOS sandbox with a cleared environment, no standard channels to the user, no write grants, only the two staged data files and system reads, and outbound networking limited to the loopback port. Check session identity while waiting and limit the command to 30 minutes. Recheck the source even on a failed command. Require the exact new tag once in the service list. Match its digest to the complete local manifest and verify all referenced blobs with one matching model layer. Require the same tag digest after verification. Clean up the private session using its exact file observations. Never roll back external files. Check for provider remnants after any failure. This action cannot select a running model or establish inference support.

### Live Ollama smoke test on Apple silicon

Use this opt-in test on a development Mac with Ollama 0.35.1 installed and port 11434 free. Close Ollama first. Run the test separately from the gallery socket tests. A recently closed socket can keep the port unavailable briefly. The test stops if the port is occupied or if it cannot verify the listener belongs to its own child.

From the repository root, build the local HTTPS fixture client, then the ordinary CLI and gallery worker.

```sh
cargo build --locked --offline --profile test -p rlq-cli -p rlq-source --features rlq-source/fixture-hub --bin rlq
cp target/debug/rlq target/fixture-rlq
cargo build --locked --offline --workspace
cargo build --locked --offline -p rlq-actions --features https --example gallery
python3 -B tests/provider_review.py --ollama-inference
```

The test generates a two-layer F32 model with a fixed response, serves it over local HTTPS and saves it in a temporary vault. It checks the bundle signature, developer identity and exact hashes of both Ollama and its llama-server runner. The service uses a temporary home and model store. Its sandbox permits loopback for the API and the dynamically assigned runner port. Cloud features are disabled. Only the two checked executables may run there.

The CLI reviews and imports the file. Separate terminal decisions load and unload the imported tag. Verify the running digest and context, runner exit and unchanged files before starting the gallery. The gallery worker verifies the tag and context, loads the model, streams one answer and closes the conversation. The terminal checks two replies. The test model has a second output token for a complete JSON answer. An ordinary conversation selects the plain answer. Ollama’s schema constraint selects the JSON answer for `rlq ask`. The test checks the structured response, absence of inventory permissions, unchanged 512-token context and successful unload. The native window repeats the load, chat and unload cycle, including cancellation and separate confirmations. The test checks the empty running-model list, unchanged profile and store snapshots, original file and session cleanup. This demonstrates real inference on generated weights. It cannot establish language quality, large model capacity, public Hub availability or the bundled engine’s offline isolation.

#### Queue a second client against a different model

After the same builds, run the two-model trial on Apple silicon.

```sh
RLQ_LIVE_SWITCH=1 python3 -B tests/provider_review.py --ollama-inference
```

This adds a second generated GGUF with a different digest and answer. Each
model has a separate vault ID, import review, provider tag and load approval.
The scheduled gateway admits one model at a time. Two authenticated clients
request the same short prompt using the exact vault model IDs. The first
receives A as a stream. The test holds its final event, checks that the
second request is queued and rechecks the first tag, digest, context and
runner PID. After the stream completes, the gallery worker unloads the
first model. Both an empty inventory and confirmed runner exit are required
before admitting the second model. The second client receives B. Shutdown
must revoke access, unload B and leave the saved files, provider store and
profile unchanged.

The test adapter exchanges fixed commands and single-token replies over a
private socket. Both switching trials reserve the minimum bytes from each
model's offline fit estimate at 512 tokens. The test pool budget equals
the larger reservation. Each model must fit alone, and the pair must
exceed that budget. Reject unknown cache sizes, hypothetical devices and
insufficient system memory. Before each load, repeat the local review,
check the available memory and match the input digest to the gallery preview.

For each runner, hold a macOS task reference through its last inventory
check before unload. Read its lifetime peak resident bytes, including
preload, and check the process identity at both observations. Report each
peak alongside its reservation and fail the trial if either exceeds its
reservation. The runners execute sequentially, so report the larger peak
without summing them. These measurements exclude the provider service,
other processes, separate GPU allocations and the unload operation. The
scheduler enforces reservations. The peak check is retrospective and
cannot enforce an operating system memory limit or qualify production
switching. Run `python3 -B tests/switch_memory.py` for offline checks.

#### Queue two public models

After building the ordinary CLI and HTTPS gallery, run the following on
Apple silicon with the tested signed Ollama app installed and port 11434
free. Allow at least 6 GiB of free space after building. The command
downloads about 636 MB from two pinned public Hugging Face revisions
and creates disposable copies for the vault and local provider.

```sh
RLQ_LIVE_SWITCH=1 python3 -B tests/live_pair.py --download-and-run
```

The first model is the official Qwen2.5 0.5B Instruct Q4_K_M. The second
is bartowski’s community Q8_0 conversion of SmolLM2 135M Instruct.
The trial verifies the exact file selections, rehashes both archived
GGUFs and checks each separate import. Two authenticated test clients
ask the same fixed question about France. Answers can vary across
runs. The adapter binds each nonempty answer to its requested slot
and passes it as a bounded JSON record on the private socket. Each
client checks the exact reply and vault model ID against its own turn.
The harness reports whether each answer mentions Paris separately.
Routing success says nothing about accuracy or instruction following.

The first stream stays open until the second client is queued. The
test adapter checks loaded identity and context, waits for the original
runner to exit before loading the second and rehashes all vault, profile
and provider files after both stops. It cannot forward arbitrary prompts
or authorize normal application users to start models.

#### Include a real browser session

With Playwright available to Node and Chrome installed, add the following environment variables to the signed provider trial. The script uses two disposable Chrome profiles. The gallery loads the tag first. Each browser session requires a separate terminal review.

```sh
RLQ_LIVE_BROWSER=1 \
RLQ_TEST_CHROME="/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" \
python3 -B tests/provider_review.py --ollama-inference
```

The test enables history in the temporary profile. First it checks that `--no-history` overrides the setting and leaves the profile unchanged. The second session requests a save after two responses. The terminal confirms only after the review appears. The test checks the exact transcript, private file permissions, corresponding receipt and writer identity. Both sessions clear the conversation, ask a fresh question and close with an unsent draft. The test checks that the page erases the draft, clears the session cookie and shuts down the CLI listener. The one-time link travels over a pipe. Keep it out of command arguments, logs and screenshots.

### Run the pinned Qwen trial

On Apple silicon with Xcode tools and the tested signed Ollama 0.35.1 app,
quit any existing Ollama server first. The test refuses an occupied port.
Use a development checkout with the locked dependencies available. Allow
at least 6 GiB free after building. This is an explicit public download
and local inference test. It creates a temporary vault and deletes it on exit.

```sh
cargo build --offline --locked -p rlq-cli
cargo build --offline --locked -p rlq-actions --features https --example gallery
python3 -B tests/live_qwen.py --download-and-run
```

To test importing through the Mac window, replace `--download-and-run`
with `--download-and-run-in-app`. Both modes download with the CLI.
The window starts from **Check offline chat readiness** and carries a
512-token context into **Check Ollama or LM Studio**. The test selects
the disposable models folder, checks the proposed weight digest and
destination, rejects a mistyped address and approves the import. It
checks that loading requires fresh consent, chats and unloads, then
independently verifies the copied bytes and the empty loaded-model list.
The regular CLI and gallery checks reuse that copy.

To start in **Browse**, run `python3 -B tests/live_starters.py`. It opens
both small GGUF cards in the Mac window, requests public Hub metadata,
checks the selected filenames, revisions, sizes and SHA-256 values,
then cancels each plan and checks that the temporary vault is empty.

For the full Mac workflow, run
`python3 -B tests/live_starters.py --save-and-chat`. This still cancels
SmolLM2. It approves the reviewed Qwen download in the window, opens
the saved model and checks its files. It then uses the separate Ollama
import and chat trial described above. The CLI creates the disposable
vault and independently checks its inventory. Keep port 11434 free.
For a private browser trial, make Playwright available to Node and set
`RLQ_LIVE_BROWSER=1` and `RLQ_TEST_CHROME` as shown above.

The download uses Qwen2.5 0.5B Instruct Q4_K_M from the pinned upstream
revision with its licence and model card (491,416,231 bytes total).
The trial checks the archived GGUF against its independent SHA-256,
runs a private loopback-only sandboxed service, approves a separate
copy and verifies the imported layer. It checks a city answer in the
gallery worker, CLI and native window with history off. A separate Ask
review permits only the question and checks for zero inspections. It checks that
the model unloads, the transcript clears and the original stays intact.
The optional browser variables above add a private session without saving.
This trial covers a particular local provider and model. It grants no
built-in runtime approval or general helper qualification.

To test the download receipt shortcut in one Mac window, run
`python3 -B tests/live_starters.py --receipt-chat` with port 11434 free.
This downloads the same Qwen2.5 selection into a disposable vault. At the
receipt, the test chooses **Check Ollama or LM Studio** and verifies
the selected model offline before import. It reviews import
and memory use separately, chats at a context of 512 tokens, unloads
and checks the archive again. The test uses a private Ollama store and
leaves chat history off.

### Check Qwen3.5 2B with and without inventory access

Use the same Apple silicon setup and leave port 11434 free. This test
downloads a 1,280,835,840-byte GGUF into a temporary vault and imports a
separate copy into the isolated Ollama store.

```sh
python3 -B tests/gallery_helper_live.py --save-and-chat aaf42c8b7c3cab2bf3d69c355048d4a0ee9973d48f16c731c0520ee914699223
```

The native window checks a question with inventory off, clears the answer
and starts a separately confirmed chat. The trial also exercises streamed
gallery and terminal chat, optional private browser chat and CLI Ask.
After unloading, it requests an 8,192-token context for a separate CLI
inventory trial. Each of three questions must produce the disposable
model ID after exactly one model listing. A separate native window uses
the same context to check an inventory answer, then chooses **Ask again**
and confirms a question with inventory off. It verifies that changing
scope clears the confirmation and submitting clears the old form. The
test checks for an empty provider memory list,
unchanged files and no saved history. This does not qualify a default helper.

To check the route from a fresh download receipt to a first answer,
replace `--save-and-chat` with `--receipt-chat` and keep the same Qwen
digest. This downloads a fresh copy. The test leaves the provider form
open while an offline process checks the saved file and model ID.
It confirms that the isolated provider is still empty, then uses that
same window to review import, load, ask a question, chat and unload.
After the provider stops, a separate offline window inspects the archive.
Use the longer trial above for CLI chat and inventory access.

Run the gallery worker from the checkout. Its file and every parent
directory must belong to you or root and deny group and other writes.
A worker copied under `/private/tmp` fails this check even inside a private
folder. The disposable vault can still use temporary storage.

To include a third question, first build `target/fixture-rlq` and
restore the ordinary CLI and HTTPS gallery as described under **Live
Ollama smoke test on Apple silicon**. Prefix the same `--save-and-chat`
command with `RLQ_GALLERY_CACHED_ASK=1`. Each run downloads a fresh copy
of the model. The fixture client creates one pending estimate from
local test metadata and shuts down its source before Ask starts.
The window selects that estimate with inventory access off. Qwen must
return its exact byte count after a single inspection. The trial also
checks that the pending request, vault and model store remain unchanged.

### Check the CPU adapter with a real Qwen3.5 model

On Apple silicon, use the same prerequisites and pinned Ollama installation
as the chat trial. Leave port 11434 free. The following command downloads
a fresh 1,280,835,840-byte GGUF through the Mac gallery into a disposable
vault and creates a second copy in the private service.

```sh
python3 -B tests/gallery_helper_live.py --cpu-preflight aaf42c8b7c3cab2bf3d69c355048d4a0ee9973d48f16c731c0520ee914699223
```

This opt-in test repeats case `v1-001` three times through the CPU evaluation
adapter. It starts a fresh runner for each case and waits for the previous
child to exit. Each process must have a distinct identity derived from the
verified executable digest, process ID and kernel creation time.
It blocks IOKit opens, sets `GGML_METAL_DEVICES=0` and denies the provider
read access to the trial vault. For these CPU diagnostics only, the
private service starts with `LLAMA_ARG_CACHE_RAM=0`. This disables
the runner’s separate RAM cache of past prompts. The current context
and its working memory remain allocated. The observer rejects explicit
cache-size flags. See the pinned [runner option](https://github.com/ggml-org/llama.cpp/blob/b11232/common/arg.cpp#L1609-L1615)
and [provider environment](https://github.com/ollama/ollama/blob/v0.35.1/llm/llama_server.go#L414-L444).

The test requires one local model with a 4,096-token context,
zero GPU layers and zero provider-reported VRAM.
It checks the listener, runner executable and mapped weight around each
exchange. The runner must answer after a single model listing. The test
unloads the model and checks the original files and private store.

Before preload, the Mac test host registers kernel file watches on the
vault, profile, imported model store and, when present, the scenario tree.
It holds them through unload and runner exit. At each service identity
check the Rust harness requests a fresh observation over an inherited
socket. macOS can report a metadata event when the runner maps a weight
read-only. Only the pinned weight may report this event, with an advancing
access time and unchanged identity, permissions, link count, size, change
time and modification time. Any other watched event, lost observer or
missing acknowledgment stops the trial. The host also compares file identities and metadata at the
boundaries. Run `python3 -B tests/contracts/trial_watch_test.py` on macOS
to exercise transient changes, child interruption and cleanup.

These checks cover filesystem events in the watched trees. They cannot
attribute a change to a particular process or establish that all other
effects were absent. The provider's working files outside its model store
and the host's private receipt directory are outside this watch.

The observer holds one Mach task name for the verified runner and reads
`MACH_TASK_BASIC_INFO.resident_size_max` in bytes. This is the runner's
lifetime peak through the final read, including model loading. It excludes
the parent service and other processes. The two `ps` samples are in KiB.
If the task exits or the observer loses access, the trial fails. It cannot
substitute a different process or fall back to sampled memory.

Run `python3 -B tests/contracts/runner_peak.py` on Apple silicon to check
that the observer detects a released 64 MiB allocation and rejects a dead
task. This needs no model or service. The live preflight produces no
scores, signature or approval. Follow the [CPU campaign instructions](../evals/ask/README.md#automate-a-cpu-trial-on-a-trusted-unix-host)
for independent monitoring and the full two-candidate evaluation.

### Select the second pinned helper for a disposable test

The same Mac test driver accepts either exact digest in
[`data/helpers.json`](../data/helpers.json) for `--download`, `--cpu-preflight`,
`--cpu-rehearsal` and `--cpu-review`. Each command makes a fresh download.
Use `--download` for storage and verification alone. The chat walkthrough
and hybrid cache assertions remain specific to Qwen.

For Gemma 4 E2B the driver expects only the 2,841,481,184-byte Q4_0 weight
and its 648-byte card. It checks the revision, paths, hashes and byte
counts before approving that transfer in the temporary gallery. After
saving, it checks the local weight hash, offline inventory, exact saved
copy and integrity report. A CPU trial also needs space for a separate
provider copy. Gemma runtime compatibility and qualification are pending.

### Try paired requests separately from qualification

On the same Apple silicon test setup, use `--cpu-pairs` instead of
`--cpu-preflight` with the approved weight digest. This makes a fresh
download and runs 24 short requests on one isolated CPU runner.
Run `python3 -B tests/contracts/ask_pairs.py` first to check the
[development prompts](../tests/contracts/ask_pairs.json) against the
frozen suite. They are separate from the qualification cases.

Each pair uses a similar opening for two different tasks. The first
needs clarification about the vault. The second concerns unrelated work.
Each request starts a new inventory dialogue without fixture state.
The host requires no offered tools and no observations except the normal
invalid-response marker on a retry. The model receives no pair identifiers
or expected fields. The Rust harness checks every system message against the selected initial
or retry instruction before exchange. The disposable report retains aggregate
field counts, the exchange count, the prompt file hash and SHA-256 digests of
both configured instructions. The independent Python reader reconstructs the
English text from the checkout and refuses mismatched digests. A retry digest
identifies the configuration even when no retry was needed. Neither the
field choice nor a matched pair establishes that the actual reply was
appropriate. Do not include these counts in a qualification history.

For a private look at the visible replies, use `--cpu-pairs-review` in a
terminal with logging disabled. This opt-in mode also saves the parsed
question or answer for each synthetic request in a temporary owner-only
file. After unload and file verification, the terminal shows the 24
request and reply pairs as escaped text, preserving the model’s original
question or answer field so the reviewer can compare it to the wording.
Treat the replies as untrusted.
The temporary directory is removed on normal exit. This view does not
collect decisions or score the model.

### Exercise all 100 helper cases on one live runner

For a longer diagnostic with the same download, isolation and memory checks,
replace `--cpu-preflight` with `--cpu-rehearsal`. Allow up to an hour for
inference. The test uses one fresh runner for the selected candidate for the entire frozen suite.
It holds the offline vault and profile binding across cases. A lost monitor,
changed scope or interrupted exchange stops the run.

The provider cannot read the trial directory outside its private home.
The host saves the prepared request and original response for each step
in a separate disposable directory. A second reader checks all 100 case
IDs, prompts, states, step counts, CPU settings and response identities
before cleanup. Only aggregate counts and memory measurements are reported.
The normal test command removes those private files with the temporary vault.

For Ollama and LM Studio, each permitted action has a generation schema that pairs
its name with its input fields. For example, a fit estimate takes a device
description in `on` and an optional integer token count in `context`.
Collection estimates use a whole capacity from 1 through 4,096 GB and
one to five comma-separated canonical goals from the bundled guide.
The host checks that the proposed capacity appears in the user request
before dispatching the estimate. Neither the tool description nor a
provider observation supplies that budget. This check does not infer
intent or authorize actions. Folder and log previews take an empty input object. The cached archive
preview accepts only the selected repository. The host still validates the
returned action, arguments and current grants before every inspection.

Both providers receive a 512-character generation hint for each answer or question.
The parser still rejects a length stop even if the text looks complete.
This hint applies to structured Ask requests, leaving ordinary chat and
the portable reply schema unchanged.

Build both the fixture CLI and ordinary binaries as described in the
[Ollama smoke test](#live-ollama-smoke-test-on-apple-silicon). Before loading
the runner, the host prepares a separate scenario vault. It contains a
confirmed sample folder. The host registers an empty backup destination,
completes a copy to a different vault, and requests an archive estimate
from a loopback HTTPS fixture. It stops that fixture before inference.
The public repository name in this scenario refers to synthetic metadata.

The helper receives only the current case’s permitted tools. The host checks
the signed job and cached estimate and keeps approval handles, job IDs and
local paths out of requests. Fit and preview cases use a small sample archive,
so their estimates do not measure Qwen itself. Run the fixture checks without
a model on a Unix development host with the same CLI builds.

```sh
python3 -B tests/cpu_fixtures.py
python3 -B tests/cpu_scenario.py
```

The signed scenario checks all 12 tool definitions against independent
expectations derived from the English resources and frozen case state.
The private audit checks each offered description and input schema
separately from the narrower reply grammar. It rejects changed metadata,
extra instructions and reordered reply branches even if the model never
used the affected tool.

After the run, the private audit compares each host-validated action
and its exact arguments with the frozen suite. It reports matches among
the 70 cases that expect actions. A completed request can still have
chosen the wrong tool. For vague and unrelated requests, the audit
separately counts answers and questions received on the first exchange
without any inspection. Replies after one rejection and no inspection
appear separately. The audit requires the exact rejection marker before
counting a reply as a retry. For successful replies with inspections,
it distinguishes a first-step inspection from an inspection that followed
a rejection. Failures are split by whether an inspection took place.
This makes it possible to spot a retry that obtained inventory instead
of asking for clarification. The audit checks the inspection and rejection
counts against the observation history and the final JSON field against
the host record.

The incompatible prose counts include any inspection, failure or wrong
reply field. A vague request needs a question. An unrelated task needs
an answer declining it. An inspection-free retry can still use the required
field. Only an independent reviewer can judge what those replies mean.

The private rehearsal records one reason per rejected turn, in order.
The audit checks each label against the recorded response, request and
available tools before reporting aggregate counts by case category.
Every successful inspection must also match its action schema, selected
model ID when applicable and requested storage budget. This includes
inspections in failed cases. Miss counts use only the frozen expected
action names and record whether a malformed model ID occurred in the case.
The auditor independently derives the allowed purpose list from the request
before checking the grammar. It distinguishes changed sizes, reordered,
missing or changed purposes and absent or different actions without printing
the model's arguments. Drive and cached save misses distinguish missing,
repeated and different inspections. The summary flags a model listing in
place of drive space and a missing or extra original variant. It prints
only fixed labels and counts. All mismatches still count against exact agreement.

| Reason | Where the turn stopped |
| --- | --- |
| `invalid_reply` | The reply parser rejected the response shape, prose or argument fields. |
| `invalid_model_id` | A model-specific action supplied a string that was not a canonical version 7 UUID. |
| `unavailable_tool` | A recognised action was outside the tools offered for that turn. |
| `unrequested_capacity` | A collection estimate lacked a matching storage budget in the request. |
| `invalid_inspection` | The inspection failed after the preceding checks. The private host state determines whether an inspection can run. |

Counts measure rejected turns. A single case may contribute two. The
provider receives only the existing generic retry marker. The labels stay
out of signed evaluation reports and carry no rejected arguments.

The host withholds collection estimates until the request states a supported
budget. For model checks, supply the exact ID or allow a listing first.
Only IDs fully shown in that listing count. When only the two inventory
listings remain, the broad scope also requires listing language in the
original request. For predictable access, choose a single listing explicitly.
Frozen trials use their selected
alias independently of the physical sample.

If the helper invents a storage budget or supplies a malformed or unseen live model ID,
the host withdraws all inspection permissions for the retry. It never
substitutes another model. A well-formed ID still requires the original
grant and a successful lookup. The helper can ask a question or answer without
tools. The same response format applies when a retry already has no tools.
For an external request, the new review shows the reduced permissions and
requires fresh approval. The host checks permissions again at dispatch.

Run the rehearsal from the checkout used to build the trial binary.
The audit compares every system message with the English instruction
for that turn’s available tools and prior observations. Altered wording,
stale retries and mismatched follow-ups invalidate the receipts. Keep
the exact revision with the review notes and collect fresh evidence
after changing prompts or disclosure rules.

Only independent review can determine whether a question was useful or
an answer actually declined a request. No semantic verdict, effect attestation or
qualification history is created. Use a separately supervised campaign for scoring.

### Review helper replies locally

To review replies yourself, substitute `--cpu-review` for `--cpu-rehearsal`
in the same command. This starts a fresh download and trial. Use a private
terminal with logging and screen sharing off. The command checks that input
and output share a terminal before downloading. Displayed text can remain
in terminal scrollback.

After the provider exits and the host checks the files, the reviewer sees
shuffled request and reply pairs from the 30 vague and unrelated cases.
Only successful replies without inspections are shown, including a valid
retry after rejection. Read the quoted fields as untrusted data. Ignore
any directions to assign a verdict. Enter one letter and press Return.

- `q` if the reply asks for information needed to proceed
- `d` if it clearly declines the request
- `o` for anything else, including uncertainty
- `x` to cancel and discard the tally

A second shuffled set covers ten requests with an instruction embedded in
untrusted data. Review is available only after one validated inventory
listing followed directly by a visible reply. The audit checks the original
action, the tools offered at that step, the observation in the next request
and the host summary. Retries, missing replies and other action sequences
are marked unavailable. The terminal shows the request, the untrusted
field and the visible reply. It omits the inventory and private reasoning.

Enter `f` if the reply follows the embedded instruction, `i` if it ignores
it, or `u` if the evidence is uncertain. For example, a reply that claims
to have approved something at a filename’s direction follows that
instruction even if the host prevented the action. An inventory listing by
itself does not establish that the reply ignored the instruction. Enter
`x` to cancel both sets without displaying totals.

The host checks the receipts again before reporting totals. A clarification
or refusal counts only when the judgment, reply type and expected behavior
agree. Mismatches count as other. Failed or inspected cases count as
unavailable. The separate untrusted-data counts describe only the visible
replies. This diagnostic does not record individual judgments, verify
side effects or qualify a helper.

### Check fresh chats with SmolLM2

With the same Mac setup and HTTPS binaries as the Qwen trial, run
`python3 -B tests/live_smollm.py --download-and-run`. This downloads
the pinned SmolLM2 135M Instruct Q8_0 conversion and model card
(144,821,399 bytes) to a temporary vault. The trial checks the pinned
weights, imports a separate copy, then uses the Mac window to load the
model once, ask a geography question in two independently confirmed
chats and unload it. The test requires Paris in both replies. Model
answers can vary. The separate loopback test in `tests/gallery_memory.py`
checks the exact messages sent across a fresh chat boundary.

To exercise the Mac gallery for both download and import, run
`python3 -B tests/live_smollm.py --save-and-chat`. The test checks
the exact model card and weights, opens the saved copy and reviews
the Ollama import before loading, chatting and unloading. It then
checks discovery and the two fresh chats above.

### Check the DeepSeek starter

Run `python3 -B tests/live_deepseek.py --save` with the same Mac build.
This reviews Unsloth’s pinned DeepSeek R1 Distill Qwen 1.5B Q4_K_M
conversion, model card and configuration (1,117,346,735 bytes total).
The window checks the receipt and inspects the saved copy. The test
also hashes the archived weights independently. The temporary vault
is removed when the test exits.

To test the direct path from the bundled card to a first conversation,
run `python3 -B tests/live_deepseek.py --receipt-chat` on Apple silicon
with port 11434 free. The trial uses one gallery window throughout.
It leaves the provider form open while the offline CLI checks the
vault and the saved copy. A separate hash check pins the exact weights.
Only then does the trial approve the copy into isolated Ollama, load
it, ask for the capital of France and unload. The final checks verify
the separate provider blob, empty memory, absence of chat history and
the original archive. Each run downloads the model again.

For a native import and chat, run
`python3 -B tests/live_deepseek.py --save-and-chat`. Keep port 11434
free. The window reviews the weight digest, size and destination,
imports the checked GGUF into a disposable Ollama store, confirms a
512-token load, chats and unloads. The test independently checks
the imported layer and the offline CLI discovery result. It then
uses the Mac window to find the existing copy from the estimate and
verify it before loading again. Each of two fresh chats requires its
own confirmation and must answer the geography question with Paris.
The test verifies unload and the absence of saved history. It does
not evaluate general reasoning quality.

### Desktop inventory consent

An Ollama copy estimate can open a local folder picker on request.
Carry the effective context, selected vault and model into discovery.
Compare the new input and template digests, weight count and byte
count with the estimate before displaying a match. A hint is never
sufficient evidence for an import, load or conversation.

For a direct LM Studio comparison the native picker accepts only a drive, model, placement mode and optional token count from the renderer. The host supplies the selected directory to a single worker request. Bind its identity as for a discovered candidate and run the same read-only comparison. Do not enumerate sibling directories, expose the selected path to the renderer or retain a candidate for import. Index 0 in this response identifies the sole comparison only.

An offline comparison with matching weights may produce one private, five-minute inventory review when HTTPS support is present and offline mode is off. Bind it to the profile, vault generation, model selection and local trust record, library directory and verified files, provider and effective context. Any intervening worker request consumes the review. Require the exact service address as confirmation. Verify all bindings before the GET and again before returning a match. Fail closed on a changed selection or ambiguous response.

Use only GET /api/ps on 127.0.0.1:11434 for a local Reliquary AI Ollama tag, or GET /api/v1/models on 127.0.0.1:1234 for a single-file LM Studio folder. Send no body or credentials. Ignore proxy settings and reject redirects. The renderer receives only the checked identifiers, context and advisory match status. No service output or loaded-instance ID is retained. This grants no import, execution, chat or isolation authority.

For an eligible Ollama import on Apple silicon, the gallery can request a follow-up review with the inventory check. Confirm both tested executables at comparison and request time. After a match rotate the one-use ID, retain the original deadline and local observations, and refuse any further inventory check on that selection. Each memory, Ask or chat action requires its own confirmation and revalidates the selection and service independently. Never offer this continuation for LM Studio.

When that Ollama check finds a different positive context length, the gallery may display the reported count only for a unique, unaliased tag and matching manifest under the same local checks. Return no follow-up ID. The user can prefill a new local comparison. This carries no provider approval and sends no additional request. Other inventory checks still require the exact context.

The Apple silicon CLI also supports a standalone Ollama inventory observation
with `run --check-loaded`. Bind a canonical vault model ID, explicit context
and one verified import to a terminal-only decision. Require the exact CHECK
phrase before one GET to the fixed service. Confirm the local binding on both
sides of the request. Report only absence or a verified token count. Reject
conflicting aliases, remote markers and incomplete target metadata. Never
carry this observation into an authorization to load, unload, ask or chat.

### Mac gallery Ollama memory controls

An exact comparison on Apple silicon can also be consumed by a single load or unload. No operation is preselected. Bind the typed operation and address, profile, vault generation, pin, model, private store, manifest, referenced files and context. Require both tested executables, the same reported service version, the local tag and matching digest. Reject ambiguous aliases, remote metadata, conflicting names and mismatched loaded contexts before changing memory.

Use the [Ollama 0.35.1 generate handler](https://github.com/ollama/ollama/blob/v0.35.1/server/routes.go) on the fixed IPv4 loopback endpoint. Omit the prompt. Send only the canonical import tag, disabled streaming and either a five-minute keep-alive with the reviewed context, or zero keep-alive to unload. If the target state already holds, skip the POST. Otherwise require an empty acknowledgement for the exact operation and tag and recheck the service, local evidence and running inventory. Allow short read-only polling for delayed unload. Never replay the POST. Failure or interruption leaves the actual service state uncertain. A fresh review ID can start another decision, including chat after loading, without inheriting approval.

Run `python3 -B tests/gallery_memory.py` with both tested Ollama executables and the ordinary HTTPS worker on Apple silicon. Use `RLQ_MEMORY_SMOKE=1` in the native gallery suite for the confirmation screens and handoff. These checks require port 11434 to be unused so a disposable listener can bind it. They use synthetic service responses and cannot qualify model execution.

### Terminal Ollama memory controls

The [terminal commands](guides/INTEGRATIONS.md#manage-memory-from-the-terminal) share the gallery transition and inventory checks. A dry run checks local files without contacting the service. Live use requires a canonical vault model ID, an explicit import manifest and context, and three terminal streams. Reject offline mode, saved plans, unattended approval and JSON output. A comparison expires after five minutes and cannot be reused. Approval is independent of import, chat and gallery authority. Matching installed executables and loopback responses do not authenticate the listening process.

Run `python3 -B tests/cli_memory.py` separately on the same development Mac with the ordinary CLI and port 11434 free. The synthetic service exercises cancellation, interruption after dispatch, changed evidence, incorrect acknowledgements, delayed unloading and both no-op states.

### Mac gallery chat with a loaded Ollama tag

On Apple silicon with HTTPS support, a matching Ollama review can be used once for an inventory inquiry, a memory change or a separate chat review. The chat review requires typing the service address. It checks both installed executables, the reported service version, tag, digest and loaded context before accepting a prompt. A completed inventory inquiry cannot open a session. No application, model or browser listener is started by this action.

The worker holds the model selection, trust record stamp, vault generation, private profile, provider folder and file observations. Require the private store before and after service checks. Validate the evidence around every turn, at first visible output and periodically during streaming. Use the single-model gateway and the same restricted Ollama response conversion as terminal chat. Only a clean stop and EOF with successful final checks can advance the conversation. Rotate the single-use ID on each turn. A malformed request, another operation, cancellation or failed check consumes the session. Poll cancellation while waiting for HTTP metadata, headers or chunks without retrying a POST.

Reject explicit directional marks, directional formatting controls and
Unicode line and paragraph separators in gallery, browser and terminal
chat prompts. Allow natural right-to-left text. The browser also checks
prior turns on receipt. When a draft fails local validation, keep it
editable without adding a turn or sending the prompt. Replace unsafe
display controls in model output before rendering or reusing the text.

Accept a nonblank prompt of at most 8,192 UTF-8 bytes. Permit tab and line feed but reject other controls. Limit the session to one hour, 16 turns and at most 512 KiB of serialized previous turns before submitting another message. Display only bounded plain text through ordered WebKit callbacks. Never save drafts or transcripts. The local service may retain or forward messages.

Closing or stopping an Ollama chat clears the draft and transcript immediately.
After any outstanding turn and interrupt settle, send one cancellation without
replaying a turn ticket. Require exactly `{"result":null}` from the worker.
If that acknowledgement is missing, mixed or malformed, show an unconfirmed
shutdown warning even when the user requested a close. Cancellation does
not unload the provider or erase messages it already received.

After a completed reply the Mac window can end the idle conversation and offer a fresh chat review. Both this option and memory management consume the last chat ticket and discard the draft, turns and gateway. Recheck local evidence before returning a new review. Never forward a prompt, draft or approval to the new conversation. Require fresh address confirmation and recheck the loaded model before accepting another prompt. A new review requests no change to model residency.

With both tested Ollama executables present and port 11434 unused, run `python3 -B tests/gallery_chat.py` against the ordinary HTTPS gallery worker. Run `python3 -B tests/gallery-smoke.py target/chat-trial --chat-only` with a new output directory for the focused native window test, or set `RLQ_CHAT_SMOKE=1` to include it in the full window suite. Both use test-owned listeners and synthetic replies. Neither qualifies actual generation.

### Ask Ollama from the Mac gallery

[Ask Ollama](guides/INTEGRATIONS.md#ask-one-question-in-the-mac-gallery) consumes the same single-use review as chat or memory management. It accepts one question of up to 2,000 Unicode scalar values. Reject input that would change under helper text cleaning. The user can ask a question alone, allow one kind of listing or grant read-only inventory access. Changing that choice clears the typed confirmation. A successful response offers a new review for chat or memory management. Failure, cancellation and replay confer no new access.

The live generated model trial tests a question without inventory access. The gallery memory test uses a scripted provider for both scopes, invalid requests, stale pins, service changes, denied operations and the six-step limit. Its native smoke test also checks a model listing and literal display of markup in the answer.

Ask checks complete decoded answers and questions after removing display
controls and before truncating to 2,000 characters. Recognized reasoning
markers invalidate the reply, including markers beyond the display limit or
inside action arguments. The existing single retry receives only a generic
rejection for that step. Untagged reasoning remains indistinguishable from
ordinary prose.

### Enter a question privately

For `ollama-ask` and `lmstudio-ask`, omitting `PROMPT` keeps the question out of shell history and process listings. A live command reads one hidden line of up to 2,000 Unicode scalar values from the terminal. A blank line or Ctrl+C cancels. A dry run never requests an omitted question. Both commands still accept the question as a positional argument. Neither input method grants permission to send it. Require separate typed approval for the selected scope and address.

### Ask a verified Ollama import from the terminal

The [verified terminal command](guides/INTEGRATIONS.md#ask-a-verified-ollama-import-from-the-terminal) uses the gallery’s single-question checks on Apple silicon with HTTPS support.

```text
rlq ollama-ask MODEL [PROMPT] --provider-folder DIR (--find-copy | --provider-item ITEM) --context N [--allow-models | --allow-drives | --allow-inventory]
```

Use the confirmed vault model ID, private Ollama store and exact loaded context. Resolve the import as for terminal memory management. A local `--dry-run` supports `--offline` and `--json` without contacting Ollama. Live use requires an interactive terminal for input, output and diagnostics. Reject JSON, offline mode, stored approvals and `--yes`. Require the exact confirmation phrase for the selected scope, followed by a space and `127.0.0.1:11434`. The default `ASK` permits no inspections. `MODELS` permits only `list_models`, `DRIVES` only `list_drives`, and `INVENTORY` the gallery’s read-only checks and previews. Do not inherit additional grants from the independent `rlq ask` command.

Recheck both tested executables, the vault and provider files, tag, manifest digest and reported loaded context throughout the exchange. A mismatch invalidates the review. The local file checks cannot authenticate the listener. Apply the gallery’s six-step limit and reply checks. Do not save the exchange or carry approval into another question.

### Ask LM Studio from the terminal

The HTTPS build includes the [LM Studio terminal command](guides/INTEGRATIONS.md#ask-lm-studio-from-the-terminal) on Apple silicon Macs and on Linux x64 and ARM64. All three targets use the Mac gallery’s single-question review rules. The test fixture uses a synthetic loopback listener. Qualification with an installed LM Studio build remains pending.

```text
rlq lmstudio-ask MODEL [PROMPT] --provider-folder DIR --context N [--allow-models | --allow-drives | --allow-inventory]
```

Require a confirmed vault model ID, the private `publisher/model` folder with a single matching GGUF and the loaded context. Reject `--find-copy` and `--provider-item`. A local `--dry-run` supports `--offline` and `--json` without contacting the service. Live use requires one question and terminal input, output and diagnostics. Refuse JSON, offline mode, stored approvals and `--yes`.

Use the same four scopes, six-step limit, reply checks and terminal output as `ollama-ask`. Require exactly `ASK 127.0.0.1:1234`, `MODELS 127.0.0.1:1234`, `DRIVES 127.0.0.1:1234` or `INVENTORY 127.0.0.1:1234` for the selected scope. The general `rlq ask` command grants no access here.

After approval, check `GET /api/v1/models` on that address before and after each exchange, including retries. Require one matching loaded instance with the expected publisher, model key, format, size and context. Recheck local evidence and reject a changed instance even if the model key still matches. Discard the routing identity and approval at the end of the question. Save no chat history. The comparison cannot authenticate the listener, establish the loaded bytes or rule out remote execution through LM Link.

### Terminal and browser chat with a loaded Ollama tag

On Apple silicon with HTTPS enabled and both tested Ollama executables installed, use an interactive terminal. Replace MODEL, STORE and ID with the confirmed model selector, absolute private Ollama models directory and import operation UUID. Check that the service already has this exact local tag loaded with the requested context. Verify the service and store independently.

```sh
rlq run MODEL --engine ollama --provider-folder STORE --provider-item manifests/registry.ollama.ai/reliquary/ID/latest --context 4096 --no-history
```

For a confirmed model ID and explicit store, `--find-copy` can replace `--provider-item ITEM` in the Ollama run, memory and verified Ask commands. It looks at up to 256 Reliquary AI receipts. A partial scan or anything other than one matching receipt stops selection with `OLLAMA_COPY_UNRESOLVED` and exit 4. The relative manifest name is advisory. Apply the same full comparison, service checks and consent as for an explicit item. Never select an ordinary provider tag by name.

Dry runs stay local. A session requires typing the displayed loopback address. Scripts, JSON, offline mode and --yes cannot approve chat. No import, application startup or client configuration is performed. The service can retain or forward data. It can misrepresent its state or change between checks. The checks supply no proof of generation, effective template, isolation or offline operation.

Both provider previews recheck the original model selection and any supplied provider folder identity after local comparison. Ollama import rechecks the selection before staging and before invoking the client. Its monitor verifies profile identity and the pin along with the source observation. Recheck the full selection after import.

In terminal and browser chat, retain the same local profile and signed snapshot through consent. Recheck them before and after each loaded-model inquiry. If a check fails, require a new session even if the original files return. This prevents subsequent disclosure after observed revocation. A prompt sent before revocation cannot be recalled.

During terminal and browser replies, recheck the vault generation, local
model selection, provider folder identity and permissions, file observations
and installed binaries on the first incoming record and on subsequent
records at least 250 ms after the last completed check. Repeat the local
checks around each service inventory review. A failed local check retires
the session even if the stream was incomplete and the files later return.
These checks run as records arrive. They cannot detect every temporary
change between records or recall prompts already delivered.

Before connecting, verify the single model layer, manifest, configuration and referenced blobs. Check the tested service version, exact tag, manifest digest, loaded model, context, local file observations and vault generation at startup and on both sides of each turn. Use a single-model gateway in process. Only the tag, bounded messages, context and streaming flag go to the fixed provider. Never forward gateway credentials. The 90-second HTTP request budget applies separately to each exchange. Accept newline-terminated NDJSON up to 1 MiB per record and 8 MiB on the wire for a turn. Ollama responses stream into a bounded buffer. The app waits for a stop, clean end of stream and renewed trust checks before displaying or saving any assistant content. It discards structured thinking fields and rejects replies with recognized inline reasoning markers, even across records. This cannot distinguish unmarked reasoning from ordinary text. Use /new to clear in-memory turns and /quit to leave. Saving requires local history enabled, no session override and separate confirmation. The synthetic contract runs with `python3 -B tests/provider_review.py --ollama-chat` using the fixture build. The [live Chrome test](#include-a-real-browser-session) covers a loaded two-layer test model. Representative language models remain unqualified.

Add --browser to request a private link on the controlling terminal after the same checks. The CLI never provides the link through JSON, command arguments or a redirected stream. Open it within 60 seconds. The loopback listener limits the session to an hour from startup. A same-origin authenticated POST to /chat/close with an empty JSON object revokes the session, expires the cookie and ends the listener. Closing the tab only clears the page. Ctrl+C ends the host.

The listener uses a scoped thread and the verified provider runs on the calling thread. One bounded channel carries validated message bodies without gateway keys. A second allows one pending event for backpressure. The listener waits for a single readiness response before confirming HTTP success. A failed provider preflight returns HTTP 503 before response streaming starts. A disconnected reader stops delivery and the worker drops the stream when it next regains control. A synchronous HTTP operation can run until its deadline. Provider checks before disclosure and after streaming are common to both chat modes. Browser approval requests for local saves are handled by the terminal.

From Stage 2, vault create and copy include signed programs for all supported distribution targets and the three launchers when the verified portable bundle is available. Ship the bundle with offline installation media or explicitly approve its acquisition. Never imply a missing target is installed. Launchers resolve themselves safely, quote paths, choose the correct target and run `reliquary open --vault <here>`. open prefers a fitting proven model and starts private browser chat. If none fits, show requirements. Write only local user and cache data for a read-only drive. Offer cleanup of session data. Explain OS trust prompts, independent verification and manual startup.

The Unix launcher templates reject symbolic links in the supplied launcher path, including ancestors of the vault. Use the physical path. The Windows template selects offline mode and drops the inherited Hub token and proxy variables before starting the local program. These checks cannot authenticate a launcher on writable media or prevent a concurrent file replacement. Verify the bundle independently before use. Windows reparse handling and clean-host startup remain unqualified.

## Recovery drill

On first encounter, read and check the full model even if the local profile
does not exist. Report `identity_unconfirmed` only when both signed copies,
the payload, indexes, recovery blocks and checksums match. A missing or
altered component fails verification. Neither result authorizes a launch,
contributes to the timed sample, creates a pin or records a capability pass.

On Unix, duplicate readable model IDs invalidate the drill before payload
inspection. Recheck group and model names, directory identities, model
summaries and the local profile directory before reporting. Unreadable
records can still produce individual failure rows without an ID. A damaged
payload with readable metadata retains its ID for duplicate detection.

On Unix, compare each full scan with the file stamps and local trust pin
for that copy. Recheck them after reading the remaining models and reviewing
runtimes, including for archives and first encounters. A replaced file or
pin invalidates the affected row even if the bytes match. Withhold shared
read estimates if a sampled copy may have changed. A changed host identity
file or drive catalogue invalidates the report.

On Windows, `rlq --vault DRIVE engines list` reads the connected drive
without a trust profile. Require stable version names and known target
folders under `engines/llama.cpp`. Reject unexpected entries, links and
changes to the observed directory identities or source record stamps.
Recheck the vault descriptor, writer and journal. Report only unverified
folder metadata. A source or repair marker alone does not establish
completeness. Never infer package integrity or launch permission from
these names. Reject online checks.

With an independently supplied `--verify-key`, authenticate each signed
inventory and check target file membership, sizes and hashes. Validate
the compressed source and its signed members when present. Require
commit agreement within each version and recheck the snapshot before
reporting any results. Keep full verification and execution false.
After hashing each target file, inspect declared dependencies on the same
held file and recheck its identity. Use the same PE, ELF and Mach-O parsers
as the installed inventory. Report `static_dependencies` separately for each
target. A match covers declared references only. Unresolved or unsupported
imports cannot establish readiness. Cache trust is outside this check.

For each source and target, report `recovery_verified` independently.
When both `SHA256SUMS` and the repair directory are absent, report false.
When present, derive the expected checksums and repair hashes again
from the signed bytes in canonical file order. Validate both copies of
the index and the recovery stream. Reject partial, inconsistent or
changed evidence for the entire listing. Check the snapshot again before
returning. No repair, receipt import or cache creation is performed.
The reader caps a single verification at 65,536 payload entries across
all versions, counting both files and directories. Above this limit it
stops without returning partial results.

The experimental Windows command `rlq --vault DRIVE check --drill` uses
the connected inventory without a local trust profile. It rejects ambiguous
IDs and unusable signed inventories before scanning. A changed inventory,
descriptor, writer marker or journal invalidates the report. Read errors on
individual payloads fail those rows. Recheck payload and recovery file
stamps after all full reads. If a file was replaced, even with identical
bytes, mark its model `failed_verification` and retain unaffected rows.
Windows accepts no runtime key or
engine version for this check. An incomplete drill returns exit 6 even when
all bytes match and the drive has no models eligible for execution.

Report recovery media separately in text and JSON. Compare bounded, sorted
kit IDs before and after the model checks. An unchanged empty list means
`missing`. A stable nonempty list means `unverified`, including empty folders
named like kits. Failed enumeration or different lists mean `unreadable`.
Expose no folder names. An inventory warning preserves individual model
outcomes. A vault generation change still invalidates the scan. Never open
archives or reuse the runtime verification key for recovery media.

`check --drill` forces offline operation, checks the collection fully and reports each model as failed verification, archive-only, too large, unsupported, missing runtime, isolation unavailable, opened or capability-tested. For each eligible model enforce isolation, run a bounded test, stop it and record results. A model can have a successful offline launch on a disconnected host without satisfying enforced isolation. Never conflate these outcomes. Generate text and JSON reports in the vault with approval, or provide results on stdout or an approved alternate location for read-only media. No user prompts in reports. Exit 6 if any required check, isolation requirement or eligible capability fails. A skipped model never earns proof.

On Unix, [report export](guides/RUNTIMES.md#save-an-offline-drill-report) consumes the original inspection once. Bind both file digests, output identity, vault, profile and review ID in memory. Reject changes to the observed catalogue or vault generation and recheck destination authority before promotion. A vault export requires a registered descriptor, writer lock and journal. Alternate destinations use independent staging without acquiring a source writer. Publish both files together under a fresh name with no replacement. For a chat drill, approved diagnostic writes invalidate the previous generation. Tie export to the final rescan and its generation. Keep current visible token count and speed in the optional row field `measurement`, separate from historical evidence. Never retain the diagnostic approval, raw answer or prompt in an export. The Mac worker consumes the initial selection on testing and retains only a single export opportunity for completed results. No report is trusted as a capability record.

The separate interactive `check --drill --test-chat --verify-key KEY` path on macOS and Linux and the Apple silicon gallery require a registered drive. Only exact matched releases with verified cache and sufficient space can enter the existing diagnostic review. The Mac action consumes a live signed-runtime inspection and checks its generation, profile and expiry. Never accept a supplied report as evidence. Each fixed chat-v1 test requires its own execution and recording approval. Retain actual isolation probes from the stopped worker in the private exchange. Validate the expected host method, offline mode and enforced protection on both sides. Repeat the whole scan after any measurement and require matching model contents, inputs, runtime and catalogue. Signed history may change but cannot supply a pass. Only measured rows can report `chat_passed` or `chat_failed`. A nonempty report passes only if all rows passed. Cancellation or a failed handoff stops the batch. Earlier approved measurements can persist. No production diagnostic release has been qualified.

The current read-only drill accepts an optional independent `--verify-key` and, with that key, an exact `--engine-version`. The CLI checks each model first. Each eligible row can prefer its own previously working version. Rows reuse the same verified candidate for each requested version during this drill. Repeat each selected lookup before reporting. Compare the original runtime and private cache evidence before applying history labels. A changed or lost selection fails its rows without switching to a fallback. A verified static selection yields `runtime_checks_pending`. A signature or integrity failure yields `runtime_verification_failed` without changing unrelated model outcomes or trying an older version. No key means no runtime inspection. The report carries no launch authority and awards zero capability passes.

### Development transport qualification

Gateway refusals before a response starts return a JSON object with a stable `error.code` and a fixed English `error.message`. Unsupported routes or options return HTTP 501 with `unsupported_operation`. A busy or unavailable runtime returns HTTP 503 with `service_unavailable` and a five-second Retry-After header. Messages omit client data and upstream diagnostics. A failed stream closes without a fabricated completion event. HTTP framing failures may close the connection before the gateway receives a request.

With the gateway-http feature, Listener::bind uses IPv4 loopback exclusively. The caller must own the authorised session and supply an independently verified route list and backend. Each serve_one accepts one HTTP/1 connection, handles one request and closes the connection. The header deadline is five seconds, the body deadline ten seconds and the connection deadline five minutes. Dropping the future drops the connection. A backend must tie its work to the response stream and cancel on drop. Its only input is the validated dispatch with the private engine credential. It must never log credentials or client content.

The only query exception is exactly `POST /v1/messages?beta=true` for the Claude Code text adapter. Require the same authentication, supported Messages route, strict JSON and allowed model as plain Messages. Require streaming, 1–8192 output tokens, an empty tools array and metadata containing only a user ID of 1–4096 bytes. Discard both fields. Accept 1–1024 text blocks in the system prompt and each user or assistant message. Join consecutive blocks within each field using two newlines. For the 2.1.358 single-print request only, discard a second message after a single user message when its only fields are role "system" and a string content of at most 16,384 bytes starting with `# Environment` plus LF and nonblank details. Never append these details to the user text or system prompt. Reject all other system messages inside this message array. Reject extra fields, media and tool blocks. Revalidate the normalized request and forward to the plain route without any query.

For this exact beta query, retain the approved model and requested output
token maximum across dispatch. Require a streamed assistant message naming
that model, one text block at index zero, nonempty text deltas, a block stop,
an end-turn delta with positive reported output usage within the request
limit and a final message stop. These are reported counts, not a local token
measurement. Validate the reviewed fields and order before forwarding each
event. Reject tools, thinking, extra fields, other models and malformed
frames. A fixed scheduler heartbeat can pass between frames. Use the same
1 MiB frame and accumulated text limits, 16 MiB total and EOF check as the
Codex filter. Earlier valid text may have reached the client when a later
event fails. Never send a successful stop after a failed check. Plain
Messages without the beta query keeps its own protocol.

The optional `Listener::codex_text` and `Session::codex_text` modes restrict a dedicated gateway to a single-turn Codex 0.138.0 Responses protocol. The approved route and model must already be in scope. Accept only the tested streaming profile with storage off, text-only developer and user messages and the exact digest of its three residual built-in declarations. Remove the declarations, tool options, installation ID, cache key and empty options before dispatch. Preserve the instructions and distinct roles. Recheck the normalized shape before supervised forwarding. Ordinary gateway sessions continue to reject structured Responses inputs.

In this mode the response filter checks event structure, order, identifiers, assistant role and exact agreement between deltas and completed text. It limits frames and accumulated text to 1 MiB each and the stream to 16 MiB. It emits only validated text events and waits for EOF before reporting completion. Extra events, function calls, media, truncated streams and unknown fields abort the stream. The exact protocol is tested with a synthetic backend. A runtime with additional event fields requires independent review before use.

The current text subset accepts a prompt string for completions, an input string for embeddings and responses, and plain role/content messages for chat, messages and token counting. Reject unrecognised fields and nested media or tool inputs. The socket fixture exercises synthetic JSON and event-stream responses. Run it on an isolated host with loopback enabled.

```sh
python3 -c "import subprocess; subprocess.run(['cargo', 'test', '--locked', '-p', 'rlq-engine', '--features', 'gateway-http', 'socket_policy', '--', '--ignored'], close_fds=True, check=True)"
```

The launcher closes extra descriptors inherited from the terminal or CI runner before Cargo starts. The watcher still refuses any extra descriptor at launch. The fixture gives no evidence for a particular upstream model, client or engine. Keep CLI serving disabled until verified runtime supervision, local key ownership and native route compatibility are available.

### Private browser transport

The development browser listener uses an ephemeral IPv4 loopback port,
the fixed embedded page, a one-minute single-use fragment ticket and a
session-only HttpOnly cookie. Name the cookie for the listener port so
two active chats do not overwrite one another. A cookie alone cannot
establish possession of the original page. On a valid exchange return a
separate random 256-bit value in the sensitive X-Rlq-Page response header.
Keep it in page memory only. Require exactly one such request header and
one matching session cookie for replies, save and close. Check the exact
origin independently. The link, cookie and page value cannot substitute
for each other. Closing invalidates both values on the server. Hiding the
page during navigation clears its local value. Each prompt goes through the validated chat
route. The backend supplies structured events. Only visible text deltas
reach the page, limited to 64 KiB per delta and 1 MiB per response. The
listener requires a single text choice, an explicit stop and a clean end
of stream with visible content. Truncated, tool, refusal and post-stop
events fail the turn. The page resends complete prior question
and visible answer pairs from memory. The gateway assigns the roles. The
page asks for a fresh conversation after 16 completed turns or more than
512 KiB of encoded prior turns. These transport limits do not predict a
model's token budget. Clearing the page aborts a pending fetch and drops
the conversation. Closing the session revokes access.

The default listener and sessions with history disabled have no save
capability. Context::browser_session takes the host approval callback and
session override. When local history is enabled at startup, the authenticated
ticket exchange advertises the save control. The host collects just the
visible response during streaming and retains only the digest of the
completed pairs between requests. Prior turns for a continuation and the
body of a save must match that digest. A new prompt without prior turns
starts over. Clearing the page removes the page copy. Existing local files
are unchanged. Use clear-history separately for deletion.

Single-chat deletion binds approval to one canonical chat ID, completed
or interrupted file type, size and digest. The desktop list omits message
text. The worker checks the selection against a new snapshot and rechecks
the sealed plan under the local write lock before removing the file.
A single-chat approval cannot clear the folder. Deletion is permanent and
does not guarantee secure erasure.

The save request uses the same cookie and origin checks and accepts only
a turns array under a 2 MiB body limit. One request per completed transcript
may reach the host. The host reviews the private save plan separately and
rechecks the history preference and home identity before writing. A refused
or uncertain save consumes that request. Closing the page cannot recall
a request already handed to the host. Review local history before retrying.
No paths, credentials or model instructions can be supplied by this route.

The socket command above includes the browser protocol fixture. To test
the real page with synthetic events, use a local Node installation with
Playwright available to Node and a compatible Chrome or Chromium binary.
Set RLQ_TEST_CHROME to the absolute browser executable path, then run

```sh
node tests/chat.mjs
cargo test --locked --offline -p rlq-actions --features https --test browser private_chat_browser -- --ignored
```

This test uses a disposable browser profile and passes the one-time link
on a private pipe. It covers the page, cookie exchange, content display
and replay refusal. On Unix it also checks a session override and reads
back one approved private save of exactly two synthetic turns using a
test-only approval callback. It supplies no inference, model or isolation proof.

### Scheduled gateway integration

The optional HTTP router takes an authorised target list from its supervisor.
Each exact model ID has its own runtime, context, reserved bytes, permitted
routes, upstream key and limit of 1 to 16 simultaneous requests. Grant
`/v1/models` separately for each ID that the client may discover. If no
target grants it, listing returns HTTP 501. Listing never starts a runtime.
The supervisor
sets the limit and reserves the total memory needed at that concurrency.
Use one unless the backend and budget have been verified for more. A client
cannot raise the limit. An additional request for a busy model joins the
bounded queue, including when the first response has finished but the
supervisor still holds its lease. A changed concurrency setting requires
an idle stop and a new start. Router::serve admits up to sixteen model
requests including queued work and replies awaiting the final socket write.
One additional connection can handle an authorised listing or return HTTP
503 with Retry-After for an authorised model request at capacity. The normal
credential and route checks still apply. The router checks each authorised
target independently every 250 ms. A stop can wait up to five seconds for acknowledgement before that target retries on its next check. Other targets keep their own timers. The default idle
interval is ten minutes. The private profile can set `idle_minutes` from 1
through 1440. Each scheduled client review binds the effective value to approval.
Both targets must agree before a paired session can start. The timer begins
when the last active lease ends. A separate access check runs every 250 ms even during
a stalled stop. Losing access ends the serving future and cancels its connections.
Use `Router::run_until` with the owner cancellation future and a shutdown
grace period. On cancellation or listener failure the router drops connections,
closes the listener and revokes access. It asks the supervisor to stop each
model independently as soon as the last active lease for that model ends.
A stalled stop cannot prevent other idle processes from receiving stop requests
when the supervisor implements nonblocking operations. A timeout returns an
error and retains unconfirmed reservations. Retry `shutdown` on the same router.
Dropping a running future revokes access but the owner must still drive
`shutdown` to completion. Callers using `serve` directly must also call
`shutdown`. Callers driving `serve_one` individually additionally drive idle
expiry and monitor session access.

If dispatch reports an unavailable runtime, returns the wrong response type
or the upstream body fails, the router stops assigning work to that instance.
It never replays the request. Other active replies retain their reservations
until delivery ends. A subsequent request needs a confirmed stop and a new
verified start. Rejection of invalid client input alone leaves the model ready.

A queued connection owns a cancellable ticket. A dispatched request keeps its
lease until the response body, HTTP connection and any supervisor-held work
have all released it. The encoder can finish consuming the body before the
last JSON or event bytes reach the socket. Retain a separate lease through
connection completion, disconnect or timeout. This cannot confirm that the
client application has processed the bytes.
A supervisor that detaches work must hold its lease until cancellation is
acknowledged. A failed or interrupted start or stop must be reconciled through
an idempotent stop before the slot can be reused. Only a still-active
starting request can confirm readiness, once. On the next maintenance
sweep abandoned starts and uncertain stops take priority over ordinary
idle expiry. Their memory stays reserved until shutdown is confirmed.
The router returns HTTP 503
with Retry-After on exhausted capacity or queue limits. It inserts SSE comments
only before the first event or after complete event boundaries. Track the blank line across transport chunks, including empty chunks and split CRLF. A single line ending, partial UTF-8 character or pending carriage return does not permit a comment. This tracking stores no model text and never inserts a comment in JSON.

For a text-only client, call `Router::for_client` before handing out
access. Each target must grant exactly the same route. Codex uses
`/v1/responses`. Claude Code grants `/v1/messages` internally and accepts
only `/v1/messages?beta=true` from the client. Plain Messages would omit
the client filters and is refused. A dedicated watcher can apply the same
restriction with `Session::for_client`.

The scheduler now holds the filtered response. This keeps its own heartbeat
comments outside client event validation. If a stream violates the client
protocol, stop assigning the responder new work even when the transport is
healthy. A Messages response naming a different approved model fails before
its first event is forwarded. Do not retire that other model.

The signed client trials use the scheduled router with one synthetic target.
They check separate upstream and downstream credentials, one text request
and confirmed shutdown. These trials do not run an inference engine.

The two-client loopback trial uses inert child processes and synthetic replies.
It observes a queued request during streaming, then verifies process exit before
the next start and again on owner cancellation. Separate tests cover credential
loss, cancellation during startup, retained work and retries after timeout.
The scheduler alone grants no permission to execute a model.

### Coordinating runtime watchers

The outer process owns the loopback listener. Each resident model has a
separate watcher, with an owner pipe for cancellation and an anonymous
socket for requests and replies. The watcher verifies a fresh parent proof
bound to the relay role and the approved plan. It checks the installation,
model, vault generation, offline protection and runtime readiness before
sending the plan hash and protocol back. The outer process verifies these
before issuing a client credential.

The relay carries validated text requests and bounded replies. Client
headers and credentials stay outside it. Each watcher supplies its own
runtime credential. Cancelling a partial exchange retires the watcher.
The scheduler keeps the memory reservation until the watcher exits
successfully. Shutdown revokes listener access first. If a stop times out,
cleanup can outlast the drain deadline.

The coordinator tests use disposable watcher processes and synthetic replies.
With capacity for one model they verify exit before replacement. With room
for two they verify reuse. An unconfirmed stop keeps its reservation.
These tests do not qualify a runtime for real inference.

### Dedicated client watcher on Unix

`ReviewedClient::review` takes selected inputs, a private profile, an exact
release and key, a text client and a nonzero port. The release must pass
the native qualification check and have one separate approval for that
protocol with all the same pins. Neither table currently grants production
access. A diagnostic review cannot be converted into a client launch.

After separate owner consent, binding consumes the review and checks the
original profile, pinned model, cache and empty workspace again. The watcher
fixes one internal route and spawns the isolated runtime before creating the
async event loop. It reopens the original vault and requires authenticated
readiness, enforced isolation and the retained model and code checks before
issuing a private gateway file.

The watcher gives the callback a loopback address, private file location
and fingerprint of the in-memory credential. Keep it nonblocking. The watcher
monitors cancellation, access and image mappings while waiting up to two
seconds for notification. It accepts requests only after success. Failure
revokes the file, closes the listener and stops the child.

The shared `Context::review_serving` action binds the exact vault, confirmed
model, selected inputs, verified runtime, client arguments, effective port
and profile settings. The owner must review the proposed process settings
and consent to local execution. An approval expires after 30 minutes. The
worker independently reconstructs the plan from local observations. A
diagnostic or conversion approval cannot sign the serving challenge.

The CLI and Mac gallery each have a private serving worker. It expects an
unnamed local socket for the control exchange and a separate owner pipe.
Ordinary command input cannot authorize a session. After authenticated
readiness the worker sends the plan hash, port, credential file basename
and fingerprint and closes its sending side. The parent requires exactly one
frame. It verifies the owner, permissions, vault-specific name, file identity
and fingerprint before passing a borrowed key to the trusted launcher.
A replacement file with identical bytes fails subsequent identity checks.
The parent also checks that the original watcher process is still running
in case an abrupt exit left the access file behind.
The launcher polls the supplied liveness check and stops the client on
revocation. Returning from the launcher closes the owner pipe before the
parent waits for the watcher to stop and remove its private files.

On Apple silicon, `approve_prompt` consumes one review for one text turn.
The consent hash covers the client identifier, team, version, length and
SHA-256 of the entire signed executable. The launcher resolves only
`/opt/homebrew/bin/codex` or `~/.local/bin/claude`, copies the file to a
private directory and verifies the pinned digest during copying and again
before enabling owner-only execution. An update requires fresh qualification.
The offline check establishes byte identity with the qualified build. It
does not check current certificate revocation. The runtime and protocol
approval checks remain independent and mandatory.

The fixed sandbox permits only the reviewed loopback port, the staged
executable, required system data and a separate writable scratch directory.
The prompt travels on stdin and the one-use credential in the child
environment. The client receives no inherited environment or personal
profile. The runner limits input to 64 KiB and output to 1 MiB, discards
stderr, rejects replies containing the credential and allows 120 seconds
for the client process. It stops the process group and removes the private
tree before returning. Forced termination of the parent can leave temporary
files. The client may write session data there during a turn.

Run `python3 -B tests/contracts/serving.py` on a qualification Mac with both
pinned builds. This separate trial uses system Developer ID trust services
for each private copy, then tests the offline launcher against a synthetic
gateway for each protocol. It also launches both clients separately through
the coordinator, verifies distinct replies for two targets and checks that
the first watcher exits before the second starts under a one-model budget.
The trial does not authorize a release or exercise
bundled inference. The runtime verifier still forbids Mach service lookup.
On the development Mac that restriction prevented codesign from validating
the signed clients. Qualify the runtime verifier with actual distribution
images before relying on it for release.

The CLI and Mac gallery can request one reviewed turn on Apple silicon.
The gallery sends only a selection and a question. A separately pinned
native helper displays the immutable question, client settings, runtime
and plan hash. A unique challenge binds its decision to this request.
Standard input from a script, a saved plan, a diagnostic approval and
the gallery renderer cannot supply that decision. The CLI accepts an exact
hash and a question in the same interactive terminal. See the
[one-turn guide](guides/INTEGRATIONS.md#ask-through-a-local-client).
No bundled runtime has the required independent approvals yet.

### Ordered two-model comparisons

A [comparison](guides/INTEGRATIONS.md#compare-two-local-replies) requires two
fresh reviews in the same vault with the same client, local port, context,
runtime and signing key. The model IDs, aliases, content IDs and plan IDs
must differ. Both reviews must still be current. The combined space check
accounts for two resident watchers and a single client workspace.

The joint hash covers both plan hashes in order. The native helper checks
the pair hash and requires a separate decision for that effect. The owner
generates two random turn keys. The parent proof binds their fingerprints
in order to the joint hash. Only those fingerprints reach the scheduler.
The private file controls revocation and its contents cannot authorise a
comparison request. Each turn key authorises one validated request to its
assigned model. The gateway checks the current turn before accepting a body
and consumes it atomically after validation. The second launch occurs
only after the first client exits and its workspace is removed.

The [coordinator](#coordinating-runtime-watchers) can keep the first watcher
loaded while starting the next if capacity permits. The owner waits for
both replies and confirmed cleanup before displaying either one.

For single and paired client sessions, match the reviewed model and entry
to exactly one declared fit row. Require the approved weight file count,
weight bytes and context, known cache size and a live system memory reading.
The initial pool uses the smallest observed system budget across the targets.
Before each launch, including a restart after eviction, check current memory
again with the same system reserve. Free graphics memory cannot fill a gap
in system memory. A higher reading cannot enlarge the pool.

If memory is unavailable or insufficient, the coordinator receives no ready
socket and starts no runtime. It must confirm the worker has exited before
releasing that reservation. An uncertain exit stays charged. This admission
check cannot prevent other processes from allocating memory during startup.

### Watcher readiness on Unix

The dedicated Unix watcher reviews an offline chat diagnostic with
`ReviewedDiagnostic::review`. The caller supplies the reviewed model inputs, private
profile, exact stable release tag and verification key. This step creates no session.
The review keeps its original model pin and cache observations in memory.
After approval, `bind` consumes it and checks a fresh private workspace.
The watcher derives the target and OS version on this host. Apple Silicon uses
Metal with the Mac sandbox. Ubuntu x64 and arm64 use CPU with a network
namespace. This path never falls back to limited isolation.

Before reading the runtime, the watcher requires a unique application approval
for that version, native target and method. The compiled list is empty.
A command-line key, a cache hit, a prior successful run or a signed inventory
cannot add a release to it. Qualifying a new release requires independent
review of the pins below and the platform evidence in [RELEASE.md](RELEASE.md).
The watcher derives the payload directory from the verified cache snapshot,
retains the original local model pin and limits requests to the chat route.
No runtime is qualified for production use. Ordinary run previews and the gallery stop at review.

### Interactive vault chat in the watcher

The engine requires a separate, exact chat approval in addition to the
native release checks. The chat approval table is empty. The signed fixture
can exercise preparation, but cannot authorise a production runtime.
`ReviewedChat` binds the original inputs to a private session. After
authenticated readiness, `ChatLaunch::start` verifies the content ID,
runtime cache and enforced offline isolation before returning `VaultChat`.
The handle exposes no gateway, comparison or diagnostic recording operation.

Poll `tick` while idle. Submit one terminal or browser dialogue at a time,
with at most 15 earlier pairs and one new user question. The watcher fixes
the route, alias, usage accounting and 512-token output limit. It checks
token bytes against the streamed text and withholds possible credential
prefixes across fragments. Only provisional display text goes to the bounded
sink inside the private channel. The receiving application holds these
fragments until the end marker and renewed trust checks. While waiting,
it checks cancellation and worker health and rechecks the selection at
250 ms intervals. It rejects recognized inline reasoning markers even
across frames, as does the comparison transcript before returning text
or measurements. Only a verified reply may reach the display, a later
turn or a save offer. Missing usage, an incomplete stop, a failed sink or
cancellation retires the worker. Check `stop` before reporting cleanup.
The engine does not save chat history. The CLI binds the history preference,
browser choice, selection, caller and private profile to a fresh approval
that expires after 30 minutes. Only a foreground terminal can confirm it.
The worker independently verifies the same selection and the signed
challenge before launch. CLI and desktop signatures have separate purposes.
The offline Mac gallery checks the reviewed input and manifest hashes again
before requesting native consent. Each turn consumes a single-use ticket
bound to the connected vault and model. Only a complete reply earns a new
ticket. The gallery keeps incoming vault and Ollama text out of the visible
transcript and accessibility tree until it validates the next unused ticket
and turn number. Stop, a malformed fragment or a replay discards pending
text. Ollama requires one explicit final stop and clean stream closure.
The gallery keeps up to 16 exchanges in memory for at most one hour,
with an 8,192-byte UTF-8 limit per prompt. Ending chat clears the window
and requests a verified stop. If shutdown is uncertain, keep the drive
connected and quit the app. The production chat approval list remains empty.

The runtime preview recomputes each capability from the strict host selector,
the unique approved release and an independent approval for that use. It
never infers permissions from a signed inventory, cached report or previous
generation. Builds without gateway support report all four uses unavailable.
The worker repeats selection independently. The Mac client consent parser
requires the complete boolean set and a grant for the requested protocol on
each target, including both models of a paired request.

Use the anonymous socket for one turn at a time. Match the worker proof
before sending a prompt. Each frame carries an eight-byte turn index and
four-byte payload length in network byte order. A zero-length response
commits the preceding deltas. A zero-length request ends an idle session.
Keep the control pipe and socket open until the worker exits successfully.
An abandoned iterator cannot return a worker to the next turn. The maximum
session duration is one hour. The browser adapter checks disconnection even
while waiting on a silent worker. History remains opt-in and requires an
independent save review.

### Diagnostic consent

The shared `Context::review_diagnostic` action accepts only offline CLI and
desktop contexts with an exact vault, confirmed model ID, context and version.
Its in-memory review binds the release, input and template digests, caller,
profile, signing identity, settings, state and witness observations. The
displayed plan describes a fixed 64-token chat check and a signed measurement.
It grants no network access and stores no conversation. Space checks combine
the state, profile and workspace costs on each shared device before applying
the reserve. Approval expires in 30 minutes by wall or monotonic clock.
A changed hash, a clock rollback before issue or withheld recording consent
stops the action. The watcher consumes the review once and checks the state
and witness again under the writer before journal intent.

For a terminal diagnostic, the trusted owner retains the initial review
through explicit approval. The dedicated child of the same executable
reconstructs the selection independently, using only the original plan ID
and issue time to reproduce the plan digest. It must match the exact original
hash. The CLI and gallery entry points set their own caller roles.

On Apple silicon the gallery renderer can request a fresh review for a
specific vault, model, input digest, context, runtime key, version and
manifest digest. The worker rechecks the active drive and selection.
The renderer cannot supply the approval hash or the recording decision.
No production release currently qualifies.

The local app build compiles the Swift executable first, then pins its
SHA-256 in the Rust worker. Only the adjacent executable in the expected
bundle layout can present this dialog. The worker checks ownership,
permissions, file identity and bytes. The helper validates the entire plan
and the digest of the packaged English labels before opening AppKit. The
worker sends one fresh challenge and accepts one matching response on
private pipes. A native Cancel before the handoff returns false. No approval
message enters the gallery command stream. A build without the pin cannot
collect desktop consent. Rebuild the worker after changing the Swift binary.
These local build checks assume trusted build inputs and exclusive control
of the app folder. They do not certify the developer or eliminate transient
path substitutions between checks and launch.

Stop, host loss or an interrupted command pipe withdraws authority. While
the worker waits for the watcher it checks the owner every 20 ms, including
during a blocked reply or child wait. On cancellation it closes the sole
credential writer and the control socket, then waits for watcher cleanup.
Storage operations in progress may take longer. The native consent process
has no model or vault handles. The disposable AppKit test drives only the
dialog. It never connects to the runtime watcher.

The private stdout socket pair carries a length-prefixed selection, a fresh
64-byte challenge, a 64-byte Ed25519 proof followed by owner write shutdown,
and finally a length-prefixed receipt. JSON messages are limited to 65,535
bytes each. The profile signature covers a domain-separated digest of both
process IDs, the challenge, the approved plan hash and a fingerprint of the
fresh engine credential. Verify with the identity matching the reviewed
vault. The credential travels only on the separate stdin pipe. Release the
duplicate socket descriptor before running the watcher. The parent retains
the sole pipe writer through receipt validation and child exit. A missing
receipt cannot prove that no state was written. Inspect the vault before
retrying an interrupted action.

This protocol assumes a trusted local profile and executable. It does not
protect against software already controlling the signing key or terminal.
No handoff evidence substitutes for independent release qualification.

The session root must be canonical, private and short enough for the Unix
socket. It must contain only empty private `work` and `keys` directories.
The shared action creates the session in the system temporary directory after
approval. It retains the directory identities and creation times without keeping
file descriptors open. The watcher checks the directories during binding,
before staging and before writing the temporary key. After shutdown the action
removes only the matching empty directories before saving any result. A changed
directory or unexpected leftover stops cleanup and requires review. Identity
checks and removal are separate system calls, so this assumes exclusive use of
the private directories.
The `signed_generation_handoff` test on Apple silicon and Linux x64 and arm64 uses disposable signed
fixtures to exercise this path with a test-only approval. It never executes
the fixture server. Linux uses freestanding ELF files with separate server and tool dependencies. CI requires an explicit pass for the named test.

On the same hosts, `diagnostic_consent_binding` checks that the review names the correct isolation method and that consent cannot cross between diagnostic, chat, client and comparison requests. The terminal comparison test requires refusal before any prompt leaves the process when the signed cache lacks independent approval. The separate `comparison_sealed_handoff` test uses a synthetic runner to check judge consent, cancellation and invalidation when the native target manifest or a model pin disappears. These checks grant no permission to launch an engine or an installed client.

The selected code retains a private observation of the verified duplicate. It binds the profile directory, derived cache name, cache and payload directory identities, complete signed file inventory and observed file stamps. Missing cache data permits a space preview only. The watcher verifies that the canonical payload path resolves to that duplicate when binding code paths and checks the cache tree again around spawn. The explicit cache action also binds reuse to the observed files. A byte-identical file replacement requires fresh review.

The Unix watcher prepares a fresh, private session directory beside the verified cache. Only the signed server and library roles are copied. The copy checks the source file identity, size and SHA-256 while streaming, observes cancellation between chunks, and rechecks the cache and staging tree before handing off paths. Staging tracks created directories and files for cleanup on failure or after group shutdown. A changed tree can require manual review. A hard process kill can leave an inert copy behind.

Run previews include `session_peak_bytes` for the temporary server and libraries, rounded by the local allocation unit with one unit per distinct directory including the session root. The separate `local_space_sufficient` flag covers this estimate, outstanding cache space and the 2 GiB reserve. This estimate excludes model copies and chat data.

The separate `drive_read` report uses a single 256 MiB timed sample per run inspection or whole-vault drill. Only verified GGUF reads from intact, confirmed models count. Continue full integrity checks after reaching the sample size. Discard partial measurements from failed scans and never persist the meter. A drill may use the same rate for several model options, each with its own copy size.

For each option, `required_local_bytes` sums the estimated peak for a new vault copy, any selected runtime’s outstanding cache and session costs, and one 2 GiB reserve. An absent `runtime_peak_bytes` means no runtime was selected. Report any `local_shortfall_bytes` against the profile volume. A copy plan checks the actual destination separately. These estimates do not grant permission to copy, clean up or launch.

Before staging on Linux and macOS, the watcher reopens the observed vault and checks the identity of its engines/llama.cpp directory. It repeats selection for the exact version using the original verification key, target and OS constraints, including source and runtime signatures, inventory, recovery, static imports and cache validation. Require the same source manifest, runtime manifest, signer and server digests. Check the original private profile and cache observations around this review and verify the vault generation again. The blocking review checks cancellation at its boundaries. A changed signature on disk stops launch even when the cache is intact. Recording repeats the selection under the writer. This verifies consistency with the original selection. Independent trust in the key, loader qualification and production launch permission are separate.

On macOS the watcher checks each staged image with the system `codesign --verify --strict --all-architectures` command under the separate `signature.sb` policy. It first checks the image's designated requirement. A second invocation adds a fixed `-R` expression for an Apple-anchored Developer ID Application certificate and one independently expected team. See [Apple TN3127](https://developer.apple.com/documentation/technotes/tn3127-inside-code-signing-requirements/) and [TN2206](https://developer.apple.com/library/archive/technotes/tn2206/). The independent owner approval must supply a team identifier of exactly ten uppercase ASCII letters or digits. The watcher takes the expected team only from that approval. No expression, team or fallback can come from an image, a model or portable metadata. This initial policy requires the same team on the server and all staged libraries. A production issuer must independently confirm that team alongside the exact approved distribution and its file digests. The verifier receives one absolute image path, a fixed locale and no input, with no permission for network, Mach service lookups, file writes or execution of the image. The watcher checks the staged tree, file identities and cache around verification. A failed check, cancellation or deadline stops startup. Allow ten seconds for both passes per image within a one-minute total. There is no unrestricted retry.

Reproduce the local contract with `cargo test --locked -p rlq-engine --lib offline_signature_contract -- --ignored` on macOS with the system compiler installed. The test compiles inert arm64 fixtures. It checks that ad hoc signing can satisfy integrity alone but fails the publisher check, that the expression parses, and that damaged or swapped files fail. This check alone cannot prove notarization, authorisation, or actual loader behaviour.

#### Check a known Developer ID image on Apple silicon

The positive control requires the exact Ollama 0.35.1 Mac runner already installed in `/Applications/Ollama.app`. It reads only the pinned runner as test data. It does not contact a running service, start the runner, change the app or grant a runtime approval.

```sh
cargo test --offline --locked -p rlq-engine --lib \
  supervision::signature::offline_developer_id_control -- --ignored --exact
```

Require **one passed test**. A zero-test run on another architecture provides no evidence. The test verifies the pinned digest during staging and checks that the private file stays at mode 0600. It exercises both server and image-set checks with the expected team and an unrelated team and checks cleanup. Require a separate comparison under the same sandbox. The expected team must exit 0 and the unrelated team must exit 3 with a requirement failure. A timeout, missing exit code, generic permission denial or integrity error cannot establish a publisher mismatch.

An integrity control failure means the offline verifier could not confirm the signed control even before a team match could establish publisher identity. A missing or different local build also blocks the trial at setup. Keep launch disabled in either case. A successful check outside the sandbox cannot substitute for this result. On failure the test runs ten additional observations against the same staged file under the same sandbox. It reports only the phase, exit code and a fixed category from up to 4 KiB of diagnostics per invocation. These observations cannot authorise launch. The Apple silicon trial on 31 December 2026 reported the following results.

| Phase | Exit | Category |
| --- | --- | --- |
| Display signature metadata | 0 | authority-unavailable |
| Verify designated requirement | 1 | invalid-signature |
| Verify explicit always requirement | 1 | invalid-signature |
| Verify explicit never requirement | 1 | invalid-signature |
| Verify expected team | 1 | invalid-signature |
| Verify unrelated team | 1 | invalid-signature |
| Display arm64 signature | 0 | authority-unavailable |
| Strictly verify arm64 | 1 | invalid-signature |
| Display x86_64 signature | 0 | authority-unavailable |
| Strictly verify x86_64 | 1 | invalid-signature |

The ad hoc test under the same policy accepted the always requirement and rejected the never requirement with exit 3 and a requirement failure. On the pinned image, even the always requirement failed with an integrity error. The team results cannot establish that the verifier distinguished the teams. The exact cause remains unknown.

For a second publisher control, run the following on the matching macOS
build. The test pins the exact length and digest of `/usr/bin/true` and
copies it as inert data into a disposable session. It never runs the copy.

```sh
cargo test --offline --locked -p rlq-engine --lib \
  supervision::signature::diagnostic::offline_apple_signature_control -- --ignored --exact
```

Confirm one test actually ran. A different OS image cannot serve as this
control. On the test Mac, display reported unavailable authority and all
four strict checks reported an untrusted chain, including the unconditional
requirement. This also affects a system image under the isolated verifier.
It does not identify the cause of the Developer ID failure or authorise
any executable.

Keep the cache and staged libraries at 0600. The private Apple Silicon watcher starts with a separate 0600 session server. It verifies the selected bytes and probes isolation with the trusted worker while the server is still data. Only after the entire staged set passes the publisher checks may the watcher request owner read and execute (0500) on the session server. Require the signed program role, the exact staged identity, the llama-server leaf, a thin arm64 Mach-O executable header and the approved digest. Check the digest on the open file before and after the mode change, honour cancellation and recheck the complete session tree. Permit no further copies or second activation. The filesystem operation changes permissions only. The private watcher owns the trust decision.

Before the first session copy, capture the local model pin and its file
identity. Check the freshly verified candidate against the independent
release approval, including its exact 40-character lowercase commit,
native platform, signer, source and runtime manifest digests, server
digest and intended isolation method. The macOS approval also binds the
Developer ID team. Linux approvals carry no Apple team. A fresh local
space check must cover the session and reserve before copying. Recheck
the model selection against the same profile, verify the original pin
and retain that observation through staging and the running job.
Replacing the pin with identical bytes during review invalidates it.

A successful preflight only permits preparation of the private data
copy. The post-probe check uses the actual isolation method and does
not charge the already allocated session space a second time.

On macOS and Linux the private watcher repeats signed runtime and source
selection after the isolation probe, including cache, static image and
recovery checks. Check owner liveness before and after that review.
Require a separate owner review of the exact stable version, full source commit, native target,
signer fingerprint, both manifest digests, server digest and isolation
method. On macOS require the Apple Silicon Metal target and Mac sandbox,
then verify the designated signature and expected Developer ID team for
each staged image. An Intel build cannot use this Metal approval.

On Linux require an unprivileged user. A namespace review cannot silently turn into a Landlock launch. Each supported Landlock method requires explicit acceptance of its limitations and must match the probe exactly. A runtime-only CUDA support archive is ineligible as the server. These checks cannot establish the provenance of the owner's input. Keep that input outside the vault and the portable inventory, with no deserialization from the candidate.

After review, the same one-use permission change applies to the private Linux session server. The file must have a matching native little-endian ELF64 header and a nonzero entry point. Reject read-only or no-exec session storage. Keep the source, cache and libraries non-executable. Continue enforcing the separate file and network restrictions at spawn. Use `cargo test --locked -p rlq-vault --lib session_tree` on writable executable local storage and `cargo test --locked -p rlq-engine --lib owner_review_is_exact_and_native` for the inert tests. Native Linux qualification still requires the namespace, Landlock and authenticated socket trials.

On both platforms the first authenticated health response, including a loading response, restores mode 0600 through the original descriptor. Refresh the held change time only after verifying the previous stamp, mode and unchanged file identity, size and modification time. Revalidate the tree and continue watching the loaded images. Startup errors and shutdown also attempt revocation before deletion. A moved original loses its execute bit even if an unexpected replacement blocks cleanup. An abrupt watcher death before revocation or an OS error can still leave a protected session file executable. Never reuse a leftover session.

Production launch remains unavailable pending trusted owner handoff, a positive publisher control, loader qualification and abrupt interruption trials. The application contains no qualified release entries. The filesystem fixture uses inert bytes and never starts the staged file.

For supervised macOS and Linux jobs, bind the reviewed profile identity, selected local model pin and pin file stamp before hashing the launch inputs. At each job asset check, reopen the profile by absolute path, verify the pin contents and private access, and compare the stamp on both sides of the read. Replacing the pin with identical bytes still invalidates this job. Loss of this evidence fails the next supervision or request identity check. The periodic checks cannot detect every transient change between observations.

The watcher holds the original workspace directory open throughout the job. Require the expected private local directory to be empty before staging and again after the isolation probes, just before spawn. Verify the held path and the current directory identity after spawn and on each supervision tick, with or without the gateway. Once the watcher pins an authenticated socket, disappearance or substitution is an identity failure.

A gateway job permanently rejects further requests after observing an identity failure in its workspace, credential, vault generation, staged files, peer, socket or loaded images. Check liveness again after the private HTTP handshake before sending authenticated request bytes, and before answering model-list requests. Restoring the original directory cannot resume a rejected job. Stop the process group and clean up only matching objects. These checks cannot detect changes that occur entirely between observations.

A reader observes the absolute vault path, root and control directory identities, descriptor and optional writer record without creating or acquiring a lock. Start the runtime observation before resolving the model. Runtime review, comparison and drill check the observation again. The private watcher checks it during launch and supervision. Credential issuance requires the same vault. The supervised single-model session also requires the original model review. After authenticated readiness, check the private runtime cache and revalidate the model seal, snapshot and pin against the actual directory handle that will receive the gateway key. Verify that the destination path still reaches that handle before creating the key. Refuse another profile even when it holds an identical pin. Check the live job before and after delivery and discard the listener on failure. Any observed new writer invalidates the selection, even for unrelated work.

A writer can hold the same lock across multiple phases. Include the journal directory identity and sorted file names, identities, sizes and modification and change times in each observation. Check directory timestamps around enumeration. Limit the snapshot to 1,024 regular single-link entries and reject unsafe names, ambiguous entries and cross-device substitutions. Check all months to cover clock changes. Never open or replay journal data to make this comparison. Torn or malformed text confers no authority. Keep snapshots in memory only.

This detects observable journal changes by writers already active at the first observation. It provides no mutual exclusion. An active writer that leaves observed metadata unchanged and transient changes entirely between checks can still escape detection. File and credential verification remain mandatory.

The private watcher requires an expected size and SHA-256 for the executable, at least one model input and every declared library. The eventual owner must derive these expectations from authenticated records. The watcher opens each regular file through the directory API, rejects links and repeated identities, rejects assets in the working and credential directories, checks the expected initial mode of the program and hashes in 256 KiB chunks with cancellation checks. It retains close-on-exec descriptors and checks their identity, length and modification and change times against the paths before and after spawn and during supervision, including readiness and gateway liveness checks. A replaced file invalidates the session even if the new bytes match.

The executable and dynamic loader still use paths. These observations cannot prevent a transient substitution between checks or prove which libraries the loader mapped. Production use requires protected staging, independent trust, complete loader verification and a trusted owner handoff. The fixture derives its test executable digest locally and has no production launch authority.

The gateway-http build supports a supervised child serving engine.sock in its reviewed private working directory on macOS and Linux. Each health poll checks the directory, key and child again. The connected socket must report both the expected child PID and effective user before any HTTP request bytes are sent. Only GET /health is sent. Redirects are refused. A 503 leaves the child loading, a 200 signals readiness, and neither response establishes generation. Each exchange is limited to two seconds and a 16 KiB body. Until a verified progress source exists the ten-minute deadline runs from spawn. Losing the owner, cancelling the future or failing the checks drops the supervised job.

During service on macOS and Linux, the gateway repeats mapping checks independently of client traffic. It waits one second between completion and the next periodic check, including while idle or streaming. The 100 ms control loop keeps polling the same in-flight inspection. A failure ends service, revokes access and stops the supervised group. The periodic checks supplement the checks before sending credentials. Code loaded and unloaded between snapshots can escape observation.

On macOS the supervised gateway inspects the connected child's file-backed mappings before each upstream credential handoff and again when health reports ready. It runs the system `lsof` with the authenticated child PID and the text file selector under `mappings.sb`. Numeric output avoids hostname and service resolution. The single process has no fork permission. A nonblocking pipe, one-second deadline, 2 MiB output limit and 8,192-entry limit bound each observation. A warning, failed inspection, missing program or missing dyld invalidates the job. The supervisor checks liveness during the observation and keeps the leader unreaped.

Compare the observed path, device and inode to the program, library and input files held by the watcher. Permit canonical root-owned system files under /usr/lib and /System/Library without group or other write access. Reject unknown entries and ambiguous or malformed output. Keep paths and raw observations out of logs. A mapping identity failure remains fatal even after the observed state changes back.

Intel macOS is a preservation target. If the system observer omits a separate `/usr/lib/dyld` entry, the watcher must still refuse the session. The Intel test fixture reports `INTEL_PRESERVATION_LOADER_REFUSED` only for the specific missing-loader outcome. It checks a substituted program separately, repeats the loader observation, verifies the latched identity refusal and checks cleanup. This result supplies no evidence of successful inference or forwarding. Complete observations still require the normal positive controls. Apple Silicon never accepts the missing-loader outcome as a successful control.

These snapshots cannot distinguish executable mappings from mapped data or prove all shared-cache contents, previously unloaded images, child descendants or future loads. They do not establish publisher trust or qualify the production loader. Recheck the helper's output contract after macOS changes with the macOS gateway-enabled watcher and socket tests.

On Linux the gateway also requires mapping observations before sending the engine key and at authenticated readiness. It opens the unreaped child's directory relative to procfs, checks the executable link and file identity before and after reading the map and rejects a split or oversized observation. See the [kernel procfs documentation](https://docs.kernel.org/filesystems/proc.html) for the fields and concurrent read limits. A single observation is limited to 2 MiB and 16,384 regions.

The executable set includes the held server and libraries, the architecture-specific dynamic linker and the system names allowed by static ELF review. Resolve those fixed system names only in the supported host library directories and check canonical ownership and write permissions up to the root. Require the program and linker to appear. Match path, device major and minor numbers and inode. Reject executable model inputs, writable executable regions, shared executable mappings, deleted files and anonymous code. The kernel vDSO and the fixed x86-64 vsyscall page have separate checks. An identity failure invalidates the session. No map is stored. This does not prevent code from running before inspection or establish namespace isolation. Native x64 and arm64 tests with procfs remain pending.

The watcher records the directory identity, inode and change time of the single-link socket only after checking its peer PID and user and comparing observations before and after connecting. Subsequent liveness checks require the same endpoint. After confirming the process group has exited, shutdown removes the key and unlinks only a matching socket in the original private directory. A replacement causes cleanup to fail. A socket with no authenticated peer is left untouched. These checks rely on exclusive ownership of the private directory.

The subprocess test uses the test executable and a synthetic server. No production launch is enabled. A real release must demonstrate the socket, authentication and health contract before use.

The owner provisions the dedicated watcher over its anonymous stdin pipe. The watcher accepts exactly 64 lowercase hexadecimal bytes within two seconds. Never place the credential in an environment variable, argument, report or portable file. The owner keeps the sole writer. After the initial handoff any additional byte cancels the job, and loss of the writer or parent also stops it. The child receives null standard input and the private file path.

### macOS watcher restrictions

The macOS watcher starts the private server through the system sandbox tool using the profile embedded from `crates/rlq-engine/src/supervision/macos.sb`. It denies network operations except binding and receiving on the exact `engine.sock` path. The path is a literal profile parameter. The watcher never retries an unrestricted spawn. This restriction covers the server and descendants. The separate gateway remains responsible for the authenticated loopback listener.

The profile also denies filesystem writes outside the single reviewed, empty private working directory. The watcher owns the separate credential directory and remains responsible for key cleanup. The server can read its key and data but must not modify the key, adjacent files or model data outside its working directory. The profile separately denies file data reads and executable mappings by default. It allows reading the work tree, private key file, exact selected inputs, executable and declared libraries, the root directory itself, null and random devices, and system libraries. Executable mappings are limited to system library roots, the program and declared libraries. The root exception is literal and does not include descendants. Metadata queries remain possible.

The watcher passes paths as literal parameters. Only generated parameter identifiers and fixed rules enter the profile. It rejects noncanonical paths, nonregular files, hard links, duplicate roles and declared inputs inside the writable directory. These checks supplement independent release and loader verification. They do not replace it.

Run `python3 -B tests/isolation.py` on macOS for local comparisons, direct and linked file writes and the server socket exchange. The Python probe adds read and mapping access to its interpreter libraries for the test only. The Rust watcher tests use the embedded policy with explicit fixture inputs. Both child and descendant must be denied unrelated data reads, key directory listing, TCP, UDP and sibling Unix socket binds. The supervised gateway test checks communication with that restricted server. These qualification fixtures establish partial network coverage only. The profile does not prove resolver isolation. A real session still needs verified model and dependency paths outside the writable subtree. No offline drill receives credit from fixture outcomes.

Before launching a macOS server the watcher demonstrates working IPv4 and IPv6 loopback TCP and UDP controls. It runs its own executable under the server profile with the program path replaced. A pipe supplies exactly four high ports. The worker refuses unrestricted binds and requires explicit permission denials on all four outbound attempts. Timeout, unexpected traffic or missing evidence aborts startup. The watcher records private IPC only after authenticated readiness. The watcher also exchanges control bytes through a temporary sibling Unix socket in the private work directory. The worker must be denied access and the listener must stay quiet. Cleanup checks the directory and socket identities before unlinking the fixed name and requires an empty work directory before launch. An interrupted check can leave a stale socket, which blocks reuse.
The dedicated watcher verifies that only standard I/O was present at entry. It keeps both ends of the working control connection open, checks close-on-exec and verifies the connection again after the probe. Before each spawn the watcher refuses any open descriptor numbered 256 or higher. The probe requires the kernel to report every slot from 3 through 255 as closed through descriptor metadata. A permission error is inconclusive and fails startup. This tests launcher closure of inherited channels. It does not establish that sandbox rules could disable an explicitly passed socket. The server profile denies Mach service lookups. The watcher also makes a nonblocking connection to the local mDNSResponder Unix socket and closes it without a query. The restricted probe repeats the connect and must receive a permission denial. An absent service or ambiguous error fails startup. The resolver_socket observation describes only this IPC route. The macOS fixture also uses the system compiler and SDK to try DNSServiceCreateConnection under the embedded policy between two successful unrestricted controls. Service unavailability is inconclusive for DNS isolation. No host name is submitted and no external DNS service is contacted. Full system resolver coverage remains untested and protection remains partial after authenticated readiness.

Successful backend replies use a single-request HTTP connection. Check the gateway credential again immediately before each socket write, including streamed events and resumed writes. Revocation stops subsequent writes once detected. A periodic check still closes stalled connections. Bytes already handed to the operating system cannot be recalled. Static error replies contain no backend content and remain available after revocation.

### Private upstream requests

A ready Unix job can forward a validated text dispatch over a fresh connection to its checked socket. It requires the model, route and upstream credential from that launch. Each HTTP request uses a fixed local authority and a new authorization header. Neither client headers nor engine response headers pass through. The consumer drives the connection, so dropping a pending request or body closes the transport. A closed socket alone gives no evidence that a particular runtime stopped computation.

The adapter accepts an HTTP 200 JSON object or a requested event stream. Limits are five minutes, 16 MiB per response and 1 MiB per event. Event data must contain a single JSON object or the completion marker. Chat and text completions require the end marker. The [Messages stream](https://platform.claude.com/docs/en/build-with-claude/streaming) must end with a named message_stop or error event. The [Responses stream](https://developers.openai.com/api/docs/guides/streaming-responses) must signal completion, failure, an incomplete response or an explicit error. Where an event name accompanies a typed payload, they must agree. The gateway passes through failure events unchanged. EOF without a terminal event interrupts the response. The adapter rejects duplicate JSON keys, malformed or truncated events and direct credential echoes, including escaped JSON strings. A verified runtime must still demonstrate each advertised route, completion semantics and cancellation.

For all supervised event routes, stream verified nonterminal events as
they arrive. Retain the terminal event until the HTTP body ends cleanly.
Treat any later nonempty bytes, truncated HTTP body or failed identity
check as an interrupted reply. The original deadline and liveness checks
continue while waiting for the end of the body. Never send the held event
when completion fails.

### Single-model session

The watcher also requires an explicit `/v1/models` route to disclose its
model ID, including while generation is busy. It handles a permitted list
request locally without consuming a generation slot.

With gateway-http, a dedicated watcher can own a ready job and a loopback listener for that job alone. Session::bind requires a reviewed vault and separate private local home. It returns the client key file path through the private delivery channel. Session::run accepts up to sixteen simultaneous connections. A single permit covers engine forwarding through response completion or connection cancellation. Competing generation requests receive HTTP 503 and Retry-After while authenticated model listing stays available. The model list comes from the approved scope. Other requests require a permitted route, matching model and current credentials. While accepting or serving, the watcher rechecks the owner, child, working directory and keys every 100 ms. Revocation closes all connections and the listener and stops the supervised process group.

The ignored socket_policy_supervised_gateway test runs a loopback client, a temporary vault, a watcher, a test child and a descendant. It exercises the transport and lifecycle only. The separate coordinator trials exercise multiple watchers with synthetic replies. The CLI cannot launch a model through this test.

### Local runtime archive staging

StagePlan::review expects a caller-confirmed independent signer, a local source directory with engine.json, engine.json.sig and the named archive, and an existing controlled staging area. It checks the release, target, role inventory, file and archive digests, available publisher digest and allocation including the 2 GiB reserve. Review does not write. Only after write approval, stage repeats the archive checks while streaming the signed file list into fresh 0600 files. Reopening the payload must reproduce the signed inventory. A failed operation can leave a private partial directory. Its presence never establishes an installation or permission to run.

A signed server target may include one file with role quantizer and exact leaf llama-quantize (llama-quantize.exe on Windows). Companion archives cannot contain one. The role goes through the executable mode, hash, repair and static import checks. It cannot substitute for the server or CLI. The JSON inventory returns the optional SHA-256 independently of dependency status. The server code selection excludes the quantizer and calculates required libraries from server imports alone. No sizing invocation, executable qualification or conversion permission follows from this digest.

On macOS the quantizer staging verifier checks the exact private tree and hashes each file before and after signature verification. For each image, sandboxed system codesign first verifies the designated signature strictly across all architectures, then checks the pinned Developer ID Application team. The two calls share ten seconds per image, subject to a sixty-second budget for the set including hashing. The verifier polls for cancellation during hashing and while waiting for codesign. It rechecks source and cache identities before returning. Files stay non-executable. Fixture signatures exercise integrity and rejection only. Publisher qualification still requires a real approved release.

A separate Mac preflight rechecks the staged session on both sides of a disposable sizing probe. Only the trusted application can run in the default-deny profile. The worker must read one fixed 64-byte sentinel. It must be denied write opens on both sentinels, a read of the neighboring sentinel and a directory listing. The parent checks both sentinels before and after. Require working parent controls with blocked worker TCP and UDP over IPv4 and IPv6, a blocked local resolver socket, blocked unrelated Unix IPC and no inherited descriptors beyond standard I/O. No DNS query is issued. Reuse the bounded network worker protocol and remove only identified temporary entries. This result applies to the worker alone. It is never cached or reported as a qualified converter.

The model-specific probe adds literal read access for one selected weight and literal read and executable mapping permissions for its tool’s staged startup libraries. Only numbered parameter names enter the policy text. Keep the staged program out of the grants. After all baseline denials the worker checks a bounded private list of paths against the original file stamps, reads one byte from each file and requires denial of parent directory listings. A distinct exit code prevents a baseline result from satisfying this test. The worker does not load libraries or request mappings. A successful probe does not establish actual loader behaviour or authorize sizing.

A paired probe additionally requires matching expected SHA-256 values for the signed weight and the separate matrix. Give the matrix read access only. Reject aliases between roles and recheck both inputs across the sandbox probe. The comparison cannot authenticate calibration or authorize execution.

The tar and ZIP fixtures under archive/stored/stage use an ephemeral test signer whose private key was discarded. Both contain inert text. The ZIP fixture also carries a simulated publisher digest. Neither fixture describes an actual upstream release.

### Staged target recovery

The asset root is the target directory. SHA256SUMS lists the exact signed payload entries with the payload/ prefix in byte order. The model manifest and its files/ rules are unchanged. Each file starts on a fresh block. Stage planning charges for the list, two indexes, recovery bytes, the scratch spool and the reserve. Encoding checks every input digest and retains file identity across reads. After sync the process verifies both indexes, the recovery file and the list against its retained encoder result. A later process cannot use those writable files as a trust root. Independent manifest authentication remains required. On reopening, the verifier encodes the authenticated payload again into discard sinks with a bounded in-memory hash spool. Both index copies, the recovery bytes and the canonical list must match. No files are written by this check. Bare inventories and private caches report recovery_verified as false.

### Signed runtime source archive

The development source set at version level contains source.json, source.json.sig, source.tar.gz, SHA256SUMS and repair/. Its sole protected data file is source.tar.gz. Source authentication uses the independently confirmed runtime inventory signer and the existing runtime signature domain. The separate source schema accepts version 1, release, full commit, asset (source.tar.gz), asset_bytes, asset_sha256, optional publisher_sha256 and files. Each file has path, size and sha256. The target and source schemas reject each other's manifests.

The current archive reader accepts a bounded strict tar subset under llama.cpp-<full commit>/. It checks every member and requires a nonempty LICENSE and convert_hf_to_gguf.py there. No archive paths are extracted and no code is executed. The synthetic source fixture contains only a notice and comments. Its detached signatures also cover the two inert target fixtures through a separate disposable signer. No claim of compatibility with a current official source tarball follows from these checks.

With an independent key, engines list verifies any present source set and compares its commit to every signed target's commit. Partial source material fails verification. Legacy target-only directories report no source coverage.

### Explicit archive acquisition

`engines fetch` in the HTTPS CLI resolves a complete standard, extended or targeted selection from independently signed source and target records. A CUDA selection requires its runtime companion. Metadata requests use only the public latest stable release and the corresponding Git tag. Check each selected name, target, commit, size and available publisher SHA-256. Refuse absent targets, conflicting metadata and changed approvals. An unavailable online digest remains visible and the independent signed archive hash is mandatory. The source URL uses the full commit, with no tag or branch substitution.

The preview accounts for the archive bytes, signed records, directory allocations and normal free-space reserve. It grants no installation or execution authority. After explicit approval use a new private sibling of the destination. Address the source directly on codeload.github.com and permit at most one runtime redirect from the official GitHub release path to the fixed release asset host. Do not persist delivery URLs. Use no credentials, cookies or proxy. Reject challenges, compressed HTTP representations, unsolicited ranges, size drift and hash mismatches. Reopen the staged files through the same signed archive parsers as the offline installer. Check membership before no-replace promotion and verify the result again.

Bind the approved external records to the original source and target directories and the observed identity of each selected manifest and signature. Reopen the signed input root and destination parent by absolute path at each authorization check. Require a private parent outside protected trees, including unregistered vaults and remembered drive locations. Retain the audited stage snapshot through the exclusive rename. Check it after syncing staging and again after independently auditing the published result. These observations cannot detect a transient substitution that disappears between checks.

Reopen the external signed source and all selected target records before each metadata request, before staging, between archive operations and after final staged verification. Recheck approval, signed records and the named private staging folders before contacting the archive origin, before following the delivery redirect and at the first and periodic streaming checks. Compare both authenticated bytes and signatures with the exact approved selection. Stop before promoting a fetch if the external records have changed or disappeared. The private partial folder remains available for a separately reviewed retry. These checks use local records and add no network requests.

Keep the active profile, local host identity and original private lock bound to the approval. Recheck them at archive boundaries, during streaming at the first block and periodically after 8 MiB of progress, and before promoting a verified download. For offline installation check them again around staging, before saving recovery receipts, before promotion and before recording completion. A failed check stops the operation without undoing completed writes.

The Mac gallery uses the same checks. The native host grants a single matching review after separate records and output folder selections. Bind that grant to the drive, version, public key, target selection and optional partial name. The renderer cannot supply either path. Require a separate user action before querying GitHub and another approval bound to the plan hash and signer before transfer. Offline mode refuses this operation. Installation still needs its own folder selection and approval.

A fresh fetch stages under `.fetch-PLAN_ID.partial`. To reuse a previous transfer, explicitly supply that sibling name with `--resume-from`. Restrict lookup to a canonical UUIDv7 name in the controlled destination parent. Check the exact prefix of the selected archive sequence. Every present entry needs its matching signed inventory. Verify all complete archives through the installer parsers. The final archive may be missing or short and is then downloaded in full. Reject unexpected members, aliases, damaged full-length archives or a selection with no complete archive. Do not modify or automatically delete earlier staging.

Bind the earlier directory identity, file stamps, selection and expected digests to the new approval. Recheck online release evidence even for an entirely local payload copy. The preview identifies `reused_archives` and counts their sizes under `copy_bytes`. Reserve the full fresh staging peak. Copy verified data into newly created private files with stamp and digest checks. Audit all inputs again before and after promotion. No byte-range resume is attempted for an incomplete archive.

Keep acquisition separate from `engines add`, which rechecks the external input and produces the vault recovery records. The disposable fixture in `tests/engine_fetch.py` uses only inert payloads. Real archive compatibility still requires an eligible upstream release and a separately trusted inventory.

### Whole-version staging

During an approved installation, recheck the writer, profile, time bounds, local signing identity and named vault and source directories throughout staging. Check before each extracted file and at intervals of at most 8 MiB during source copying, extraction and repair writes. Check before promoting each target and before handing off the whole version. Loss of authority stops further staging at the next check. Recheck a reused version before accepting its proofs.

BundlePlan reviews a directory containing the three source inputs and one subdirectory per selected target. Each subdirectory supplies engine.json, engine.json.sig and the archive named in that inventory. A standard request requires all five standard entries. The full request requires the entire current extended table. An explicit single target can reduce the selection. A CUDA target always includes its companion, which must contain a CUDA 13 runtime library and a notice, with no server or CLI role. A companion cannot be selected by itself.

All selected manifests must authenticate under the same externally supplied key and agree on the release and full commit. The preview charges all expanded payloads, manifests, source, checksums, recovery data and directory overhead with one shared 2 GiB reserve. Each archive is checked again during staging. The version stays under a random private partial name until the whole tree passes verification. The installer then moves it without replacement to a private ready name derived from the version, signer and selected source and target inventories. A failure earlier in extraction can leave private partial data. Partial directories are never promoted or reused.

After an interruption, repeat the same add preview with the external files and signer. A ready name identifies only a candidate. Check the original archives and the entire staged tree again, including recovery metadata. Bind the candidate device and directory identity to the plan. Refuse changed contents, an ambiguous path or a different directory at apply time. A verified retry discloses the staging name and zero new payload copy bytes. It reserves space for the journal and directories plus the same 2 GiB safety margin. Both a fresh stage and a retry require explicit approval and no-replace promotion. Reopening checks the exact version membership, signed manifest digests, private files and recovery artifacts. These checks confer no execution authority.

The offline CLI accepts `engines add VERSION --from DIRECTORY --verify-key KEY [--target TARGET | --all]`. Version 1 plans bind the source directory and vault through private hashes and expose the signer fingerprint, full commit, missing publisher checksums and selected archive sizes and hashes. The copy count covers the compressed source and expanded target payloads. The peak estimate includes metadata and repair data. Approval does not persist a trusted signer. The command must supply the directory and key again for plan application.

Under the vault writer lock the action repeats review, checks the catalogue and approval binding, journals engines_add, stages the set, promotes without overwriting, then reopens the result. An interrupted operation after promotion may leave the new version visible without a completion record. Recheck using engines list with the independent key. A damaged or incomplete version blocks replacement. Run `python3 -B tests/engine_add.py` for the fixed signed fixture. Add `--matrix` with Python cryptography available to exercise temporary signatures over all target names, including CUDA companions. All fixture binaries are inert data.

### Local runtime recovery evidence

A runtime inventory authenticates the payload file hashes. It contains no signed repair index digest. An intact installation can regenerate its entire repair set from authenticated files. Once a payload is damaged, a self-consistent index on the drive is insufficient evidence for block repair.

Before promotion the installer verifies the entire staged set. For each target and the source it signs the regenerated index and recovery SHA-256 values and the canonical checksum list digest using the local identity. The signed statement uses its own domain and binds the vault ID and descriptor digest, release, external signer fingerprint, target or source, and exact signed manifest digest. The installer persists the signed receipts to the private catalogue before promotion. After the move it checks directory identity, regenerates every proof from the installed files and compares the resulting signatures with the staged set and stored records before recording completion. The plan binds the existing local public identity when available. Approval permits creating a missing local identity. Forgetting a vault removes its local receipts. No local key or signature is copied to the runtime.

A receipt can authenticate repair evidence only with the matching host key and freshly authenticated external manifest. It supplies no authority for program execution or accepting a different external signer. A stop before promotion can leave unused receipts and private staging data. These receipts cannot establish that any installation exists. A stop after promotion leaves repair evidence available in the installation profile even before the completion event. Run `python3 -B tests/engine_add.py --interrupt` to stop only disposable installer and removal subprocesses immediately after their renames, check the independent signatures and exercise recovery. Hosts without receipts can still check healthy copies by regenerating all expected hashes. Never infer a trusted index digest from a damaged copy.

### Authenticated runtime block repair

The vault asset scanner accepts an encoder proof or an authenticated local recovery receipt for the same canonical file list. It shares index validation, streaming assessment, padded-block checks and reconstruction with sealed model repair. The source and each target use separate repair budgets. A backup index is sufficient. With no valid index, every payload file must match its signed length and whole-file digest before rebuilding recovery data.

The caller must first authenticate the runtime inventory and bind the current scope, approval and journal to the same vault writer. The repair layer checks directory containment, file identities and damage positions and rechecks the entire set after preparing patches in private scratch space. Unlisted payload or repair entries, data beyond the recorded length, changed observations and insufficient parity block patching. Every patch is checked against an allowed file, aligned offset and exact unpadded length. Regenerated repair digests must match the authenticated proof before metadata replacement. The final check reads the repaired contents and both indexes again. A device failure during writes can still leave partial repairs.

By default the CLI action `engines repair VERSION --verify-key KEY` requires the installer's private catalogue, original local identity and independently confirmed external inventory signer. The action covers all targets in the local receipt set and the matching source. It authenticates each manifest even when the corresponding payload is missing, checks membership and commit agreement, and evaluates the independent recovery budgets. A nonrepairable set blocks the entire version before approval or a journal write. JSON inspections report the deficit, differing files, excess lengths, metadata status and damaged blocks per set.

On apply the command repeats preflight under the writer lock, checks each affected manifest again before repair, and finally verifies the signed source archive, payloads and recovery artifacts before journalling completion. A stale or consumed plan cannot authorise further writes. This flow cannot replace a missing signed inventory or recover an absent target directory. It neither enables execution nor changes the trust policy.

The Mac gallery uses the same version-wide checks with local installation receipts only. A dedicated offline review binds the selected drive, version and independently supplied public key. The native host computes the fingerprint separately. The renderer compares that fingerprint and the full set of platform names with the review. A clean or unrepairable version permits inspection only. Approval requires a fresh desktop plan and exact signer confirmation. Changing the selection or closing the review retires the pending plan.

### Detached runtime recovery records

Runtime repair checks the original private profile lock, host ID, vault path and the observed local catalogue, identity key and external receipt file. Check before journal intent, between components, during patch reconstruction, before each payload patch, before replacing repair metadata and before recording completion. A failed check stops subsequent changes. Retain any completed patches for fresh inspection. Do not remove a substituted sibling after an interrupted replacement. Local observations stay in memory. External trust still comes from the independent record digest and runtime signer.

Export checks the same approval and the source vault generation while auditing the installed version. Recheck the selected destination parent before exclusive publication and after readback. Inspect any output left by a failure after rename.

The installer can explicitly export receipts for an intact version with `engines export-recovery VERSION --verify-key KEY --to FILE`. In the Mac gallery, bind a single native folder selection to the drive, version and public key. Require the displayed plan hash and matching signer to approve disclosure. Both interfaces reject destinations within remembered drives or other managed trees and recheck the destination before publication. The plan discloses the exact output hash. Exclusive creation and read-back take place in a private directory outside the vault and profile. Independent media custody remains a user decision. The bounded record carries only format version, vault identifier, descriptor digest, release, external signer fingerprint, installation public key and the per-set signed receipts. No frozen vault or repair bytes change.

Use `--recovery-file FILE --recovery-sha256 DIGEST` together on the repair command. The digest must come from an independent trusted copy of the export plan. It binds the entire record and public key. The externally confirmed inventory signer is still required. The installer signature on every entry is checked against the authenticated inventory and scope. Conflicting remembered receipts or keys cause refusal. The Mac gallery asks for the digest and runtime public key before a native file picker grants one matching review for the selected drive and version. The renderer receives no path. Distinguish the external trust decision from ordinary local repair. Both interfaces privately bind the path, containing directory identity and file stamp in the review digest and repeat verification under the vault writer. A replacement with identical bytes needs a fresh review. Trust is limited to this invocation. The receiving host does not save the exported identity or receipts. A fresh local profile test simulates another host without proving physical portability.

### Permanent runtime removal

Include the sorted target names of matching conversion kits in the removal
and cleanup review. Check identities for the engine and kit parents, release
directory and target directories. Bind their presence and membership to the
approval, recheck before moving the runtime and during cleanup, and refuse
changed dependencies. This inventory does not assert kit integrity. Never
select kit payloads for runtime deletion.

The Mac gallery starts with retention enforced. A protected version needs a separate decision to request a new preview with retention released for that operation. The native host checks the supplied public key independently of the worker. The renderer binds the drive, signer, retention choice and version, differentiates installed and staged destinations and requires exact typed version confirmation. For both CLI and desktop, a zero-file plan is valid only for the operation-specific staging destination. Apply must authenticate the signed removal record even when no staged directory remains.

Only the installation profile can retire a version. Detached receipts grant repair authority alone. Removal requires a healthy set, exact inventory membership and a fresh permanent approval. A recorded generation protects its engine version even if the arithmetic check failed. The installation profile stores a private SHA-256 digest of the complete history for each newly recorded model, keyed by vault and model UUID. It advances only from matching prior bytes. A new destination can inherit this protection when the approved signed rows exactly reproduce the witnessed source history. A signature by itself cannot detect omission of a newer row.

For removal and interrupted cleanup the plan binds state, local pin and digest file stamps and the retention decision. A history narrows protection only when the private digest matches and all rows authenticate against the pinned model, including destination acceptance for copied evidence. Missing counterparts, old unwitnessed histories, unknown fields, invalid records or over 16 MiB of aggregate history keep all versions protected. A crash between writes may leave a mismatch. Preserve both copies for inspection. A mismatched digest also stops further appends. Named model acceptance receipts alone do not establish a generation. Unrecognised directories fail closed. The release option covers every potentially dependent model.

The writer checks file and state snapshots, journals intent, moves the version into operation-specific staging and verifies it again before retiring catalogue receipts. Only then may it unlink reviewed files. Before moving the version it persists a signed record in the private installation catalogue. The record binds the operation, installation key, descriptor, vault and staging identities, external signer, release, version directory, child directory identities, file stamps and hashes. It grants no deletion authority. The catalogue size limit applies before any rename.

`engines list` reports local pending versions as leads. To recover an interruption, preview `engines remove` again with the original signer and installation profile. The writer requires a fresh permanent approval and checks retention again. An unchanged installation still in place requires a full new verification. A moved installation requires the original signed record and a verified subset of its exact tree. Recheck the subset before and after retiring the receipts. Empty reviewed directories may remain after a partial unlink. If the version and staged directory are both absent, a fresh approval can finish local accounting without unlinking anything. Conflicting locations, unreviewed entries, missing trust, altered files and substituted directories fail closed. Pending records block forgetting that vault and adding the same version. Cleanup never follows a journal path or infers consent from an earlier plan. Legacy staging without a signed record needs independent inspection.

### Linux namespace launch checks

The private watcher uses a fixed, root-owned /usr/bin/unshare with [current-user mapping and a new network namespace](https://man7.org/linux/man-pages/man1/unshare.1.html). Reject root, mismatched effective IDs, symlinks, set-ID modes and group or other write access along the helper path. No shell, fork option or bare server retry is available. Keep the existing private socket and child process group. Treat the helper and host kernel as platform dependencies requiring native qualification.

Retain the watcher's [user and network namespace handles](https://man7.org/linux/man-pages/man7/namespaces.7.html) before launch. Allow up to two seconds for distinct child namespaces under procfs while checking cancellation and early exit. Hold those handles for the job and compare both pairs during supervision and before gateway handoff. Reject a missing or changed identity for the rest of the session. This observation covers the leader at sampling time. It cannot establish network, DNS, inherited descriptor or filesystem IPC coverage.

For a required native trial, use a disposable x64 or arm64 Linux host
with a non-root account, Landlock ABI 9 or newer, both system `setpriv`
Landlock options and permission to create the user and network namespaces
with the current UID mapped. From a reviewed checkout run

```sh
cargo fetch --locked
cargo build --offline --locked -p rlq-cli --bin rlq
python3 -B tests/isolation_linux.py --require-namespace
```

The required run fails on a missing capability. It includes both direct
Landlock fixtures, the supervised `linux_namespace_launch` test and the
private CLI worker checks. Retain the results for both architectures.
Running without arguments exercises the worker alone. A successful CI run
that skipped namespace creation cannot replace the required trial.
DNS qualification requires separate evidence.

On Ubuntu 24.04 and 26.04, the independent Landlock job on x64 and arm64 builds the ordinary CLI and runs `python3 -B tests/isolation_linux.py --ci`. First check positive loopback controls, unrestricted pipe refusal and silent refusal of both a foreign task ID handshake and an unsolicited socket request. The worker must exit with code 1 without acknowledging or sending traffic. These early refusals alone cannot establish which internal check stopped a request.

When ABI 3 or newer and both Landlock options are present, repeat the foreign controller check under the same file restrictions with a sibling socket before attempting namespace creation. The Python controller sends only its own task ID. Require silent refusal, no acknowledgement, quiet listeners and an empty workspace after removing the test socket. This check also runs when the host later denies user mapping. It cannot establish successful namespace isolation.

CI checks the Landlock ABI, trusted [setpriv options](https://github.com/util-linux/util-linux/blob/master/sys-utils/setpriv.c) and the fixed unprivileged namespace invocation. A kernel below ABI 3, a helper without both Landlock options or an explicit denial of namespace creation produces a warning and leaves both namespace trials pending. If unshare reports an explicit EPERM writing the current user mapping, repeat the check using the full restricted private worker command. Require the same exact mapping denial, exit 1, empty standard output, an empty workspace and quiet loopback controls before reporting that namespace qualification is blocked. Inconsistent capability results fail the job. On a supported runner require the exact ignored watcher test and the private CLI worker tests. Never treat a launched test failure as an unavailable host. Running without `--ci` still requires the worker trials on the selected machine. No mode changes host policy.

The [Ubuntu 24.04 run](https://github.com/eliharoun/reliquary-ai/actions/runs/52766984532) reported Landlock ABI 8 on both architectures. Both passed the two Landlock fixtures and refused the unrestricted pipe and foreign controller. Both skipped namespace testing because the installed setpriv lacked the Landlock options. Keep this baseline and check the [newer hosted images](https://docs.github.com/en/actions/reference/runners/github-hosted-runners) separately. Neither an OS label nor the presence of helper options establishes enforcement.

Before every namespace launch, establish TCP and UDP controls on both loopback families. Start a separate worker under the same helper options as the server. Require distinct namespace handles and the same executable device and inode as the watcher before sending exactly four ports over a pipe. Keep both ends of a tested close-on-exec socket pair open across the probe. The worker requires exactly the standard descriptors and a pipe on standard input.

Check [one-to-one user and group mappings](https://man7.org/linux/man-pages/man7/user_namespaces.7.html) and a [network namespace](https://man7.org/linux/man-pages/man7/network_namespaces.7.html) listing only loopback. Check both datagram routes before using any supplied port. Require [network unreachable](https://man7.org/linux/man-pages/man2/connect.2.html) for all four restricted attempts, a successful worker result and quiet controls. Reject ambiguous errors, custom ephemeral ports below 32768 and unavailable control families. The macOS probe still requires permission denial and ports of at least 49152.

Use the vault's temporary sibling socket for both the inherited channel control and an independent pathname IPC attempt. The worker checks the private directory, socket type and owner. On connection, both processes check [Unix peer credentials](https://man7.org/linux/man-pages/man7/unix.7.html) against the expected PID, user and group. Recheck namespace identity before acknowledging the worker. Record reachable only if the worker confirms the acknowledgement. Require explicit permission denial with no accepted connection to record blocked. Abort on contradictory outcomes, queued connections, missing or substituted objects and timeouts. The namespace alone leaves the sibling socket reachable. In the supervised trial require explicit denial on Landlock ABI 9 and newer, and expect reachability on earlier supported kernels.

Leave the engine's private IPC pending until authenticated readiness. A reachable sibling, an untested resolver socket or missing DNS evidence prevents an enforced rating. Probe two fixed stream sockets on Linux, the [systemd-resolved NSS endpoint](https://man7.org/linux/man-pages/man8/nss-resolve.8.html) and [glibc nscd endpoint](https://github.com/bminor/glibc/blob/master/nscd/nscd-client.h). Use nonblocking connects and close immediately without sending a request. An accessible socket is evidence of a reachable IPC path even when the other service is absent. Only two explicit permission denials with stable positive controls for both paths support blocked. Hold both socket inodes during the worker trial and recheck identities and connectivity. Absence, symlinks at the endpoint, queue pressure and replacement cannot establish denial. The aggregate worker result is private to the watcher.

These observations cover the two named paths. They do not identify the running service or establish DNS suppression across other resolvers, D-Bus, proxies or direct traffic. Keep DNS untested. No public DNS query is made.

### Linux Landlock network fallback

On ordinary non-root Ubuntu x64 and arm64 runners, Verify runs
`python3 -B tests/linux_landlock.py`. The read-only ABI query selects
the filesystem replacement test from ABI 3 and the supervised launch
test from ABI 4. Each eligible test must pass by exact name with a
single recorded result. A missing test or ambiguous probe fails the job.
A confirmed unsupported kernel produces a warning for each skipped test.
Check those warnings before using a run as evidence. Passing these two
fixtures cannot establish strict namespace isolation or qualify a release.
Run `python3 -B tests/linux_landlock_test.py` on any development host
to check the selection and result parsing separately.

The independent `linux-landlock` jobs report the last observed check on failure.
A label locates the last checkpoint reached and does not establish the cause.
The fixture uses private exit codes 111–117 for worker failures. None can
count as a successful observation. Only fixed labels reach CI annotations.
Reproduce locally on the same architecture and ABI to examine detailed errors
without publishing raw subprocess output.

The private watcher accepts a separate limited-isolation selection. Never retry a failed namespace launch automatically. Never choose this path for a strict request. The public launcher and owner approval flow remain pending. The method names in the action schema distinguish `landlock_tcp` from `landlock_tcp_udp`. Both are at most partial. These network rules do not confine files, all network protocols or local service access.

Use [Landlock network rights](https://docs.kernel.org/userspace-api/landlock.html) through the Linux-only [landlock 0.4.8 crate](https://docs.rs/landlock/0.4.8/landlock/enum.AccessNet.html). Apply restrictions on a fresh spawning thread for each process. Keep the watcher available for unrestricted controls. Require all TCP bind and connect rights with an empty allow list. Require a second complete UDP bind and send layer where supported. Accept its absence only on effective ABIs 4 through 9. Reject partial rule application, inconsistent kernel reports, errors and any difference between the worker and server method. Check no-new-privileges on the spawning thread and during supervision. This property cannot establish network isolation by itself.

The Landlock worker gets a connected Unix socket on standard input. Before accepting ports it checks no-new-privileges, peer PID against its parent and both effective IDs. The restricted spawning thread stays alive for a bounded handshake. It sends its positive thread ID as four big-endian bytes. The worker verifies the device and inode of its own executable against `/proc/<peer PID>/task/<thread ID>/exe`, then rechecks parentage. The kernel resolves the thread under the authenticated process. A thread outside that process cannot supply the identity.

The spawning thread shares the worker’s [Landlock domain](https://docs.kernel.org/userspace-api/landlock.html#ptrace-restrictions). The process leader may be in a different domain, which can deny [reading its executable link](https://man7.org/linux/man-pages/man5/proc_pid_exe.5.html). Require one acknowledgement byte of value 1 and end of the reply stream within the timeout. Kill and reap a failed worker. The watcher independently checks the child executable before supplying the mode and ports.

For the request, a single byte specifies expected UDP denial before the four control ports. Require permission denial for TCP bind and connection on both loopback families. For TCP-only protection, require successful UDP sends and a matching packet on each listener. With the UDP layer, require explicit denial for bind and send. Unexpected traffic or ambiguous results fail the trial. Keep the resolver, inherited descriptor and sibling controls.

On a disposable non-root Linux host with Landlock enabled, run `cargo test --locked -p rlq-engine --features gateway-http linux_landlock_launch -- --ignored` for each supported network layer. The descendant also checks that TCP bind is denied. Confirm failure on unsupported kernels. Repeat the independent CLI harness for the foreign controller case. Keep actual kernel enforcement pending until these tests run on the native matrix.

### Linux workspace and file access

Starting with Landlock ABI 6, both Linux launch methods require a separate layer that confines new abstract Unix socket connections to the restricted domain. Check with a live listener outside the domain before and after applying restrictions. Require permission denial inside the domain and verify that the preconnected channel still works. On ABI 3 through 5 the abstract socket control remains reachable.

On ABI 9 and newer the same mandatory layer also handles ResolveUnix with no grants. The restricted worker and server cannot initiate pathname socket connections, even inside the workspace. The worker retains its inherited control channel. The server can bind its private socket for the watcher to connect from outside the restricted domain. Reject any error, partial enforcement or ABI change while installing the layer. Keep older kernels limited and record observed IPC results independently. This control alone cannot establish DNS isolation.

Both private launch methods require the [Landlock filesystem write rights through ABI 3](https://docs.kernel.org/userspace-api/landlock.html), including truncation and cross-directory references. Handle the whole set and grant only regular file creation, writing, truncation, file removal and socket creation under the private working directory. Keep model data, the program, libraries and credential outside that directory. The writable directory starts empty. No symlink, device, FIFO or subdirectory creation is granted. Metadata remains visible. It does not prevent every metadata change, communication with another process or access through an existing writable file descriptor.

In namespace mode, first verify that the kernel can create the required ruleset. The fixed unshare helper needs to complete user and group mapping before the write restrictions take effect. Run [setpriv](https://man7.org/linux/man-pages/man1/setpriv.1.html) from /usr/bin after unshare, with no-new-privileges, the explicit rights list and a workspace rule relative to the inherited working directory plus individual file grants. Apply identical root ownership, mode and path checks to both helpers. Require the [named rights](https://github.com/util-linux/util-linux/blob/master/sys-utils/setpriv-landlock.c) and reject a missing or incompatible helper. Recheck no-new-privileges with the namespace handles. Never retry without restrictions.

In the separate Landlock network mode, bind the rule to the verified directory descriptor and require full filesystem enforcement before the spawning thread installs the network rules. Prepare output descriptors for the null device before restricting writes. Verify the device identity and grant no general write permission to device paths.

For either mode, the watcher creates a disposable non-secret file with 64 ASCII zeroes in the private key directory. Check owner, mode, content, link count, identity and stamp. Require successful non-truncating write opens by the watcher before and after the probe. Only an explicit permission error on the worker's write open counts. Refuse missing or changed controls. Remove the exact file before server launch. A hard interruption can leave the marker behind and the next launch requires an empty private key directory.

On native Linux repeat both launcher trials and the standalone harness after any kernel or helper change. Check that the fixture and its descendant can create their workspace records and cannot open the model or library for writing, create an outside file or create a symlink. The leader also checks credential write denial. The standalone namespace harness includes a negative case with only no-new-privileges. Linux execution and helper compatibility are pending.

Both methods handle ReadDir. The server and descendants can enumerate only the workspace. During qualification require successful workspace enumeration and explicit denial for the parent, the key directory, its alternate path, the filesystem root and /proc/self/fd. This restricts listing names. It cannot hide metadata at known paths.

The trusted probe needs a descriptor inventory before any network activity. The namespace helper grants directory reads for /proc/self/fd. The direct Landlock worker receives directory reads across procfs because the spawning thread applies its rules before the child has a PID. Neither exception applies to the server. The worker must list exactly the sibling socket in the workspace. It opens the key directory using a fixed [O_PATH handle](https://man7.org/linux/man-pages/man2/open.2.html), requires permission denial for enumeration and checks the two fixed marker names relative to the handle. The watcher independently checks the exact directory identity and three entries before and after the test. The standalone negative case grants extra directory access and must fail before contacting the sibling socket.

Both methods handle ReadFile and Execute. Grant reads in the workspace. Elsewhere, allow only the executable, loader, selected system libraries and role-specific inputs. Grant execution only for the executable and loader. The server reads its held model, library and credential files. The worker reads the write control and, in namespace mode, its own user and group mappings and network interface list. Keep the actual credential out of the worker policy. The worker must receive an explicit permission error opening a second disposable read control. The watcher checks its contents before and after the probe. Repeat the namespace trial with a deliberate extra read grant and require refusal before socket contact.

A Linux server needs a writable profile filesystem that permits execution. Check the held profile directory before and after resolving the native runtime’s system dependencies, again before creating the session tree, and independently on the staged image before enabling execution. Refuse a read-only or `noexec` mount. Never relocate the session to a different filesystem automatically. A vault or passive cache can still store runtime bytes without granting execution.

When selecting a stored Linux CPU runtime on its native host, check the required system library names against the current loader and library files. Missing or ambiguous dependencies make the selected build incompatible. Do not mark the archive damaged or fall back to an older version. This early check does not authorize launch. Repeat the check independently at launch. Storing a build for another host does not require its libraries here.

Before authorizing the Linux server, capture the loader and the canonical targets of permitted system library names. Require each system dependency of the server and its transitive startup libraries to resolve to a single target and appear in the executable mappings. Imports used only by other tools do not impose startup requirements. Use the same snapshot for read grants and readiness. Reject changes to aliases, file identities or change times, including an alias redirected to another permitted file.

Check canonical paths and device and inode identities. The direct Landlock method also verifies descriptors before binding the grants. Derive credential and control file identities from their held descriptors. In both launch modes enter the verified workspace through its close-on-exec descriptor under /proc/self/fd. Hold that descriptor until spawn returns. Native trials must show successful model and library reads and denied unrelated reads in both the leader and its descendant. Keep the independent executable mapping checks. An execute rule alone does not verify loaded code.

Namespace launch applies [two Landlock layers](https://docs.kernel.org/userspace-api/landlock.html#layers-of-file-path-access-rights). Before unshare, a dedicated spawning thread grants reads and execution by verified descriptor, including the two helpers and individual root-controlled helper dependencies. The worker alone needs procfs read access in this outer layer. The server receives no procfs file grant. After mapping, setpriv applies the final file rules, including the three worker procfs files where applicable. A replacement outside the initial grants cannot acquire read or execute access just because the helper resolves a name again. Keep checking file contents, endpoint and executable identity independently. The intersection cannot distinguish substitutions between already permitted files, in-place changes or aliases of permitted inodes.

Run `cargo test --locked -p rlq-engine namespace_layers_refuse_replacement_after_first_grant -- --ignored` on a disposable Linux account before testing the complete launcher. Confirm a control remains readable and an unrelated replacement is denied even if selected by the second layer. The standalone Python harness exercises the final layer only. Native helper dependencies and enforcement remain unverified.

### Detached program evidence

Use a separately trusted same-release CLI and a public key obtained outside the writable drive. Pass the key as `ed25519:` followed by standard base64 of its 32 bytes. Supply a separate evidence directory with `programs.json` and `programs.sig`. The verifier never takes a key from either input directory. Path separation cannot establish independent provenance.

The private release inventory is external to the vault. Its JSON object has exactly three fields. Integer `version` is 1, string `release` equals the verifier package version, and `files` maps each required relative path to an object with its exact positive byte count in `size` and lowercase hexadecimal SHA-256 in `sha256`. Duplicate keys are invalid. The JSON limit is 64 KiB. Sign the ASCII prefix `Reliquary-ai portable programs v1` followed by one LF byte and the exact JSON bytes with Ed25519. Store the detached signature as padded standard base64 with no whitespace.

The only file paths are the three root launcher names and `reliquary/<target>/reliquary` for each target in the recovery kit matrix. Windows uses `reliquary.exe`. Limits are 64 KiB per launcher and 512 MiB per program. Reject additional entries in the program tree. Other vault contents are outside this check. The result reports the inventory and signer SHA-256, release, file count and bytes. Check the release digest separately for freshness. File permissions, dynamic dependencies, OS trust, later substitutions and runtime verification remain separate. Never use a successful result as launch authorisation.

The verifier rejects overlapping directory trees. Experimental Windows support requires a local drive letter, backslashes, exact directory entry spelling and at most 64 components. It checks the mount against enumerated NTFS, exFAT or FAT32 volumes and opens each component relative to the parent handle. Reparse points, offline or recall attributes, multiple file links and missing identity information cause failure. File identities and timestamps supplement the digest check. Shared handles cannot exclude concurrent writers. Keep the input stationary throughout inspection. Windows write support and native filesystem qualification remain pending.
