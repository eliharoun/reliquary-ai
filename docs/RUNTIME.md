# Stage 2 • Run offline

Begin only after Gate 1. Keep engine acquisition, verification, execution and evidence separate. Offer to store engines on the next save after this stage ships. State the incremental bytes first. A user can preserve a model without engines. Do not fetch a missing runtime during an offline run.

## Engine bundles

1. Resolve the newest appropriate stable official llama.cpp release, excluding nightlies, prereleases and ambiguous matches. Match a live, versioned table of target OS, architecture, minimum OS, backend and archive type. Check the release and CLI assumptions in RELEASE.md. Record release tag, full commit, asset names, sizes, available publisher digests and the program's own SHA-256 values. Never silently select a different architecture.
2. Standard offers Windows x64 CPU and Vulkan, Apple Silicon macOS and Linux x64 CPU and Vulkan. --all adds available Linux arm64, Windows arm64 and NVIDIA CUDA builds. Offer the Linux arm64 build explicitly to that target. Clearly list unsupported targets and fail a promised bundle when required items are absent. Intel Macs can store and use a separately selected compatible local provider. Never imply that an unavailable binary is bundled.
3. Store `engines/llama.cpp/<version>/<target>/` including engine.json, executable, required libraries, licence notices, asset inventory and repair set. Store source.tar.gz at version level including conversion scripts, with checksums and recovery coverage. Give each signed asset set an explicit root and canonical file list using the same block geometry as models. Preserve versions referenced by proven runs and lift that retention only by explicit action after a clear consequence.
4. Download in staging. Reject absolute paths, traversal, links, devices, duplicate destinations, conflicts with reserved host files, unexpected executable roles and unbounded extraction. Enforce maximum expanded bytes, entry count, depth and per-file limits using both metadata and streamed totals. Never execute archive installers. Verify the expected inventory and all publisher digests available. Record missing upstream evidence visibly.
5. Verify the bundled program, launchers, runtime and transitively loaded libraries against signed manifests whose trust comes from outside the writable drive. Use release verification material in a separately trusted application or an independently confirmed signer. A checksum beside an executable is insufficient. Do not automatically run unverified components. A brand-new host must have an OS-trusted signed entry point or an explicit independent verification step. No script can authenticate itself after launch. Document the trust boundary in START-HERE.txt.
6. Copy a verified runtime into an isolated user-only local cache to support no-exec or slow media. Reverify manifest, binaries and dependencies before every launch, including cached versions. Restrict search paths and working directory to trusted locations. Never load libraries from a model folder. Cache keys include content digests, target and backend. A cache change invalidates proof.

### Online metadata consistency

The explicit online inventory checks the stable release metadata before looking up the exact tag under the official repository. A lightweight reference must point directly to the full release commit. An annotated reference requires a matching object ID and tag name, and its immediate target must be that same commit. Nested tags, branch targets, redirects and mismatches stop the check. Construct all request paths locally and ignore URLs inside the reference. Only public version and annotation identifiers enter these requests. The offline inventory never needs this lookup.

With a supplied verification key, compare authenticated inventories for the exact latest version only. Check both source and target commits against the tag. Check each target against the corresponding published archive name, size and available SHA-256, even if another target is unavailable. Reject conflicting evidence with exit 6 and `ALTERED`. Do not infer which side changed. The original package checksum comes from the signed inventory. The comparison never reconstructs a package from extracted files or treats a matching checksum as executable trust.

The result includes `source_commit_matched` when a signed source was compared. Target `release_comparison` values are `sha256_matched`, `no_digest` or `unlisted`. The last two indicate missing evidence. Omit the field for offline, unchecked and other-version inventories. Keep the recorded `publisher_digest` flag independent of the current online result. Incomplete bundles still expose no candidate URLs.

Run `python3 -B tests/runtime_release.py` with the normal HTTPS debug CLI for a disposable live check. Valid metadata can still describe an incomplete release. Independent signing trust and loader checks remain mandatory.

## Capacity and fit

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

The private watcher requires every such library in its mapping observations alongside the server. Linux checks executable mappings. macOS uses file-backed text observations that cannot prove execution permissions. Neither snapshot detects every transient load or establishes OS trust. These checks grant no execution permission.

The watcher accepts that internal selection, binds its relative paths once below a canonical payload root and rechecks the files. It cannot accept separate program or library overrides. The selection alone does not establish a trusted signer, a protected executable directory or the contents of a loaded process. The production owner handoff remains unavailable.

### Text model inputs

After a full check and a preliminary fit, the local run preview and offline drill recheck the independent local pin, signed copies, directory identity and file stamps against that check. The same GGUF selection rules used during sealing must reproduce the signed entry as the first shard of one complete variant. The first shard must provide tokenizer and chat template metadata. Signed weight roles must agree with classification. The text watcher receives only the ordered weights. It cannot take a caller-defined list of paths. Projectors, adapters, external templates and helper files receive no read permission through this selection.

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

Poll /health. Treat tested 503 as loading and 200 as ready. Bind readiness to this child and endpoint. Record actual progress, loading errors and memory pressure. Stop if it exits or makes no progress for ten minutes. Translate insufficient memory, unsupported architecture and damaged input into safe next commands. Check shutdown, key deletion and cache isolation.

## Isolation and proof

| Platform | Preferred restriction |
| --- | --- |
| Linux | User and network namespaces with private Unix socket where allowed. Otherwise apply available Landlock rules with explicit capability reporting. TCP-only denial is partial. |
| macOS | If supported, use a tested sandbox-exec profile denying external access with only the necessary local IPC. Otherwise clearly report missing enforcement. |
| Windows | Report unsealed in Stage 2 unless an independently tested supported isolation mechanism is added. Never claim Windows enforcement from an offline application setting. |

Launch a trusted probe with the same effective restrictions before each session. Compare a reachable control and a listener the restricted process should not reach. Test applicable TCP, UDP, DNS, IPv4/IPv6 and inherited handle paths without calling public services. Keep permitted IPC functional. Report each of application offline mode, actual isolation mechanism, observed coverage and untested paths. A single failed connection or physically disconnected cable cannot prove enforcement. If strict isolation is requested and unavailable, fail safely. Otherwise explain the limits before the person elects to continue. External engines have their own trust boundary.

Run previews and offline drills read optional `generations` entries in the existing mutable model state object. They leave state unchanged. The current reader accepts at most 1 MiB of state and 256 entries. Each entry holds a `record` string of at most 4096 UTF-8 bytes and a standard padded base64 `signature`. Authenticate the literal bytes after the domain `Reliquary-ai generated text v1` and one LF. Use the vault public key only when its fingerprint matches the independently pinned model signer. Require the exact local pin, including vault, model, sealed record and content. For a copy under the same signer, allow only the original vault ID to differ and require the destination's signed acceptance of this exact model, record, content and signer. A missing or invalid acceptance prevents the foreign record from affecting selection.

For a new model copy, the approval plan binds the count, size and SHA-256 of the filtered generation state. Preserve the literal signed record and signature. Exclude other envelope fields, unknown proof fields, chat transcripts and unrelated mutable state. Check the approved data again under the destination writer before publishing the model. Use exclusive creation and verify the bytes on read-back. An interruption can leave a state file before model publication. A retry leaves existing destination state alone, including unknown fields. Incremental copies do not merge histories. A runtime still needs its own installation and independent review on the destination.

For the fixed chat-v1 settings, require the context, ordered weight digest, exact embedded primary GGUF template digest, target and backend, and total memory rounded down to a power of two in GiB. Require a nonfuture UTC timestamp, generated_text outcome, at least eight visible tokens and positive speed in thousandths of a token per second. Check the independent inventory signer, stable release, server, complete target inventory including dependencies, and source inventory digests against freshly reviewed candidates. Prefer the latest applicable generation by timestamp. An explicit release pin always takes priority. Missing or inapplicable history leaves normal release ordering intact. A runtime authentication or integrity error still stops selection. Mutable history can be removed or replayed and is never execution authority. The production watcher does not yet issue these records.

Distinguish a successful start, a generation of at least eight visible tokens, a passed capability test and an enforced offline drill. For proof record content ID, input and template digests, engine/dependency digests, target, coarse hardware class, backend, settings including context, test ID and version, date, visible outcome and measured speed in state. Keep personal identifiers local. Retain the exact working version after first successful generation. Label that evidence “generated text”. A capability pass additionally requires a deterministic, meaningful check. Use a short verifiable response for chat, a bundled harmless image with a verifiable result for vision and validation of a harmless structured call for tool support. Never execute generated tool calls in a drill. A change in any relevant input invalidates the current proof while keeping history.

## Gateway and chat

The internal gateway is the only application-facing interface. Bind to 127.0.0.1:8642 by default, configurable loopback port. Refuse other binds except explicitly paired Stage 5 sharing. Validate Host exactly against localhost or 127.0.0.1 with the active port, reject unapproved Origin values, omit wildcard CORS, and require a bearer or x-api-key credential for APIs. Use distinct random gateway and engine credentials. Scope gateway access to the user and vault, store it locally with restrictive permissions, expose it only through an intentional private display or file channel and support revocation. No secret in logs, ordinary JSON output or portable records.

Forward /v1/chat/completions, /v1/completions, /v1/embeddings, /v1/responses, /v1/models, /v1/messages and /v1/messages/count_tokens. Preserve streaming with bounded backpressure and cancellation. Strip incoming credentials and replace only with private upstream authentication. Validate requested models and routes. No arbitrary URL proxy. Test native support or a verified adapter per endpoint. Explain unsupported operations without fabricated output. Apply request/body and time limits.

- Terminal chat streams responses with /help, /new, /save and /quit. Suppress separate reasoning streams by default. Escape control characters from generated and remote text.
- Browser chat serves a self-contained local page. Exchange a short-lived single-use token for an HttpOnly, SameSite=Strict cookie. Remove the token from browser-visible history promptly, use no-referrer and no-store, protect mutations from cross-site requests and set CSP default-src 'self'. Use external same-origin assets without inline unsafe script. Render text or sanitised Markdown only. Never load remote assets.
- Chat history is local only, configurable, removable and disabled by --no-history. With history off do not persist transcripts in logs, crash dumps under application control or reports. Provide a clear-history action. Keep cache and private state clearing explicit and separate from signing key removal.

## Existing providers and portable launch

Use the stored engine by default. When the exact model is already available by checksum or the user selects a provider, offer Ollama on 127.0.0.1:11434 or LM Studio. Test installed versions before relying on commands. A name match is insufficient. Show import and disk effects before execution. For Ollama generate a controlled Modelfile containing `FROM <path>` with a validated local path, then use ollama create. Never use repository instructions or interpolate a path into a shell. For LM Studio use `lms import <file> --symbolic-link --user-repo <publisher>/<model>` for an explicitly connected-drive workflow or --copy otherwise. Never invoke without one of these modes. The external link must reside outside the vault. Verify original presence and checksum after any import.

From Stage 2, vault create and copy include signed programs for all supported distribution targets and the three launchers when the verified portable bundle is available. Ship the bundle with offline installation media or explicitly approve its acquisition. Never imply a missing target is installed. Launchers resolve themselves safely, quote paths, choose the correct target and run `reliquary open --vault <here>`. open prefers a fitting proven model and starts private browser chat. If none fits, show requirements. Write only local user and cache data for a read-only drive. Offer cleanup of session data. Explain OS trust prompts, independent verification and manual startup.

## Recovery drill

`check --drill` forces offline operation, checks the collection fully and reports each model as failed verification, archive-only, too large, unsupported, missing runtime, isolation unavailable, opened or capability-tested. For each eligible model enforce isolation, run a bounded test, stop it and record results. A model can have a successful offline launch on a disconnected host without satisfying enforced isolation. Never conflate these outcomes. Generate text and JSON reports in the vault with approval, or provide results on stdout or an approved alternate location for read-only media. No user prompts in reports. Exit 6 if any required check, isolation requirement or eligible capability fails. A skipped model never earns proof.

The current read-only drill accepts an optional independent `--verify-key` and, with that key, an exact `--engine-version`. The CLI checks each model first. Each eligible row can prefer its own previously working version. Rows reuse the same verified candidate for each requested version during this drill. A verified static selection yields `runtime_checks_pending`. A signature or integrity failure yields `runtime_verification_failed` without changing unrelated model outcomes or trying an older version. No key means no runtime inspection. The report carries no launch authority and awards zero capability passes.

### Development transport qualification

Gateway refusals before a response starts return a JSON object with a stable `error.code` and a fixed English `error.message`. Unsupported routes or options return HTTP 501 with `unsupported_operation`. A busy or unavailable runtime returns HTTP 503 with `service_unavailable` and a five-second Retry-After header. Messages omit client data and upstream diagnostics. A failed stream closes without a fabricated completion event. HTTP framing failures may close the connection before the gateway receives a request.

With the gateway-http feature, Listener::bind uses IPv4 loopback exclusively. The caller must own the authorised session and supply an independently verified route list and backend. Each serve_one accepts one HTTP/1 connection, handles one request and closes the connection. The header deadline is five seconds, the body deadline ten seconds and the connection deadline five minutes. Dropping the future drops the connection. A backend must tie its work to the response stream and cancel on drop. Its only input is the validated dispatch with the private engine credential. It must never log credentials or client content.

The only query exception is exactly `POST /v1/messages?beta=true` for the Claude Code text adapter. Require the same authentication, supported Messages route, strict JSON and allowed model as plain Messages. Require streaming, 1–8192 output tokens, an empty tools array and metadata containing only a user ID of 1–4096 bytes. Discard both fields. Accept 1–1024 text blocks in the system prompt and each user or assistant message. Join consecutive blocks within each field using two newlines. Reject extra fields, media and tool blocks. Revalidate the normalized request and forward to the plain route without any query.

The optional `Listener::codex_text` and `Session::codex_text` modes restrict a dedicated gateway to a single-turn Codex 0.138.0 Responses protocol. The approved route and model must already be in scope. Accept only the tested streaming profile with storage off, text-only developer and user messages and the exact digest of its three residual built-in declarations. Remove the declarations, tool options, installation ID, cache key and empty options before dispatch. Preserve the instructions and distinct roles. Recheck the normalized shape before supervised forwarding. Ordinary gateway sessions continue to reject structured Responses inputs.

In this mode the response filter checks event structure, order, identifiers, assistant role and exact agreement between deltas and completed text. It limits frames and accumulated text to 1 MiB each and the stream to 16 MiB. It emits only validated text events and waits for EOF before reporting completion. Extra events, function calls, media, truncated streams and unknown fields abort the stream. The exact protocol is tested with a synthetic backend. A runtime with additional event fields requires independent review before use.

The current text subset accepts a prompt string for completions, an input string for embeddings and responses, and plain role/content messages for chat, messages and token counting. Reject unrecognised fields and nested media or tool inputs. The socket fixture exercises synthetic JSON and event-stream responses. Run it on an isolated host with loopback enabled.

```sh
cargo test --locked -p rlq-engine --features gateway-http socket_policy -- --ignored
```

The fixture gives no evidence for a particular upstream model, client or engine. Keep CLI serving disabled until verified runtime supervision, local key ownership and native route compatibility are available.

### Private browser transport rehearsal

The development browser listener uses an ephemeral IPv4 loopback port,
the fixed embedded page, a one-minute single-use fragment ticket and a
session-only HttpOnly cookie. Each prompt goes through the validated chat
route. The backend supplies structured events. Only visible text deltas
reach the page, limited to 64 KiB per delta and 1 MiB per response. The
listener retains no transcript. The page resends complete prior question
and visible answer pairs from memory. The gateway assigns the roles. The
page asks for a fresh conversation after 16 completed turns or more than
512 KiB of encoded prior turns. These transport limits do not predict a
model's token budget. Clearing the page aborts a pending fetch and drops
the conversation. Closing the session revokes access.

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
and replay refusal. It supplies no inference, model or isolation proof.

### Scheduled gateway integration

The optional HTTP router takes an authorised target list from its supervisor.
Each exact model ID has its own runtime, context, reserved bytes, permitted
routes and upstream key. The supervisor supplies a conservative memory budget
including the supported parallelism. Router::serve owns up to sixteen connection
futures and checks idle slots every 250 ms between sweeps. The default idle
interval is ten minutes. A separate access check runs every 250 ms even during
a stalled stop. Losing access ends the serving future and cancels its connections.
The supervisor still owns shutdown of the underlying processes. Callers driving
serve_one individually must also drive idle expiry and monitor session access.

A queued connection owns a cancellable ticket. A dispatched request keeps its
lease until both the response stream and any supervisor-held work release it.
A supervisor that detaches work must hold its lease until cancellation is
acknowledged. A failed or interrupted start or stop must be reconciled through
an idempotent stop before the slot can be reused. The router returns HTTP 503
with Retry-After on exhausted capacity or queue limits. It inserts SSE comments
only before the first event or after complete event boundaries.

The loopback tests use a synthetic supervisor. No CLI execution is enabled by
this interface. The production supervisor must still verify installation,
model inputs, backend, isolation and process lifetime.

### Watcher readiness on Unix

The selected code retains a private observation of the verified duplicate. It binds the profile directory, derived cache name, cache and payload directory identities, complete signed file inventory and observed file stamps. Missing cache data permits a space preview only. The watcher verifies that the canonical payload path resolves to that duplicate when binding code paths and checks the cache tree again around spawn. The explicit cache action also binds reuse to the observed files. A byte-identical file replacement requires fresh review.

The Unix watcher prepares a fresh, private session directory beside the verified cache. Only the signed server and library roles are copied. The copy checks the source file identity, size and SHA-256 while streaming, observes cancellation between chunks, and rechecks the cache and staging tree before handing off paths. Staging tracks created directories and files for cleanup on failure or after group shutdown. A changed tree can require manual review. A hard process kill can leave an inert copy behind.

Run previews include `session_peak_bytes` for the temporary server and libraries, rounded by the local allocation unit with one unit per distinct directory including the session root. The separate `local_space_sufficient` flag covers this estimate, outstanding cache space and the 2 GiB reserve. This estimate excludes model copies and chat data.

The separate `drive_read` report uses a single 256 MiB timed sample per run inspection or whole-vault drill. Only verified GGUF reads from intact, confirmed models count. Continue full integrity checks after reaching the sample size. Discard partial measurements from failed scans and never persist the meter. A drill may use the same rate for several model options, each with its own copy size.

For each option, `required_local_bytes` sums the estimated peak for a new vault copy, any selected runtime’s outstanding cache and session costs, and one 2 GiB reserve. An absent `runtime_peak_bytes` means no runtime was selected. Report any `local_shortfall_bytes` against the profile volume. A copy plan checks the actual destination separately. These estimates do not grant permission to copy, clean up or launch.

On macOS the watcher checks each staged image with the system `codesign --verify --strict --all-architectures` command under the separate `signature.sb` policy. The verifier receives one absolute image path, a fixed locale and no input, with no permission for network, Mach service lookups, file writes or execution of the image. The watcher checks the staged tree, file identities and cache around verification. A failed check, cancellation or deadline stops startup. Allow ten seconds per image within a one-minute total. There is no unrestricted retry.

Reproduce the local contract with `cargo test --locked -p rlq-engine --lib offline_signature_contract -- --ignored` on macOS with the system compiler installed. The test compiles inert arm64 fixtures. Ad hoc signatures can pass this integrity check. It does not establish a developer identity, notarization, independent trust or actual loader behavior. System trust services may be unavailable under the offline policy.

Both cached and staged files remain private data with mode 0600. The watcher requires an executable server. Production launch remains unavailable pending independent OS trust, loader verification and a narrowly authorised transition for the staged server. Do not enable execution on the data cache.

The watcher holds the original workspace directory open throughout the job. Require the expected private local directory to be empty before staging and again after the isolation probes, just before spawn. Verify the held path and the current directory identity after spawn and on each supervision tick, with or without the gateway. Once the watcher pins an authenticated socket, disappearance or substitution is an identity failure.

A gateway job permanently rejects further requests after observing an identity failure in its workspace, credential, vault generation, staged files, peer, socket or loaded images. Check liveness again after the private HTTP handshake before sending authenticated request bytes, and before answering model-list requests. Restoring the original directory cannot resume a rejected job. Stop the process group and clean up only matching objects. These checks cannot detect changes that occur entirely between observations.

A reader observes the absolute vault path, root and control directory identities, descriptor and optional writer record without creating or acquiring a lock. Start the runtime observation before resolving the model. Runtime review, comparison and drill check the observation again. The private watcher checks it during launch and supervision. Credential issuance requires the same vault. Any observed new writer invalidates the selection, even for unrelated work.

A writer can hold the same lock across multiple phases. Include the journal directory identity and sorted file names, identities, sizes and modification and change times in each observation. Check directory timestamps around enumeration. Limit the snapshot to 1,024 regular single-link entries and reject unsafe names, ambiguous entries and cross-device substitutions. Check all months to cover clock changes. Never open or replay journal data to make this comparison. Torn or malformed text confers no authority. Keep snapshots in memory only.

This detects observable journal changes by writers already active at the first observation. It provides no mutual exclusion. An active writer that leaves observed metadata unchanged and transient changes entirely between checks can still escape detection. File and credential verification remain mandatory.

The private watcher requires an expected size and SHA-256 for the executable, at least one model input and every declared library. The eventual owner must derive these expectations from authenticated records. The watcher opens each regular file through the directory API, rejects links and repeated identities, rejects assets in the working and credential directories, checks the execute bit of the program and hashes in 256 KiB chunks with cancellation checks. It retains close-on-exec descriptors and checks their identity, length and modification and change times against the paths before and after spawn and during supervision, including readiness and gateway liveness checks. A replaced file invalidates the session even if the new bytes match.

The executable and dynamic loader still use paths. These observations cannot prevent a transient substitution between checks or prove which libraries the loader mapped. Production use requires protected staging, independent trust, complete loader verification and a trusted owner handoff. The fixture derives its test executable digest locally and has no production launch authority.

The gateway-http build supports a supervised child serving engine.sock in its reviewed private working directory on macOS and Linux. Each health poll checks the directory, key and child again. The connected socket must report both the expected child PID and effective user before any HTTP request bytes are sent. Only GET /health is sent. Redirects are refused. A 503 leaves the child loading, a 200 signals readiness, and neither response establishes generation. Each exchange is limited to two seconds and a 16 KiB body. Until a verified progress source exists the ten-minute deadline runs from spawn. Losing the owner, cancelling the future or failing the checks drops the supervised job.

During service on macOS and Linux, the gateway repeats mapping checks independently of client traffic. It waits one second between completion and the next periodic check, including while idle or streaming. The 100 ms control loop keeps polling the same in-flight inspection. A failure ends service, revokes access and stops the supervised group. The periodic checks supplement the checks before sending credentials. Code loaded and unloaded between snapshots can escape observation.

On macOS the supervised gateway inspects the connected child's file-backed mappings before each upstream credential handoff and again when health reports ready. It runs the system `lsof` with the authenticated child PID and the text file selector under `mappings.sb`. Numeric output avoids hostname and service resolution. The single process has no fork permission. A nonblocking pipe, one-second deadline, 2 MiB output limit and 8,192-entry limit bound each observation. A warning, failed inspection, missing program or missing dyld invalidates the job. The supervisor checks liveness during the observation and keeps the leader unreaped.

Compare the observed path, device and inode to the program, library and input files held by the watcher. Permit canonical root-owned system files under /usr/lib and /System/Library without group or other write access. Reject unknown entries and ambiguous or malformed output. Keep paths and raw observations out of logs. A mapping identity failure remains fatal even after the observed state changes back.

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

### Private upstream requests

A ready Unix job can forward a validated text dispatch over a fresh connection to its checked socket. It requires the model, route and upstream credential from that launch. Each HTTP request uses a fixed local authority and a new authorization header. Neither client headers nor engine response headers pass through. The consumer drives the connection, so dropping a pending request or body closes the transport. A closed socket alone gives no evidence that a particular runtime stopped computation.

The adapter accepts an HTTP 200 JSON object or a requested event stream. Limits are five minutes, 16 MiB per response and 1 MiB per event. Event data must contain a single JSON object or the completion marker. Chat and text completions require the end marker. The [Messages stream](https://platform.claude.com/docs/en/build-with-claude/streaming) must end with a named message_stop or error event. The [Responses stream](https://developers.openai.com/api/docs/guides/streaming-responses) must signal completion, failure, an incomplete response or an explicit error. Where an event name accompanies a typed payload, they must agree. The gateway passes through failure events unchanged. EOF without a terminal event interrupts the response. The adapter rejects duplicate JSON keys, malformed or truncated events and direct credential echoes, including escaped JSON strings. A verified runtime must still demonstrate each advertised route, completion semantics and cancellation.

### Single-model session

With gateway-http, a dedicated watcher can own a ready job and a loopback listener for that job alone. Session::bind requires a reviewed vault and separate private local home. It returns the client key file path through the private delivery channel. Session::run accepts up to sixteen simultaneous connections. A single permit covers engine forwarding through response completion or connection cancellation. Competing generation requests receive HTTP 503 and Retry-After while authenticated model listing stays available. The model list comes from the approved scope. Other requests require a permitted route, matching model and current credentials. While accepting or serving, the watcher rechecks the owner, child, working directory and keys every 100 ms. Revocation closes all connections and the listener and stops the supervised process group.

The ignored socket_policy_supervised_gateway test runs a loopback client, a temporary vault, a watcher, a test child and a descendant. It exercises the transport and lifecycle only. The separate multi-model router still requires an integrated verified supervisor. The CLI cannot launch a model through this test.

### Local runtime archive staging

StagePlan::review expects a caller-confirmed independent signer, a local source directory with engine.json, engine.json.sig and the named archive, and an existing controlled staging area. It checks the release, target, role inventory, file and archive digests, available publisher digest and allocation including the 2 GiB reserve. Review does not write. Only after write approval, stage repeats the archive checks while streaming the signed file list into fresh 0600 files. Reopening the payload must reproduce the signed inventory. A failed operation can leave a private partial directory. Its presence never establishes an installation or permission to run.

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

A fresh fetch stages under `.fetch-PLAN_ID.partial`. To reuse a previous transfer, explicitly supply that sibling name with `--resume-from`. Restrict lookup to a canonical UUIDv7 name in the controlled destination parent. Check the exact prefix of the selected archive sequence. Every present entry needs its matching signed inventory. Verify all complete archives through the installer parsers. The final archive may be missing or short and is then downloaded in full. Reject unexpected members, aliases, damaged full-length archives or a selection with no complete archive. Do not modify or automatically delete earlier staging.

Bind the earlier directory identity, file stamps, selection and expected digests to the new approval. Recheck online release evidence even for an entirely local payload copy. The preview identifies `reused_archives` and counts their sizes under `copy_bytes`. Reserve the full fresh staging peak. Copy verified data into newly created private files with stamp and digest checks. Audit all inputs again before and after promotion. No byte-range resume is attempted for an incomplete archive.

Keep acquisition separate from `engines add`, which rechecks the external input and produces the vault recovery records. The disposable fixture in `tests/engine_fetch.py` uses only inert payloads. Real archive compatibility still requires an eligible upstream release and a separately trusted inventory.

### Whole-version staging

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

### Detached runtime recovery records

The installer can explicitly export receipts for an intact version with `engines export-recovery VERSION --verify-key KEY --to FILE`. The plan discloses the exact output hash. Exclusive creation and read-back take place in a private directory outside the vault and profile. Independent media custody remains a user decision. The bounded record carries only format version, vault identifier, descriptor digest, release, external signer fingerprint, installation public key and the per-set signed receipts. No frozen vault or repair bytes change.

Use `--recovery-file FILE --recovery-sha256 DIGEST` together on the repair command. The digest must come from an independent trusted copy of the export plan. It binds the entire record and public key. The externally confirmed inventory signer is still required. The installer signature on every entry is checked against the authenticated inventory and scope. Conflicting remembered receipts or keys cause refusal. The command binds the evidence path privately and repeats verification under the vault writer. Trust is limited to this invocation. The receiving host does not save the exported identity or receipts. A fresh local profile test simulates another host without proving physical portability.

### Permanent runtime removal

Only the installation profile can retire a version. Detached receipts grant repair authority alone. Removal requires a healthy set, exact inventory membership and a fresh permanent approval. Until per-version run proofs exist, any state file other than a named model acceptance receipt triggers retention. Unrecognised directories fail closed. The release option covers every potentially dependent model.

The writer checks file and state snapshots, journals intent, moves the version into operation-specific staging and verifies it again before retiring catalogue receipts. Only then may it unlink reviewed files. Before moving the version it persists a signed record in the private installation catalogue. The record binds the operation, installation key, descriptor, vault and staging identities, external signer, release, version directory, child directory identities, file stamps and hashes. It grants no deletion authority. The catalogue size limit applies before any rename.

`engines list` reports local pending versions as leads. To recover an interruption, preview `engines remove` again with the original signer and installation profile. The writer requires a fresh permanent approval and checks retention again. An unchanged installation still in place requires a full new verification. A moved installation requires the original signed record and a verified subset of its exact tree. Recheck the subset before and after retiring the receipts. Empty reviewed directories may remain after a partial unlink. If the version and staged directory are both absent, a fresh approval can finish local accounting without unlinking anything. Conflicting locations, unreviewed entries, missing trust, altered files and substituted directories fail closed. Pending records block forgetting that vault and adding the same version. Cleanup never follows a journal path or infers consent from an earlier plan. Legacy staging without a signed record needs independent inspection.

### Linux namespace launch checks

The private watcher uses a fixed, root-owned /usr/bin/unshare with [current-user mapping and a new network namespace](https://man7.org/linux/man-pages/man1/unshare.1.html). Reject root, mismatched effective IDs, symlinks, set-ID modes and group or other write access along the helper path. No shell, fork option or bare server retry is available. Keep the existing private socket and child process group. Treat the helper and host kernel as platform dependencies requiring native qualification.

Retain the watcher's [user and network namespace handles](https://man7.org/linux/man-pages/man7/namespaces.7.html) before launch. Allow up to two seconds for distinct child namespaces under procfs while checking cancellation and early exit. Hold those handles for the job and compare both pairs during supervision and before gateway handoff. Reject a missing or changed identity for the rest of the session. This observation covers the leader at sampling time. It cannot establish network, DNS, inherited descriptor or filesystem IPC coverage.

On a non-root Linux qualification host run `cargo test --locked -p rlq-engine --features gateway-http linux_namespace_launch -- --ignored` with the disposable child. The ordinary process-tree fixture separately exercises the test executable on hosts without namespace privileges. After a locked workspace build, also run `python3 -B tests/isolation_linux.py` to check the actual private CLI worker, including positive controls around malformed input and inherited descriptor trials. Native x64 and arm64 trials remain open. See the separate Landlock selection below.

Before every namespace launch, establish TCP and UDP controls on both loopback families. Start a separate worker under the same helper options as the server. Require distinct namespace handles and the same executable device and inode as the watcher before sending exactly four ports over a pipe. Keep both ends of a tested close-on-exec socket pair open across the probe. The worker requires exactly the standard descriptors and a pipe on standard input.

Check [one-to-one user and group mappings](https://man7.org/linux/man-pages/man7/user_namespaces.7.html) and a [network namespace](https://man7.org/linux/man-pages/man7/network_namespaces.7.html) listing only loopback. Check both datagram routes before using any supplied port. Require [network unreachable](https://man7.org/linux/man-pages/man2/connect.2.html) for all four restricted attempts, a successful worker result and quiet controls. Reject ambiguous errors, custom ephemeral ports below 32768 and unavailable control families. The macOS probe still requires permission denial and ports of at least 49152.

Use the vault's temporary sibling socket for both the inherited channel control and an independent pathname IPC attempt. The worker checks the private directory, socket type and owner. On connection, both processes check [Unix peer credentials](https://man7.org/linux/man-pages/man7/unix.7.html) against the expected PID, user and group. Recheck namespace identity before acknowledging the worker. Record reachable only if the worker confirms the acknowledgement. Require explicit permission denial with no accepted connection to record blocked. Abort on contradictory outcomes, queued connections, missing or substituted objects and timeouts. For the ordinary namespace trial expect the sibling socket to remain reachable.

Leave the engine's private IPC pending until authenticated readiness. A reachable sibling, an untested resolver socket or missing DNS evidence prevents an enforced rating. Probe two fixed stream sockets on Linux, the [systemd-resolved NSS endpoint](https://man7.org/linux/man-pages/man8/nss-resolve.8.html) and [glibc nscd endpoint](https://github.com/bminor/glibc/blob/master/nscd/nscd-client.h). Use nonblocking connects and close immediately without sending a request. An accessible socket is evidence of a reachable IPC path even when the other service is absent. Only two explicit permission denials with stable positive controls for both paths support blocked. Hold both socket inodes during the worker trial and recheck identities and connectivity. Absence, symlinks at the endpoint, queue pressure and replacement cannot establish denial. The aggregate worker result is private to the watcher.

These observations cover the two named paths. They do not identify the running service or establish DNS suppression across other resolvers, D-Bus, proxies or direct traffic. Keep DNS untested. No public DNS query is made.

### Linux Landlock network fallback

The private watcher accepts a separate limited-isolation selection. Never retry a failed namespace launch automatically. Never choose this path for a strict request. The public launcher and owner approval flow remain pending. The method names in the action schema distinguish `landlock_tcp` from `landlock_tcp_udp`. Both are at most partial. These network rules do not confine files, all network protocols or local service access.

Use [Landlock network rights](https://docs.kernel.org/userspace-api/landlock.html) through the Linux-only [landlock 0.4.8 crate](https://docs.rs/landlock/0.4.8/landlock/enum.AccessNet.html). Apply restrictions on a fresh spawning thread for each process. Keep the watcher available for unrestricted controls. Require all TCP bind and connect rights with an empty allow list. Require a second complete UDP bind and send layer where supported. Accept its absence only on effective ABIs 4 through 9. Reject partial rule application, inconsistent kernel reports, errors and any difference between the worker and server method. Check no-new-privileges on the spawning thread and during supervision. This property cannot establish network isolation by itself.

The Landlock worker gets a connected Unix socket on standard input. Before accepting ports it checks no-new-privileges, the parent executable identity, peer PID and effective IDs. The watcher independently checks the child executable. A single byte specifies expected UDP denial before the four control ports. Require permission denial for TCP bind and connection on both loopback families. For TCP-only protection, require successful UDP sends and a matching packet on each listener. With the UDP layer, require explicit denial for bind and send. Unexpected traffic or ambiguous results fail the trial. Keep the resolver, inherited descriptor and sibling controls.

On a disposable non-root Linux host with Landlock enabled, run `cargo test --locked -p rlq-engine --features gateway-http linux_landlock_launch -- --ignored` for each supported network layer. The descendant also checks that TCP bind is denied. Confirm failure on unsupported kernels. Repeat the independent CLI harness for the foreign controller case. Keep actual kernel enforcement pending until these tests run on the native matrix.

### Linux workspace and file access

Both private launch methods require the [Landlock filesystem write rights through ABI 3](https://docs.kernel.org/userspace-api/landlock.html), including truncation and cross-directory references. Handle the whole set and grant only regular file creation, writing, truncation, file removal and socket creation under the private working directory. Keep model data, the program, libraries and credential outside that directory. The writable directory starts empty. No symlink, device, FIFO or subdirectory creation is granted. Metadata remains visible. It does not prevent every metadata change, communication with another process or access through an existing writable file descriptor.

In namespace mode, first verify that the kernel can create the required ruleset. The fixed unshare helper needs to complete user and group mapping before the write restrictions take effect. Run [setpriv](https://man7.org/linux/man-pages/man1/setpriv.1.html) from /usr/bin after unshare, with no-new-privileges, the explicit rights list and a workspace rule relative to the inherited working directory plus individual file grants. Apply identical root ownership, mode and path checks to both helpers. Require the [named rights](https://github.com/util-linux/util-linux/blob/master/sys-utils/setpriv-landlock.c) and reject a missing or incompatible helper. Recheck no-new-privileges with the namespace handles. Never retry without restrictions.

In the separate Landlock network mode, bind the rule to the verified directory descriptor and require full filesystem enforcement before the spawning thread installs the network rules. Prepare output descriptors for the null device before restricting writes. Verify the device identity and grant no general write permission to device paths.

For either mode, the watcher creates a disposable non-secret file with 64 ASCII zeroes in the private key directory. Check owner, mode, content, link count, identity and stamp. Require successful non-truncating write opens by the watcher before and after the probe. Only an explicit permission error on the worker's write open counts. Refuse missing or changed controls. Remove the exact file before server launch. A hard interruption can leave the marker behind and the next launch requires an empty private key directory.

On native Linux repeat both launcher trials and the standalone harness after any kernel or helper change. Check that the fixture and its descendant can create their workspace records and cannot open the model or library for writing, create an outside file or create a symlink. The leader also checks credential write denial. The standalone namespace harness includes a negative case with only no-new-privileges. Linux execution and helper compatibility are pending.

Both methods handle ReadDir. The server and descendants can enumerate only the workspace. During qualification require successful workspace enumeration and explicit denial for the parent, the key directory, its alternate path, the filesystem root and /proc/self/fd. This restricts listing names. It cannot hide metadata at known paths.

The trusted probe needs a descriptor inventory before any network activity. The namespace helper grants directory reads for /proc/self/fd. The direct Landlock worker receives directory reads across procfs because the spawning thread applies its rules before the child has a PID. Neither exception applies to the server. The worker must list exactly the sibling socket in the workspace. It opens the key directory using a fixed [O_PATH handle](https://man7.org/linux/man-pages/man2/open.2.html), requires permission denial for enumeration and checks the two fixed marker names relative to the handle. The watcher independently checks the exact directory identity and three entries before and after the test. The standalone negative case grants extra directory access and must fail before contacting the sibling socket.

Both methods handle ReadFile and Execute. Grant reads in the workspace. Elsewhere, allow only the executable, loader, selected system libraries and role-specific inputs. Grant execution only for the executable and loader. The server reads its held model, library and credential files. The worker reads the write control and, in namespace mode, its own user and group mappings and network interface list. Keep the actual credential out of the worker policy. The worker must receive an explicit permission error opening a second disposable read control. The watcher checks its contents before and after the probe. Repeat the namespace trial with a deliberate extra read grant and require refusal before socket contact.

Check canonical paths and device and inode identities. The direct Landlock method also verifies descriptors before binding the grants. Derive credential and control file identities from their held descriptors. In both launch modes enter the verified workspace through its close-on-exec descriptor under /proc/self/fd. Hold that descriptor until spawn returns. Native trials must show successful model and library reads and denied unrelated reads in both the leader and its descendant. Keep the independent executable mapping checks. An execute rule alone does not verify loaded code.

Namespace launch applies [two Landlock layers](https://docs.kernel.org/userspace-api/landlock.html#layers-of-file-path-access-rights). Before unshare, a dedicated spawning thread grants reads and execution by verified descriptor, including the two helpers and individual root-controlled helper dependencies. The worker alone needs procfs read access in this outer layer. The server receives no procfs file grant. After mapping, setpriv applies the final file rules, including the three worker procfs files where applicable. A replacement outside the initial grants cannot acquire read or execute access just because the helper resolves a name again. Keep checking file contents, endpoint and executable identity independently. The intersection cannot distinguish substitutions between already permitted files, in-place changes or aliases of permitted inodes.

Run `cargo test --locked -p rlq-engine namespace_layers_refuse_replacement_after_first_grant -- --ignored` on a disposable Linux account before testing the complete launcher. Confirm a control remains readable and an unrelated replacement is denied even if selected by the second layer. The standalone Python harness exercises the final layer only. Native helper dependencies and enforcement remain unverified.
